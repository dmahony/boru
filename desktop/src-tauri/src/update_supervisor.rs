//! Stable-launcher supervision and child-bound app-readiness acknowledgement.
//!
//! The outer app process owns activation state and child lifetime. The Tauri
//! child reports readiness only after setup has completed and the primary
//! webview has finished loading; an exact pending `HealthChallenge` is echoed
//! over a private per-launch local socket before the journal can be confirmed.

#[cfg(any(target_os = "macos", target_os = "linux"))]
use crate::update_activation::Phase;
use crate::{
    update_activation::{ActivationError, ActivationJournal, HealthChallenge, VerifiedCandidate},
    update_bundle::{self, BundleError},
    update_stage::StagedUpdate,
};
#[cfg(unix)]
use serde::{Deserialize, Serialize};
#[cfg(any(target_os = "macos", target_os = "linux"))]
use std::process::{Command, Stdio};
use std::{env, fs, io, path::Path};
#[cfg(unix)]
#[cfg(any(test, target_os = "macos", target_os = "linux"))]
use std::{
    path::PathBuf,
    process::{Child, ExitStatus},
    time::Instant,
};
#[cfg(unix)]
use std::{
    io::{Read, Write},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use thiserror::Error;

#[cfg(windows)]
#[path = "update_supervisor_windows.rs"]
mod windows_launcher;

const CHILD_ENV: &str = "BORU_LAUNCHER_CHILD";
#[cfg(unix)]
const SOCKET_ENV: &str = "BORU_LAUNCHER_HEALTH_SOCKET";
const CHALLENGE_ENV: &str = "BORU_LAUNCHER_HEALTH_CHALLENGE";
const ACTIVATION_FILE: &str = "update-activation.json";
const INSTALLED_SLOT: &str = "installed";
#[cfg(unix)]
const MAX_HEALTH_MESSAGE_BYTES: usize = 16 * 1024;
#[cfg(any(target_os = "macos", target_os = "linux"))]
const HEALTH_TIMEOUT: Duration = Duration::from_secs(60);
#[cfg(unix)]
const HEALTH_ACK_BYTE: u8 = 0xac;

#[cfg(unix)]
static APP_READY_ACKED: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Error)]
pub enum SupervisorError {
    #[error("supervisor I/O: {0}")]
    Io(#[from] io::Error),
    #[error("activation journal: {0}")]
    Activation(#[from] ActivationError),
    #[error("update bundle: {0}")]
    Bundle(#[from] BundleError),
    #[error("health message format: {0}")]
    Json(#[from] serde_json::Error),
    #[error("update activation is available only to a launcher-managed app child")]
    NotManagedChild,
    #[error("a candidate must receive health confirmation before it may stage another update")]
    CandidateNotYetConfirmed,
    #[error("could not resolve the application data directory")]
    DataDirectory,
    #[error("the current executable is not inside a macOS .app bundle")]
    AppBundleLayout,
    #[error("health endpoint path exceeds the local socket limit")]
    SocketPathTooLong,

    #[error("health acknowledgement did not echo the exact challenge")]
    ChallengeMismatch,
    #[error("child exited before app readiness (status {0})")]
    ChildExited(String),
    #[error("child did not report app readiness before the deadline")]
    HealthTimeout,
    #[error("child health acknowledgement was rejected")]
    HealthRejected,
    #[error("activation state has no candidate challenge")]
    MissingChallenge,
}

#[cfg(unix)]
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
enum ChildMessage {
    AppReady { challenge: Option<HealthChallenge> },
}

/// Whether this process was started by the stable launcher as its Tauri child.
pub fn is_supervised_child() -> bool {
    env::var_os(CHILD_ENV).is_some()
}

/// Send the primary-webview readiness event to the stable launcher and wait for
/// its durable-confirmation response. Calls without a launcher endpoint are a
/// no-op so ordinary development/test launches keep their existing behavior.
#[cfg(unix)]
pub fn notify_app_ready() -> Result<(), SupervisorError> {
    if APP_READY_ACKED.load(Ordering::Acquire) {
        return Ok(());
    }
    let Ok(socket_path) = env::var(SOCKET_ENV) else {
        return Ok(());
    };
    if APP_READY_ACKED
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return Ok(());
    }

    let result = (|| {
        let challenge = match env::var(CHALLENGE_ENV) {
            Ok(encoded) => Some(serde_json::from_str::<HealthChallenge>(&encoded)?),
            Err(env::VarError::NotPresent) => None,
            Err(env::VarError::NotUnicode(_)) => return Err(SupervisorError::HealthRejected),
        };
        let message = ChildMessage::AppReady { challenge };
        let bytes = serde_json::to_vec(&message)?;
        if bytes.is_empty() || bytes.len() > MAX_HEALTH_MESSAGE_BYTES {
            return Err(SupervisorError::HealthRejected);
        }
        let mut stream = std::os::unix::net::UnixStream::connect(socket_path)?;
        let mut liveness_stream = stream.try_clone()?;
        let (release_liveness, wait_for_release) = std::sync::mpsc::sync_channel(0);
        std::thread::Builder::new()
            .name("boru-launcher-liveness".to_owned())
            .spawn(move || {
                if wait_for_release.recv().is_err() {
                    std::process::exit(1);
                }
                let mut unexpected = [0u8; 1];
                loop {
                    match liveness_stream.read(&mut unexpected) {
                        Ok(0) => std::process::exit(0),
                        Ok(_) => std::process::exit(1),
                        Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                        Err(_) => std::process::exit(1),
                    }
                }
            })?;
        stream.set_read_timeout(Some(Duration::from_secs(5)))?;
        write_frame(&mut stream, &bytes)?;
        let mut response = [0u8; 1];
        stream.read_exact(&mut response)?;
        if response[0] != HEALTH_ACK_BYTE {
            return Err(SupervisorError::HealthRejected);
        }
        // `try_clone` shares the socket's read timeout. The liveness reader
        // must block indefinitely after this bounded handshake completes.
        stream.set_read_timeout(None)?;
        // Keep the authenticated channel open for the child's lifetime. If the
        // launcher crashes or is interrupted, EOF makes this process exit too;
        // a later launcher can then recover the pending journal without leaving
        // an unsupervised candidate running beside the known-good app.
        release_liveness
            .send(())
            .map_err(|_| SupervisorError::HealthRejected)?;
        // A candidate may stage a subsequent update only after the supervisor
        // has durably confirmed this exact challenge and acknowledged it.
        env::remove_var(CHALLENGE_ENV);
        Ok(())
    })();

    if result.is_err() {
        APP_READY_ACKED.store(false, Ordering::Release);
    }
    result
}

#[cfg(windows)]
pub fn notify_app_ready() -> Result<(), SupervisorError> {
    windows_launcher::notify()
}

#[cfg(windows)]
pub fn run_windows_launcher() -> Result<(), SupervisorError> {
    #[cfg(all(feature = "diagnostics-test", debug_assertions))]
    let data_dir_override = crate::diagnostics_update_test::launcher_data_dir_override()
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
    #[cfg(not(all(feature = "diagnostics-test", debug_assertions)))]
    let data_dir_override = None;
    windows_launcher::run(data_dir_override)
}

#[cfg(all(not(unix), not(windows)))]
pub fn notify_app_ready() -> Result<(), SupervisorError> {
    if is_supervised_child() {
        Err(SupervisorError::HealthRejected)
    } else {
        Ok(())
    }
}

/// Materialize a signature-verified Tauri download and persist the activation
/// intent. The caller must exit cleanly after this returns so the parent
/// supervisor can reload the journal and launch the candidate.
pub fn stage_signed_update(
    staged: StagedUpdate,
    data_dir: &Path,
    app_bundle_name: &str,
) -> Result<HealthChallenge, SupervisorError> {
    if !is_supervised_child() {
        return Err(SupervisorError::NotManagedChild);
    }
    if env::var_os(CHALLENGE_ENV).is_some() {
        return Err(SupervisorError::CandidateNotYetConfirmed);
    }

    let digest = staged.bundle_digest();
    let candidate = VerifiedCandidate::from_staged(digest.clone(), staged)?;
    #[cfg(windows)]
    {
        let _ = app_bundle_name;
        update_bundle::materialize_windows_candidate(&candidate, data_dir)?;
    }
    #[cfg(target_os = "linux")]
    {
        let _ = app_bundle_name;
        update_bundle::materialize_linux_appimage(&candidate, data_dir)?;
    }
    #[cfg(all(not(windows), not(target_os = "linux")))]
    update_bundle::materialize_verified_candidate(&candidate, data_dir, app_bundle_name)?;

    let activation_dir = data_dir.join("activation");
    fs::create_dir_all(&activation_dir)?;
    let mut journal =
        ActivationJournal::open(activation_dir.join(ACTIVATION_FILE), INSTALLED_SLOT)?;
    Ok(journal.begin(&candidate)?)
}

#[cfg(unix)]
#[cfg(any(test, target_os = "macos", target_os = "linux"))]
struct HealthEndpoint {
    listener: std::os::unix::net::UnixListener,
    directory: PathBuf,
    socket_path: PathBuf,
}

#[cfg(unix)]
#[cfg(any(test, target_os = "macos", target_os = "linux"))]
impl HealthEndpoint {
    fn bind() -> Result<Self, SupervisorError> {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};

        static ENDPOINT_SEQUENCE: std::sync::atomic::AtomicU64 =
            std::sync::atomic::AtomicU64::new(0);
        let bases = [env::temp_dir(), PathBuf::from("/tmp")];
        for base in bases {
            for _ in 0..32 {
                let sequence = ENDPOINT_SEQUENCE.fetch_add(1, Ordering::Relaxed);
                let directory =
                    base.join(format!(".boru-health-{}-{sequence:x}", std::process::id()));
                let socket_path = directory.join("h.sock");
                if socket_path.as_os_str().as_encoded_bytes().len() >= 90 {
                    continue;
                }
                match fs::DirBuilder::new().mode(0o700).create(&directory) {
                    Ok(()) => {}
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                    Err(error) if error.kind() == io::ErrorKind::NotFound => break,
                    Err(error) => return Err(error.into()),
                }
                fs::set_permissions(&directory, fs::Permissions::from_mode(0o700))?;
                let listener = match std::os::unix::net::UnixListener::bind(&socket_path) {
                    Ok(listener) => listener,
                    Err(error) => {
                        let _ = fs::remove_dir_all(&directory);
                        return Err(error.into());
                    }
                };
                fs::set_permissions(&socket_path, fs::Permissions::from_mode(0o600))?;
                listener.set_nonblocking(true)?;
                return Ok(Self {
                    listener,
                    directory,
                    socket_path,
                });
            }
        }
        Err(SupervisorError::SocketPathTooLong)
    }
}

#[cfg(unix)]
#[cfg(any(test, target_os = "macos", target_os = "linux"))]
impl Drop for HealthEndpoint {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

#[cfg(unix)]
#[cfg(any(test, target_os = "macos", target_os = "linux"))]
fn wait_for_app_ready(
    listener: &std::os::unix::net::UnixListener,
    child: &mut Child,
    expected_challenge: Option<&HealthChallenge>,
    timeout: Duration,
) -> Result<std::os::unix::net::UnixStream, SupervisorError> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(status) = child.try_wait()? {
            return Err(SupervisorError::ChildExited(status_text(status)));
        }
        match listener.accept() {
            Ok((mut stream, _)) => {
                let peer = match peer_identity(&stream) {
                    Ok(peer) => peer,
                    Err(_) => continue,
                };
                if !peer.matches_child(child.id()) {
                    continue;
                }
                stream.set_read_timeout(Some(Duration::from_secs(5)))?;
                let message = read_frame(&mut stream)?;
                let ChildMessage::AppReady { challenge } =
                    serde_json::from_slice::<ChildMessage>(&message)?;
                if challenge.as_ref() != expected_challenge {
                    return Err(SupervisorError::ChallengeMismatch);
                }
                if let Some(status) = child.try_wait()? {
                    return Err(SupervisorError::ChildExited(status_text(status)));
                }
                return Ok(stream);
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
            Err(error) => return Err(error.into()),
        }
        if Instant::now() >= deadline {
            return Err(SupervisorError::HealthTimeout);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(unix)]
fn write_frame(writer: &mut impl Write, bytes: &[u8]) -> Result<(), SupervisorError> {
    let length = u32::try_from(bytes.len()).map_err(|_| SupervisorError::HealthRejected)?;
    writer.write_all(&length.to_le_bytes())?;
    writer.write_all(bytes)?;
    writer.flush()?;
    Ok(())
}

#[cfg(unix)]
#[cfg(any(test, target_os = "macos", target_os = "linux"))]
fn read_frame(reader: &mut impl Read) -> Result<Vec<u8>, SupervisorError> {
    let mut length = [0u8; 4];
    reader.read_exact(&mut length)?;
    let length = u32::from_le_bytes(length) as usize;
    if length == 0 || length > MAX_HEALTH_MESSAGE_BYTES {
        return Err(SupervisorError::HealthRejected);
    }
    let mut bytes = vec![0; length];
    reader.read_exact(&mut bytes)?;
    Ok(bytes)
}

#[cfg(target_os = "linux")]
struct PeerIdentity {
    pid: u32,
    uid: u32,
}

#[cfg(target_os = "macos")]
struct PeerIdentity {
    pid: u32,
    // LOCAL_PEERTOKEN returns the kernel's opaque audit_token_t. Keep all eight
    // u32 words bound to this connection; never infer identity from a userspace
    // process-start-time approximation.
    audit_token: [libc::c_uint; 8],
}

#[cfg(target_os = "linux")]
impl PeerIdentity {
    fn matches_child(&self, child_pid: u32) -> bool {
        self.pid == child_pid && self.uid == unsafe { libc::geteuid() }
    }
}

#[cfg(target_os = "macos")]
impl PeerIdentity {
    fn matches_child(&self, child_pid: u32) -> bool {
        self.pid == child_pid && self.audit_token[5] == child_pid as libc::c_uint
    }
}

#[cfg(target_os = "linux")]
fn peer_identity(stream: &std::os::unix::net::UnixStream) -> Result<PeerIdentity, SupervisorError> {
    let mut credentials: libc::ucred = unsafe { std::mem::zeroed() };
    let mut length = std::mem::size_of_val(&credentials) as libc::socklen_t;
    let result = unsafe {
        libc::getsockopt(
            std::os::fd::AsRawFd::as_raw_fd(stream),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&mut credentials as *mut libc::ucred).cast(),
            &mut length,
        )
    };
    if result != 0 || length as usize != std::mem::size_of_val(&credentials) || credentials.pid <= 0
    {
        return Err(io::Error::last_os_error().into());
    }
    Ok(PeerIdentity {
        pid: credentials.pid as u32,
        uid: credentials.uid,
    })
}

#[cfg(target_os = "macos")]
fn peer_identity(stream: &std::os::unix::net::UnixStream) -> Result<PeerIdentity, SupervisorError> {
    let fd = std::os::fd::AsRawFd::as_raw_fd(stream);
    let mut pid: libc::pid_t = 0;
    let mut pid_length = std::mem::size_of_val(&pid) as libc::socklen_t;
    let pid_result = unsafe {
        libc::getsockopt(
            fd,
            libc::SOL_LOCAL,
            libc::LOCAL_PEERPID,
            (&mut pid as *mut libc::pid_t).cast(),
            &mut pid_length,
        )
    };
    if pid_result != 0 || pid <= 0 || pid_length as usize != std::mem::size_of_val(&pid) {
        return Err(io::Error::last_os_error().into());
    }

    let mut audit_token = [0 as libc::c_uint; 8];
    let mut token_length = std::mem::size_of_val(&audit_token) as libc::socklen_t;
    let token_result = unsafe {
        libc::getsockopt(
            fd,
            libc::SOL_LOCAL,
            libc::LOCAL_PEERTOKEN,
            audit_token.as_mut_ptr().cast(),
            &mut token_length,
        )
    };
    if token_result != 0 || token_length as usize != std::mem::size_of_val(&audit_token) {
        return Err(io::Error::last_os_error().into());
    }
    Ok(PeerIdentity {
        pid: pid as u32,
        audit_token,
    })
}

#[cfg(unix)]
#[cfg(any(test, target_os = "macos", target_os = "linux"))]
fn status_text(status: ExitStatus) -> String {
    status.code().map_or_else(
        || "terminated by signal".to_owned(),
        |code| code.to_string(),
    )
}

#[cfg(target_os = "macos")]
pub fn run_macos_launcher() -> Result<(), SupervisorError> {
    run_unix_launcher(false, None)
}

#[cfg(target_os = "linux")]
pub fn run_linux_launcher() -> Result<(), SupervisorError> {
    #[cfg(all(feature = "diagnostics-test", debug_assertions))]
    let data_dir_override = crate::diagnostics_update_test::launcher_data_dir_override()
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
    #[cfg(not(all(feature = "diagnostics-test", debug_assertions)))]
    let data_dir_override = None;
    run_unix_launcher(true, data_dir_override)
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn run_unix_launcher(
    linux: bool,
    data_dir_override: Option<PathBuf>,
) -> Result<(), SupervisorError> {
    let context: tauri::Context<tauri::Wry> = tauri::generate_context!();
    let identifier = context.config().identifier.clone();
    drop(context);
    let app_data_dir = if let Some(path) = data_dir_override {
        path
    } else if linux {
        let home = env::var_os("HOME").ok_or(SupervisorError::DataDirectory)?;
        let data_home = env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(home).join(".local/share"));
        if !data_home.is_absolute() {
            return Err(SupervisorError::DataDirectory);
        }
        data_home.join("boru")
    } else {
        dirs::data_dir()
            .ok_or(SupervisorError::DataDirectory)?
            .join(identifier)
    };
    fs::create_dir_all(&app_data_dir)?;

    let installed_executable = env::current_exe()?;
    let app_bundle_name = if linux {
        String::new()
    } else {
        current_app_bundle_name(&installed_executable)?
    };
    let activation_dir = app_data_dir.join("activation");
    fs::create_dir_all(&activation_dir)?;
    let mut journal =
        ActivationJournal::open(activation_dir.join(ACTIVATION_FILE), INSTALLED_SLOT)?;
    #[cfg(all(target_os = "linux", feature = "diagnostics-test", debug_assertions))]
    let mut stage_trigger = crate::diagnostics_update_test::OneShotStageTrigger::from_environment();
    #[cfg(all(target_os = "linux", feature = "diagnostics-test", debug_assertions))]
    if stage_trigger.is_armed() {
        eprintln!("BORU_DIAGNOSTICS_LAUNCHER_TRIGGER_ARMED");
    }

    loop {
        let pending = if journal.state().phase == Phase::PendingHealth {
            Some(
                journal
                    .state()
                    .candidate
                    .clone()
                    .ok_or(SupervisorError::MissingChallenge)?,
            )
        } else {
            None
        };
        let slot = pending
            .as_ref()
            .map(|challenge| challenge.slot().to_owned())
            .unwrap_or_else(|| journal.state().known_good.clone());
        let target = match resolve_unix_slot_executable(
            &app_data_dir,
            &slot,
            &app_bundle_name,
            &installed_executable,
            linux,
            pending
                .as_ref()
                .map(HealthChallenge::bundle_digest)
                .or(journal.state().known_good_bundle_digest.as_deref()),
        ) {
            Ok(target) => target,
            Err(_error) if pending.is_some() => {
                journal.recover()?;
                continue;
            }
            Err(error) => {
                if journal.rollback_known_good()?.is_some() {
                    continue;
                }
                return Err(error);
            }
        };
        let endpoint = HealthEndpoint::bind()?;
        let mut command = Command::new(target);
        #[cfg(all(target_os = "linux", feature = "diagnostics-test", debug_assertions))]
        let (child_stdout, child_stderr) =
            if env::var_os("BORU_DIAGNOSTICS_UPDATE_CAPTURE_STDIO").is_some() {
                (
                    Stdio::from(
                        fs::OpenOptions::new()
                            .create(true)
                            .append(true)
                            .open(app_data_dir.join("candidate-stdout.log"))?,
                    ),
                    Stdio::from(
                        fs::OpenOptions::new()
                            .create(true)
                            .append(true)
                            .open(app_data_dir.join("candidate-stderr.log"))?,
                    ),
                )
            } else {
                (Stdio::null(), Stdio::null())
            };
        #[cfg(not(all(target_os = "linux", feature = "diagnostics-test", debug_assertions)))]
        let (child_stdout, child_stderr) = (Stdio::null(), Stdio::null());
        command
            .env(CHILD_ENV, "1")
            .env(SOCKET_ENV, &endpoint.socket_path)
            .env_remove(CHALLENGE_ENV)
            .stdin(Stdio::null())
            .stdout(child_stdout)
            .stderr(child_stderr);
        if let Some(challenge) = pending.as_ref() {
            command.env(CHALLENGE_ENV, serde_json::to_string(challenge)?);
        }
        #[cfg(all(target_os = "linux", feature = "diagnostics-test", debug_assertions))]
        stage_trigger.forward_to(&mut command);
        let spawn_result = command.spawn();
        #[cfg(all(target_os = "linux", feature = "diagnostics-test", debug_assertions))]
        let staging_child = spawn_result.is_ok() && stage_trigger.consume_after_spawn();
        #[cfg(all(target_os = "linux", feature = "diagnostics-test", debug_assertions))]
        if staging_child {
            eprintln!("BORU_DIAGNOSTICS_LAUNCHER_CHILD_TRIGGERED");
            env::remove_var(crate::diagnostics_update_test::STAGE_TRIGGER_ENV);
        }
        let mut child = match spawn_result {
            Ok(child) => child,
            Err(_error) if pending.is_some() => {
                journal.recover()?;
                continue;
            }
            Err(error) => {
                if journal.rollback_known_good()?.is_some() {
                    continue;
                }
                return Err(error.into());
            }
        };

        let mut stream = match wait_for_app_ready(
            &endpoint.listener,
            &mut child,
            pending.as_ref(),
            HEALTH_TIMEOUT,
        ) {
            Ok(stream) => stream,
            Err(error) => {
                #[cfg(all(target_os = "linux", feature = "diagnostics-test", debug_assertions))]
                if staging_child {
                    if let Some(status) = child.try_wait()? {
                        if status.success() {
                            journal.reload()?;
                            if journal.state().phase == Phase::PendingHealth {
                                continue;
                            }
                            return Err(SupervisorError::ChildExited(
                                "staging child exited without an activation intent".to_owned(),
                            ));
                        }
                        journal.reload()?;
                        if journal.state().phase != Phase::PendingHealth {
                            // A failed updater request should not make the
                            // installed app unavailable. The parent consumed
                            // the one-shot trigger, so retry the known-good
                            // child once without entering the updater path.
                            continue;
                        }
                    }
                }
                let _ = child.kill();
                let _ = child.wait();
                if pending.is_some() {
                    journal.recover()?;
                    continue;
                }
                if journal.rollback_known_good()?.is_some() {
                    continue;
                }
                return Err(error);
            }
        };
        if let Some(challenge) = pending.as_ref() {
            if let Err(error) = journal.confirm_health(challenge) {
                let _ = child.kill();
                let _ = child.wait();
                journal.recover()?;
                return Err(error.into());
            }
            if let Some(status) = child.try_wait()? {
                let _ = journal.rollback_known_good()?;
                if status.success() {
                    continue;
                }
                continue;
            }
        }
        if let Err(error) = stream.write_all(&[HEALTH_ACK_BYTE]) {
            let _ = child.kill();
            let _ = child.wait();
            if pending.is_some() && journal.rollback_known_good()?.is_some() {
                continue;
            }
            if journal.state().phase == Phase::PendingHealth {
                journal.recover()?;
            }
            return Err(error.into());
        }
        drop(endpoint);

        let status = child.wait()?;
        journal.reload()?;
        if journal.state().phase == Phase::PendingHealth {
            if !status.success() {
                journal.recover()?;
            }
            continue;
        }
        if !status.success() {
            if journal.rollback_known_good()?.is_some() {
                continue;
            }
            return Err(SupervisorError::ChildExited(status_text(status)));
        }
        return Ok(());
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn current_app_bundle_name(executable: &Path) -> Result<String, SupervisorError> {
    let macos_dir = executable
        .parent()
        .ok_or(SupervisorError::AppBundleLayout)?;
    let contents_dir = macos_dir.parent().ok_or(SupervisorError::AppBundleLayout)?;
    let app_dir = contents_dir
        .parent()
        .ok_or(SupervisorError::AppBundleLayout)?;
    let name = app_dir
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| name.ends_with(".app"))
        .ok_or(SupervisorError::AppBundleLayout)?;
    Ok(name.to_owned())
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn resolve_unix_slot_executable(
    data_dir: &Path,
    slot: &str,
    app_bundle_name: &str,
    installed_executable: &Path,
    linux: bool,
    expected_digest: Option<&str>,
) -> Result<PathBuf, SupervisorError> {
    #[cfg(target_os = "linux")]
    if linux {
        if slot == INSTALLED_SLOT {
            return Ok(installed_executable.to_owned());
        }
        let marker_digest = expected_digest
            .filter(|digest| digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit()))
            .ok_or(SupervisorError::MissingChallenge)?;
        return Ok(update_bundle::verify_materialized_appimage_slot(
            data_dir,
            slot,
            marker_digest,
        )?
        .executable);
    }
    #[cfg(target_os = "macos")]
    let _ = linux;
    resolve_slot_executable(data_dir, slot, app_bundle_name, installed_executable)
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn resolve_slot_executable(
    data_dir: &Path,
    slot: &str,
    app_bundle_name: &str,
    installed_executable: &Path,
) -> Result<PathBuf, SupervisorError> {
    if slot == INSTALLED_SLOT {
        return Ok(installed_executable.to_owned());
    }
    let materialized =
        update_bundle::verify_materialized_slot(data_dir, slot, slot, app_bundle_name)?;
    Ok(materialized.executable)
}

#[cfg(unix)]
#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};

    fn test_challenge() -> HealthChallenge {
        serde_json::from_str(&format!(
            r#"{{"slot":"{}","version":"2.0","bundleDigest":"{}","generation":7}}"#,
            "a".repeat(64),
            "b".repeat(64)
        ))
        .unwrap()
    }

    fn spawn_helper(
        socket_path: &Path,
        challenge: Option<&HealthChallenge>,
        mode: &str,
        delay_ms: u64,
    ) -> Child {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .arg("--exact")
            .arg("update_supervisor::tests::child_ready_helper")
            .arg("--nocapture")
            .env("BORU_HEALTH_HELPER", "1")
            .env("BORU_HEALTH_HELPER_MODE", mode)
            .env("BORU_HEALTH_HELPER_DELAY_MS", delay_ms.to_string())
            .env(SOCKET_ENV, socket_path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if let Some(challenge) = challenge {
            command.env(CHALLENGE_ENV, serde_json::to_string(challenge).unwrap());
        } else {
            command.env_remove(CHALLENGE_ENV);
        }
        command.spawn().unwrap()
    }

    #[test]
    fn child_ready_helper() {
        if env::var_os("BORU_HEALTH_HELPER").is_none() {
            return;
        }
        if env::var("BORU_HEALTH_HELPER_MODE").as_deref() == Ok("exit") {
            std::process::exit(87);
        }
        let delay = env::var("BORU_HEALTH_HELPER_DELAY_MS")
            .ok()
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or_default();
        std::thread::sleep(Duration::from_millis(delay));
        if env::var("BORU_HEALTH_HELPER_MODE").as_deref() == Ok("hold") {
            std::thread::sleep(Duration::from_secs(5));
            return;
        }
        let result = notify_app_ready();
        if env::var("BORU_HEALTH_HELPER_MODE").as_deref() == Ok("expect-rejected") {
            if result.is_ok() {
                std::process::exit(86);
            }
            std::thread::sleep(Duration::from_secs(5));
            return;
        }
        if env::var("BORU_HEALTH_HELPER_MODE").as_deref() == Ok("ignore-health-error")
            && result.is_err()
        {
            std::thread::sleep(Duration::from_secs(5));
            return;
        }
        result.unwrap();
        if env::var("BORU_HEALTH_HELPER_MODE").as_deref() == Ok("hold-after-ready") {
            std::thread::sleep(Duration::from_secs(5));
            return;
        }
        if env::var("BORU_HEALTH_HELPER_MODE").as_deref() == Ok("hold-after-ready-long") {
            std::thread::sleep(Duration::from_secs(6));
            return;
        }
    }

    #[test]
    fn supervisor_liveness_helper() {
        if env::var_os("BORU_SUPERVISOR_HELPER").is_none() {
            return;
        }
        let endpoint = HealthEndpoint::bind().unwrap();
        let challenge = test_challenge();
        let pre_ack = env::var("BORU_SUPERVISOR_PRE_ACK").as_deref() == Ok("1");
        let mut child = spawn_helper(
            &endpoint.socket_path,
            Some(&challenge),
            if pre_ack {
                "ignore-health-error"
            } else {
                "hold-after-ready"
            },
            0,
        );
        let mut stream = wait_for_app_ready(
            &endpoint.listener,
            &mut child,
            Some(&challenge),
            Duration::from_secs(3),
        )
        .unwrap();
        let ready_path = PathBuf::from(env::var_os("BORU_SUPERVISOR_READY_FILE").unwrap());
        let temporary_ready_path = ready_path.with_extension("tmp");
        fs::write(&temporary_ready_path, child.id().to_string()).unwrap();
        fs::rename(temporary_ready_path, ready_path).unwrap();
        if !pre_ack {
            stream.write_all(&[HEALTH_ACK_BYTE]).unwrap();
        }
        let _ = child.wait();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_candidate_crash_before_ack_rolls_back_to_prior_slot() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("activation.json");
        let mut journal = ActivationJournal::open(&path, INSTALLED_SLOT).unwrap();
        let candidate = VerifiedCandidate::test_candidate("candidate", b"signed-bundle".to_vec());
        let challenge = journal.begin(&candidate).unwrap();
        let endpoint = HealthEndpoint::bind().unwrap();
        let mut child = spawn_helper(&endpoint.socket_path, Some(&challenge), "exit", 0);
        assert!(wait_for_app_ready(
            &endpoint.listener,
            &mut child,
            Some(&challenge),
            Duration::from_secs(2),
        ).is_err());
        assert!(!child.wait().unwrap().success());

        journal.recover().unwrap();
        assert_eq!(journal.state().known_good, INSTALLED_SLOT);
        assert_eq!(journal.state().phase, Phase::RolledBack);
        assert!(journal.state().candidate.is_none());
    }

    #[test]
    fn exact_child_and_challenge_are_required_for_health_ack() {
        let challenge = test_challenge();
        let endpoint = HealthEndpoint::bind().unwrap();
        let mut unrelated = spawn_helper(
            &endpoint.socket_path,
            Some(&challenge),
            "expect-rejected",
            0,
        );
        let mut child = spawn_helper(&endpoint.socket_path, Some(&challenge), "send", 100);
        let mut stream = wait_for_app_ready(
            &endpoint.listener,
            &mut child,
            Some(&challenge),
            Duration::from_secs(3),
        )
        .unwrap();
        stream.write_all(&[HEALTH_ACK_BYTE]).unwrap();
        assert!(child.wait().unwrap().success());
        assert!(!unrelated.wait().unwrap().success());
    }

    #[test]
    fn challenge_mismatch_is_rejected_from_the_exact_child() {
        let expected = test_challenge();
        let replacement: String = "c".repeat(64);
        let wrong: HealthChallenge = serde_json::from_str(&format!(
            r#"{{"slot":"{}","version":"2.0","bundleDigest":"{}","generation":7}}"#,
            expected.slot(),
            replacement
        ))
        .unwrap();
        let endpoint = HealthEndpoint::bind().unwrap();
        let mut child = spawn_helper(&endpoint.socket_path, Some(&wrong), "expect-rejected", 0);
        assert!(matches!(
            wait_for_app_ready(
                &endpoint.listener,
                &mut child,
                Some(&expected),
                Duration::from_secs(3)
            ),
            Err(SupervisorError::ChallengeMismatch)
        ));
        assert!(!child.wait().unwrap().success());
    }

    #[test]
    fn health_timeout_detects_missing_ack_and_child_can_be_terminated() {
        let endpoint = HealthEndpoint::bind().unwrap();
        let mut child = spawn_helper(&endpoint.socket_path, None, "hold", 0);
        assert!(matches!(
            wait_for_app_ready(
                &endpoint.listener,
                &mut child,
                None,
                Duration::from_millis(50)
            ),
            Err(SupervisorError::HealthTimeout)
        ));
        child.kill().unwrap();
        assert!(!child.wait().unwrap().success());
    }

    #[test]
    fn child_exits_when_its_supervisor_liveness_channel_closes() {
        let challenge = test_challenge();
        let endpoint = HealthEndpoint::bind().unwrap();
        let mut child = spawn_helper(
            &endpoint.socket_path,
            Some(&challenge),
            "hold-after-ready",
            0,
        );
        let mut stream = wait_for_app_ready(
            &endpoint.listener,
            &mut child,
            Some(&challenge),
            Duration::from_secs(3),
        )
        .unwrap();
        stream.write_all(&[HEALTH_ACK_BYTE]).unwrap();
        let released_at = Instant::now();
        drop(stream);
        assert!(child.wait().unwrap().success());
        assert!(released_at.elapsed() < Duration::from_secs(3));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn child_liveness_channel_remains_open_past_handshake_timeout() {
        let challenge = test_challenge();
        let endpoint = HealthEndpoint::bind().unwrap();
        let mut child = spawn_helper(
            &endpoint.socket_path,
            Some(&challenge),
            "hold-after-ready-long",
            0,
        );
        let mut stream = wait_for_app_ready(
            &endpoint.listener,
            &mut child,
            Some(&challenge),
            Duration::from_secs(3),
        )
        .unwrap();
        stream.write_all(&[HEALTH_ACK_BYTE]).unwrap();

        std::thread::sleep(Duration::from_millis(5_500));
        assert!(
            child.try_wait().unwrap().is_none(),
            "child exited while its supervisor liveness channel remained open"
        );

        drop(stream);
        assert!(child.wait().unwrap().success());
    }

    fn assert_abrupt_supervisor_death_terminates_child(pre_ack: bool) {
        let temp = tempfile::tempdir().unwrap();
        let ready_file = temp.path().join("child.pid");
        let mut supervisor = Command::new(std::env::current_exe().unwrap())
            .arg("--exact")
            .arg("update_supervisor::tests::supervisor_liveness_helper")
            .arg("--nocapture")
            .env("BORU_SUPERVISOR_HELPER", "1")
            .env("BORU_SUPERVISOR_PRE_ACK", if pre_ack { "1" } else { "0" })
            .env("BORU_HEALTH_TEST_TMPDIR", temp.path())
            .env("TMPDIR", temp.path())
            .env("BORU_SUPERVISOR_READY_FILE", &ready_file)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();

        let ready_deadline = Instant::now() + Duration::from_secs(3);
        while !ready_file.exists() && Instant::now() < ready_deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        let child_pid: libc::pid_t = fs::read_to_string(&ready_file)
            .expect("supervisor published the supervised child PID")
            .parse()
            .unwrap();

        supervisor.kill().unwrap();
        assert!(!supervisor.wait().unwrap().success());

        let child_exit_deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let result = unsafe { libc::kill(child_pid, 0) };
            if result != 0 && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) {
                break;
            }
            assert!(
                Instant::now() < child_exit_deadline,
                "supervised child survived abrupt launcher termination"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn abrupt_supervisor_death_terminates_the_supervised_child() {
        assert_abrupt_supervisor_death_terminates_child(false);
    }

    #[test]
    fn abrupt_supervisor_death_before_ack_terminates_the_supervised_child() {
        assert_abrupt_supervisor_death_terminates_child(true);
    }
}
