//! Windows stable-launcher supervision and exact-child health acknowledgement.
//!
//! The supervisor creates a current-user-only named pipe with overlapped I/O,
//! binds the client PID to the process creation time captured at spawn, and
//! checks the impersonated pipe client's token before it accepts a challenge.

use super::{SupervisorError, ACTIVATION_FILE, CHALLENGE_ENV, CHILD_ENV, INSTALLED_SLOT};
use crate::update_activation::{ActivationJournal, HealthChallenge, Phase};
use crate::update_bundle;
use serde::{Deserialize, Serialize};
use std::{
    env, fs, io,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    ptr,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, GetLastError, LocalFree, ERROR_IO_PENDING, ERROR_NOT_FOUND,
        ERROR_OPERATION_ABORTED, ERROR_PIPE_CONNECTED, FILETIME, HANDLE, HLOCAL,
        INVALID_HANDLE_VALUE, WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT,
    },
    Security::Authorization::{
        ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
        SDDL_REVISION_1,
    },
    Security::{GetTokenInformation, RevertToSelf, TokenUser, TOKEN_QUERY, TOKEN_USER},
    Storage::FileSystem::{
        CreateFileW, ReadFile, WriteFile, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED,
        OPEN_EXISTING, PIPE_ACCESS_DUPLEX,
    },
    System::{
        Pipes::{
            ConnectNamedPipe, CreateNamedPipeW, GetNamedPipeClientProcessId,
            ImpersonateNamedPipeClient, WaitNamedPipeW, PIPE_READMODE_BYTE,
            PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
        },
        Threading::{
            CreateEventW, GetCurrentProcess, GetCurrentThread, GetProcessTimes, OpenProcess,
            OpenProcessToken, OpenThreadToken, WaitForMultipleObjects, WaitForSingleObject,
            PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
        },
        IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
    },
};

const PIPE_ENV: &str = "BORU_LAUNCHER_HEALTH_PIPE";
const MAX_HEALTH_MESSAGE_BYTES: usize = 16 * 1024;
const HEALTH_TIMEOUT: Duration = Duration::from_secs(60);
const HEALTH_ACK_BYTE: u8 = 0xac;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const WINDOWS_SLOT_APP_DIR: &str = "Boru";
const WINDOWS_SLOT_EXECUTABLE: &str = "boru-desktop.exe";
const WINDOWS_SLOT_MARKER: &str = ".bundle-digest";

static APP_READY_ACKED: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
enum ChildMessage {
    AppReady { challenge: Option<HealthChallenge> },
}

struct OwnedHandle(HANDLE);

impl OwnedHandle {
    fn new(handle: HANDLE) -> io::Result<Self> {
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            Err(io::Error::last_os_error())
        } else {
            Ok(Self(handle))
        }
    }

    fn raw(&self) -> HANDLE {
        self.0
    }
}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
            unsafe { CloseHandle(self.0) };
        }
    }
}

struct HealthPipe {
    handle: OwnedHandle,
    name: String,
}

impl HealthPipe {
    fn create(user_sid: &str) -> Result<Self, SupervisorError> {
        let sequence = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let name = format!(r"\\.\pipe\boru-health-{}-{sequence:x}", std::process::id());
        let sddl = format!("D:P(A;;GA;;;{user_sid})");
        let sddl_wide = wide(&sddl);
        let mut descriptor = ptr::null_mut();
        if unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl_wide.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                ptr::null_mut(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error().into());
        }
        let attributes = windows_sys::Win32::Security::SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<windows_sys::Win32::Security::SECURITY_ATTRIBUTES>()
                as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        let name_wide = wide(&name);
        let raw = unsafe {
            CreateNamedPipeW(
                name_wide.as_ptr(),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                MAX_HEALTH_MESSAGE_BYTES as u32 + 4,
                MAX_HEALTH_MESSAGE_BYTES as u32 + 4,
                0,
                &attributes,
            )
        };
        unsafe { LocalFree(descriptor as HLOCAL) };
        let handle = OwnedHandle::new(raw)?;
        Ok(Self { handle, name })
    }
}

struct ChildIdentity {
    pid: u32,
    creation_time: u64,
    process: OwnedHandle,
}

impl ChildIdentity {
    fn capture(child: &mut Child) -> Result<Self, SupervisorError> {
        if child.try_wait()?.is_some() {
            return Err(SupervisorError::ChildExited(
                "before process identity capture".to_owned(),
            ));
        }
        let pid = child.id();
        let process = OwnedHandle::new(unsafe {
            OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                0,
                pid,
            )
        })?;
        let creation_time = process_creation_time(process.raw())?;
        if unsafe { WaitForSingleObject(process.raw(), 0) } != WAIT_TIMEOUT
            || child.try_wait()?.is_some()
        {
            return Err(SupervisorError::ChildExited(
                "during process identity capture".to_owned(),
            ));
        }
        Ok(Self {
            pid,
            creation_time,
            process,
        })
    }
}

pub(super) fn run(data_dir_override: Option<PathBuf>) -> Result<(), SupervisorError> {
    let context: tauri::Context<tauri::Wry> = tauri::generate_context!();
    let identifier = context.config().identifier.clone();
    drop(context);
    let data_dir = if let Some(path) = data_dir_override {
        path
    } else {
        dirs::data_dir()
            .ok_or(SupervisorError::DataDirectory)?
            .join(identifier)
    };
    fs::create_dir_all(&data_dir)?;
    let installed_executable = env::current_exe()?;
    let user_sid = current_user_sid()?;
    let activation_dir = data_dir.join("activation");
    fs::create_dir_all(&activation_dir)?;
    let mut journal =
        ActivationJournal::open(activation_dir.join(ACTIVATION_FILE), INSTALLED_SLOT)?;
    #[cfg(all(feature = "diagnostics-test", debug_assertions))]
    let mut stage_trigger = crate::diagnostics_update_test::OneShotStageTrigger::from_environment();

    loop {
        let pending = pending_challenge(&journal)?;
        let slot = selected_slot(&journal, pending.as_ref());
        let target = if slot == INSTALLED_SLOT {
            installed_executable.clone()
        } else {
            let expected_digest = pending
                .as_ref()
                .map(HealthChallenge::bundle_digest)
                .unwrap_or(slot.as_str());
            match verify_materialized_windows_slot(&data_dir, &slot, expected_digest) {
                Ok(executable) => executable,
                Err(error) => {
                    if pending.is_some() {
                        journal.recover()?;
                        continue;
                    }
                    if journal.rollback_known_good()?.is_some() {
                        continue;
                    }
                    return Err(error.into());
                }
            }
        };

        let pipe = HealthPipe::create(&user_sid)?;
        let mut command = Command::new(&target);
        #[cfg(all(feature = "diagnostics-test", debug_assertions))]
        let (child_stdout, child_stderr) =
            if env::var_os("BORU_DIAGNOSTICS_UPDATE_CAPTURE_STDIO").is_some() {
                (
                    Stdio::from(fs::File::create(data_dir.join("candidate-stdout.log"))?),
                    Stdio::from(fs::File::create(data_dir.join("candidate-stderr.log"))?),
                )
            } else {
                (Stdio::null(), Stdio::null())
            };
        #[cfg(not(all(feature = "diagnostics-test", debug_assertions)))]
        let (child_stdout, child_stderr) = (Stdio::null(), Stdio::null());
        command
            .env(CHILD_ENV, "1")
            .env(PIPE_ENV, &pipe.name)
            .env_remove(CHALLENGE_ENV)
            .stdin(Stdio::null())
            .stdout(child_stdout)
            .stderr(child_stderr)
            .creation_flags(CREATE_NO_WINDOW);
        if let Some(challenge) = pending.as_ref() {
            command.env(CHALLENGE_ENV, serde_json::to_string(challenge)?);
        }
        #[cfg(all(feature = "diagnostics-test", debug_assertions))]
        stage_trigger.forward_to(&mut command);
        let spawn_result = command.spawn();
        #[cfg(all(feature = "diagnostics-test", debug_assertions))]
        let staging_child = spawn_result.is_ok() && stage_trigger.consume_after_spawn();
        #[cfg(all(feature = "diagnostics-test", debug_assertions))]
        if staging_child {
            env::remove_var(crate::diagnostics_update_test::STAGE_TRIGGER_ENV);
        }
        let mut child = match spawn_result {
            Ok(child) => child,
            Err(error) => {
                if pending.is_some() {
                    journal.recover()?;
                    continue;
                }
                if journal.rollback_known_good()?.is_some() {
                    continue;
                }
                return Err(error.into());
            }
        };
        let identity = match ChildIdentity::capture(&mut child) {
            Ok(identity) => identity,
            Err(error) => {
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

        let received = match wait_for_ready(
            &pipe,
            &identity,
            &user_sid,
            pending.as_ref(),
            Instant::now() + HEALTH_TIMEOUT,
        ) {
            Ok(challenge) => challenge,
            Err(error) => {
                #[cfg(all(feature = "diagnostics-test", debug_assertions))]
                if staging_child {
                    if let Some(status) = child.try_wait()? {
                        if status.success() {
                            journal.reload()?;
                            if pending_challenge(&journal)?.is_some() {
                                continue;
                            }
                            return Err(SupervisorError::ChildExited(
                                "staging child exited without an activation intent".to_owned(),
                            ));
                        }
                    }
                }
                let _ = child.kill();
                let _ = child.wait();
                journal.reload()?;
                if journal.state().phase == Phase::PendingHealth {
                    if pending.is_some() {
                        journal.recover()?;
                    }
                    continue;
                }
                if journal.rollback_known_good()?.is_some() {
                    continue;
                }
                return Err(error);
            }
        };

        journal.reload()?;
        if let Err(error) = confirm_after_validated_message(&mut journal, received) {
            let _ = child.kill();
            let _ = child.wait();
            if journal.state().phase == Phase::PendingHealth {
                journal.recover()?;
                if pending.is_some() {
                    continue;
                }
            }
            if journal.rollback_known_good()?.is_some() {
                continue;
            }
            return Err(error);
        }
        if process_exited(identity.process.raw())? || child.try_wait()?.is_some() {
            if journal.rollback_known_good()?.is_some() {
                continue;
            }
            return Err(SupervisorError::ChildExited(
                "after health message and before acknowledgement".to_owned(),
            ));
        }
        if let Err(error) = write_exact(
            pipe.handle.raw(),
            &[HEALTH_ACK_BYTE],
            Instant::now() + HEALTH_TIMEOUT,
            None,
        ) {
            let _ = child.kill();
            let _ = child.wait();
            if journal.rollback_known_good()?.is_some() {
                continue;
            }
            return Err(error);
        }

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

pub(super) fn notify() -> Result<(), SupervisorError> {
    if !super::is_supervised_child() {
        return Ok(());
    }
    if APP_READY_ACKED.load(Ordering::Acquire) {
        return Ok(());
    }
    if APP_READY_ACKED
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return Ok(());
    }

    let result = notify_once();
    if result.is_err() {
        APP_READY_ACKED.store(false, Ordering::Release);
    }
    result
}

fn notify_once() -> Result<(), SupervisorError> {
    let pipe_name = env::var(PIPE_ENV).map_err(|_| SupervisorError::HealthRejected)?;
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
    let deadline = Instant::now() + HEALTH_TIMEOUT;
    let pipe_wide = wide(&pipe_name);
    let timeout = timeout_ms(deadline)?;
    if unsafe { WaitNamedPipeW(pipe_wide.as_ptr(), timeout) } == 0 {
        return Err(io::Error::last_os_error().into());
    }
    let raw = unsafe {
        CreateFileW(
            pipe_wide.as_ptr(),
            0xc000_0000,
            0,
            ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_OVERLAPPED,
            ptr::null_mut(),
        )
    };
    let pipe = OwnedHandle::new(raw)?;
    write_frame(pipe.raw(), &bytes, deadline, None)?;
    let mut ack = [0u8; 1];
    read_exact(pipe.raw(), &mut ack, deadline, None)?;
    if ack[0] != HEALTH_ACK_BYTE {
        return Err(SupervisorError::HealthRejected);
    }
    env::remove_var(CHALLENGE_ENV);
    Ok(())
}

fn selected_slot(journal: &ActivationJournal, pending: Option<&HealthChallenge>) -> String {
    pending
        .map(|challenge| challenge.slot().to_owned())
        .unwrap_or_else(|| journal.state().known_good.clone())
}

fn pending_challenge(
    journal: &ActivationJournal,
) -> Result<Option<HealthChallenge>, SupervisorError> {
    match journal.state().phase {
        Phase::PendingHealth => journal
            .state()
            .candidate
            .clone()
            .map(Some)
            .ok_or(SupervisorError::MissingChallenge),
        Phase::Confirmed | Phase::RolledBack => Ok(None),
    }
}

fn verify_materialized_windows_slot(
    data_dir: &Path,
    slot: &str,
    expected_digest: &str,
) -> Result<PathBuf, SupervisorError> {
    let slots_dir = data_dir.join("update-slots");
    let slots_metadata = fs::symlink_metadata(&slots_dir)?;
    if !slots_metadata.file_type().is_dir() || slots_metadata.file_type().is_symlink() {
        return Err(update_bundle::BundleError::InvalidArchive(
            "Windows slot root is not a real directory".to_owned(),
        )
        .into());
    }

    let slot_dir = slots_dir.join(slot);
    let slot_metadata = fs::symlink_metadata(&slot_dir)?;
    if !slot_metadata.file_type().is_dir() || slot_metadata.file_type().is_symlink() {
        return Err(update_bundle::BundleError::InvalidArchive(
            "Windows slot is not a real directory".to_owned(),
        )
        .into());
    }

    let marker_path = slot_dir.join(WINDOWS_SLOT_MARKER);
    let marker_metadata = fs::symlink_metadata(&marker_path)?;
    if !marker_metadata.file_type().is_file() || marker_metadata.file_type().is_symlink() {
        return Err(update_bundle::BundleError::InvalidArchive(
            "Windows slot marker is not a regular file".to_owned(),
        )
        .into());
    }
    if fs::read_to_string(marker_path)?.trim() != expected_digest {
        return Err(update_bundle::BundleError::DigestMismatch.into());
    }

    let app_dir = slot_dir.join(WINDOWS_SLOT_APP_DIR);
    let app_metadata = fs::symlink_metadata(&app_dir)?;
    if !app_metadata.file_type().is_dir() || app_metadata.file_type().is_symlink() {
        return Err(update_bundle::BundleError::InvalidArchive(
            "Windows app directory is not a real directory".to_owned(),
        )
        .into());
    }
    let executable = app_dir.join(WINDOWS_SLOT_EXECUTABLE);
    let executable_metadata = fs::symlink_metadata(&executable)?;
    if !executable_metadata.file_type().is_file() || executable_metadata.file_type().is_symlink() {
        return Err(update_bundle::BundleError::InvalidArchive(
            "Windows app executable is not a regular file".to_owned(),
        )
        .into());
    }

    let mut has_app_dir = false;
    let mut has_marker = false;
    for entry in fs::read_dir(&slot_dir)? {
        match entry?.file_name().to_str() {
            Some(WINDOWS_SLOT_APP_DIR) => has_app_dir = true,
            Some(WINDOWS_SLOT_MARKER) => has_marker = true,
            _ => {
                return Err(update_bundle::BundleError::InvalidArchive(
                    "unexpected Windows slot entry".to_owned(),
                )
                .into());
            }
        }
    }
    if !has_app_dir || !has_marker {
        return Err(update_bundle::BundleError::InvalidArchive(
            "Windows slot is incomplete".to_owned(),
        )
        .into());
    }
    Ok(executable)
}

fn confirm_after_validated_message(
    journal: &mut ActivationJournal,
    received: Option<HealthChallenge>,
) -> Result<(), SupervisorError> {
    let durable = pending_challenge(journal)?;
    if received != durable {
        return Err(SupervisorError::ChallengeMismatch);
    }
    if let Some(challenge) = durable {
        journal.confirm_health(&challenge)?;
    }
    Ok(())
}

fn wait_for_ready(
    pipe: &HealthPipe,
    child: &ChildIdentity,
    user_sid: &str,
    expected: Option<&HealthChallenge>,
    deadline: Instant,
) -> Result<Option<HealthChallenge>, SupervisorError> {
    connect_pipe(pipe.handle.raw(), child.process.raw(), deadline)?;
    let mut length = [0u8; 4];
    read_exact(
        pipe.handle.raw(),
        &mut length,
        deadline,
        Some(child.process.raw()),
    )?;
    verify_peer(pipe.handle.raw(), child, user_sid)?;
    let length = u32::from_le_bytes(length) as usize;
    if length == 0 || length > MAX_HEALTH_MESSAGE_BYTES {
        return Err(SupervisorError::HealthRejected);
    }
    let mut bytes = vec![0u8; length];
    read_exact(
        pipe.handle.raw(),
        &mut bytes,
        deadline,
        Some(child.process.raw()),
    )?;
    let ChildMessage::AppReady { challenge } = serde_json::from_slice(&bytes)?;
    if challenge.as_ref() != expected {
        return Err(SupervisorError::ChallengeMismatch);
    }
    if process_exited(child.process.raw())? {
        return Err(SupervisorError::ChildExited(
            "before health confirmation".to_owned(),
        ));
    }
    Ok(challenge)
}

fn connect_pipe(
    pipe: HANDLE,
    child_process: HANDLE,
    deadline: Instant,
) -> Result<(), SupervisorError> {
    let event = create_event()?;
    let mut overlapped = OVERLAPPED {
        hEvent: event.raw(),
        ..OVERLAPPED::default()
    };
    if unsafe { ConnectNamedPipe(pipe, &mut overlapped) } != 0 {
        return Ok(());
    }
    match unsafe { GetLastError() } {
        ERROR_PIPE_CONNECTED => Ok(()),
        ERROR_IO_PENDING => {
            wait_for_overlapped(
                pipe,
                &overlapped,
                event.raw(),
                Some(child_process),
                deadline,
            )?;
            Ok(())
        }
        _ => Err(io::Error::last_os_error().into()),
    }
}

fn read_exact(
    pipe: HANDLE,
    output: &mut [u8],
    deadline: Instant,
    child_process: Option<HANDLE>,
) -> Result<(), SupervisorError> {
    let mut offset = 0;
    while offset < output.len() {
        let event = create_event()?;
        let mut overlapped = OVERLAPPED {
            hEvent: event.raw(),
            ..OVERLAPPED::default()
        };
        let mut transferred = 0u32;
        let success = unsafe {
            ReadFile(
                pipe,
                output[offset..].as_mut_ptr(),
                (output.len() - offset) as u32,
                &mut transferred,
                &mut overlapped,
            )
        };
        if success == 0 {
            let error = unsafe { GetLastError() };
            if error != ERROR_IO_PENDING {
                return Err(io::Error::from_raw_os_error(error as i32).into());
            }
            transferred =
                wait_for_overlapped(pipe, &overlapped, event.raw(), child_process, deadline)?;
        }
        if transferred == 0 {
            return Err(SupervisorError::HealthRejected);
        }
        offset += transferred as usize;
    }
    Ok(())
}

fn write_exact(
    pipe: HANDLE,
    input: &[u8],
    deadline: Instant,
    child_process: Option<HANDLE>,
) -> Result<(), SupervisorError> {
    let mut offset = 0;
    while offset < input.len() {
        let event = create_event()?;
        let mut overlapped = OVERLAPPED {
            hEvent: event.raw(),
            ..OVERLAPPED::default()
        };
        let mut transferred = 0u32;
        let success = unsafe {
            WriteFile(
                pipe,
                input[offset..].as_ptr(),
                (input.len() - offset) as u32,
                &mut transferred,
                &mut overlapped,
            )
        };
        if success == 0 {
            let error = unsafe { GetLastError() };
            if error != ERROR_IO_PENDING {
                return Err(io::Error::from_raw_os_error(error as i32).into());
            }
            transferred =
                wait_for_overlapped(pipe, &overlapped, event.raw(), child_process, deadline)?;
        }
        if transferred == 0 {
            return Err(SupervisorError::HealthRejected);
        }
        offset += transferred as usize;
    }
    Ok(())
}

fn write_frame(
    pipe: HANDLE,
    bytes: &[u8],
    deadline: Instant,
    child_process: Option<HANDLE>,
) -> Result<(), SupervisorError> {
    let length = u32::try_from(bytes.len()).map_err(|_| SupervisorError::HealthRejected)?;
    write_exact(pipe, &length.to_le_bytes(), deadline, child_process)?;
    write_exact(pipe, bytes, deadline, child_process)
}

fn wait_for_overlapped(
    pipe: HANDLE,
    overlapped: &OVERLAPPED,
    event: HANDLE,
    child_process: Option<HANDLE>,
    deadline: Instant,
) -> Result<u32, SupervisorError> {
    let timeout = match timeout_ms(deadline) {
        Ok(timeout) => timeout,
        Err(error) => {
            cancel_and_reap(pipe, overlapped, event)?;
            return Err(error);
        }
    };
    let wait = if let Some(child_process) = child_process {
        let handles = [event, child_process];
        unsafe { WaitForMultipleObjects(handles.len() as u32, handles.as_ptr(), 0, timeout) }
    } else {
        unsafe { WaitForSingleObject(event, timeout) }
    };
    if wait == WAIT_OBJECT_0 {
        let mut transferred = 0;
        if unsafe { GetOverlappedResult(pipe, overlapped, &mut transferred, 0) } == 0 {
            return Err(io::Error::last_os_error().into());
        }
        if Instant::now() > deadline {
            return Err(SupervisorError::HealthTimeout);
        }
        if let Some(process) = child_process {
            if process_exited(process)? {
                return Err(SupervisorError::ChildExited("during health IPC".to_owned()));
            }
        }
        return Ok(transferred);
    }

    let failure = if wait == WAIT_TIMEOUT {
        SupervisorError::HealthTimeout
    } else if child_process.is_some() && wait == WAIT_OBJECT_0 + 1 {
        SupervisorError::ChildExited("during health IPC".to_owned())
    } else if wait == WAIT_FAILED {
        io::Error::last_os_error().into()
    } else {
        SupervisorError::HealthRejected
    };
    cancel_and_reap(pipe, overlapped, event)?;
    Err(failure)
}

fn cancel_and_reap(
    pipe: HANDLE,
    overlapped: &OVERLAPPED,
    event: HANDLE,
) -> Result<(), SupervisorError> {
    if unsafe { CancelIoEx(pipe, overlapped) } == 0 {
        let error = unsafe { GetLastError() };
        if error != ERROR_NOT_FOUND {
            // The operation may already have completed. Keep its OVERLAPPED
            // storage alive until the event confirms that fact.
        }
    }
    if unsafe { WaitForSingleObject(event, u32::MAX) } != WAIT_OBJECT_0 {
        return Err(io::Error::last_os_error().into());
    }
    let mut transferred = 0;
    if unsafe { GetOverlappedResult(pipe, overlapped, &mut transferred, 0) } == 0 {
        let error = unsafe { GetLastError() };
        if error != ERROR_OPERATION_ABORTED && error != ERROR_NOT_FOUND {
            return Err(io::Error::from_raw_os_error(error as i32).into());
        }
    }
    Ok(())
}

fn verify_peer(
    pipe: HANDLE,
    child: &ChildIdentity,
    expected_user_sid: &str,
) -> Result<(), SupervisorError> {
    let mut peer_pid = 0u32;
    if unsafe { GetNamedPipeClientProcessId(pipe, &mut peer_pid) } == 0 || peer_pid != child.pid {
        return Err(SupervisorError::HealthRejected);
    }
    let peer_process = OwnedHandle::new(unsafe {
        OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            0,
            peer_pid,
        )
    })?;
    if process_creation_time(peer_process.raw())? != child.creation_time
        || process_exited(child.process.raw())?
    {
        return Err(SupervisorError::HealthRejected);
    }
    let peer_user_sid = impersonated_pipe_user_sid(pipe)?;
    if peer_user_sid != expected_user_sid {
        return Err(SupervisorError::HealthRejected);
    }
    Ok(())
}

fn current_user_sid() -> Result<String, SupervisorError> {
    let mut token = ptr::null_mut();
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return Err(io::Error::last_os_error().into());
    }
    let token = OwnedHandle::new(token)?;
    token_user_sid(token.raw())
}

fn impersonated_pipe_user_sid(pipe: HANDLE) -> Result<String, SupervisorError> {
    if unsafe { ImpersonateNamedPipeClient(pipe) } == 0 {
        return Err(io::Error::last_os_error().into());
    }
    let result = (|| {
        let mut token = ptr::null_mut();
        if unsafe { OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, 1, &mut token) } == 0 {
            return Err(io::Error::last_os_error().into());
        }
        let token = OwnedHandle::new(token)?;
        token_user_sid(token.raw())
    })();
    let reverted = unsafe { RevertToSelf() };
    if reverted == 0 {
        return Err(io::Error::last_os_error().into());
    }
    result
}

fn token_user_sid(token: HANDLE) -> Result<String, SupervisorError> {
    let mut required = 0u32;
    unsafe {
        GetTokenInformation(token, TokenUser, ptr::null_mut(), 0, &mut required);
    }
    if required < std::mem::size_of::<TOKEN_USER>() as u32 {
        return Err(io::Error::last_os_error().into());
    }
    let word_count = (required as usize).div_ceil(std::mem::size_of::<usize>());
    let mut buffer = vec![0usize; word_count];
    if unsafe {
        GetTokenInformation(
            token,
            TokenUser,
            buffer.as_mut_ptr().cast(),
            required,
            &mut required,
        )
    } == 0
    {
        return Err(io::Error::last_os_error().into());
    }
    let user = unsafe { &*(buffer.as_ptr().cast::<TOKEN_USER>()) };
    let mut sid_string = ptr::null_mut();
    if unsafe { ConvertSidToStringSidW(user.User.Sid, &mut sid_string) } == 0 {
        return Err(io::Error::last_os_error().into());
    }
    let length = unsafe {
        (0..)
            .take_while(|offset| *sid_string.add(*offset) != 0)
            .count()
    };
    let sid = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(sid_string, length) });
    unsafe { LocalFree(sid_string as HLOCAL) };
    Ok(sid)
}

fn process_creation_time(process: HANDLE) -> Result<u64, SupervisorError> {
    let mut creation = FILETIME::default();
    let mut exit = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    if unsafe { GetProcessTimes(process, &mut creation, &mut exit, &mut kernel, &mut user) } == 0 {
        return Err(io::Error::last_os_error().into());
    }
    Ok((u64::from(creation.dwHighDateTime) << 32) | u64::from(creation.dwLowDateTime))
}

fn process_exited(process: HANDLE) -> Result<bool, SupervisorError> {
    match unsafe { WaitForSingleObject(process, 0) } {
        WAIT_TIMEOUT => Ok(false),
        WAIT_OBJECT_0 => Ok(true),
        _ => Err(io::Error::last_os_error().into()),
    }
}

fn create_event() -> Result<OwnedHandle, SupervisorError> {
    OwnedHandle::new(unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) }).map_err(Into::into)
}

fn timeout_ms(deadline: Instant) -> Result<u32, SupervisorError> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return Err(SupervisorError::HealthTimeout);
    }
    let millis = remaining.as_millis().saturating_add(1);
    Ok(millis.min(u128::from(u32::MAX - 1)) as u32)
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

fn status_text(status: std::process::ExitStatus) -> String {
    status.code().map_or_else(
        || "terminated by signal".to_owned(),
        |code| code.to_string(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use std::process::Command;

    fn challenge(slot: &str) -> HealthChallenge {
        serde_json::from_str(&format!(
            r#"{{"slot":"{slot}","version":"2.0","bundleDigest":"{}","generation":1}}"#,
            "b".repeat(64)
        ))
        .unwrap()
    }

    fn spawn_helper(pipe_name: &str, challenge: Option<&HealthChallenge>, mode: &str) -> Child {
        let test_name = "update_supervisor::windows_launcher::tests::child_helper";
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .arg("--exact")
            .arg(test_name)
            .arg("--nocapture")
            .env("BORU_WINDOWS_HEALTH_HELPER", "1")
            .env("BORU_WINDOWS_HEALTH_MODE", mode)
            .env(PIPE_ENV, pipe_name)
            .env(CHILD_ENV, "1")
            .stdin(Stdio::null())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit());
        if let Some(challenge) = challenge {
            command.env(CHALLENGE_ENV, serde_json::to_string(challenge).unwrap());
        } else {
            command.env_remove(CHALLENGE_ENV);
        }
        command.spawn().unwrap()
    }

    fn connect_without_sending() -> OwnedHandle {
        let pipe_name = env::var(PIPE_ENV).unwrap();
        let pipe_name = wide(&pipe_name);
        let raw = unsafe {
            CreateFileW(
                pipe_name.as_ptr(),
                0xc000_0000,
                0,
                ptr::null(),
                OPEN_EXISTING,
                0,
                ptr::null_mut(),
            )
        };
        OwnedHandle::new(raw).unwrap()
    }

    #[test]
    fn child_helper() {
        if env::var_os("BORU_WINDOWS_HEALTH_HELPER").is_none() {
            return;
        }
        match env::var("BORU_WINDOWS_HEALTH_MODE").as_deref() {
            Ok("hold") => std::thread::sleep(Duration::from_secs(5)),
            Ok("exit") => {
                std::thread::sleep(Duration::from_millis(500));
                std::process::exit(17);
            }
            Ok("connect") => {
                let _pipe = connect_without_sending();
                std::thread::sleep(Duration::from_secs(5));
            }
            Ok("connect-exit") => {
                let _pipe = connect_without_sending();
                std::thread::sleep(Duration::from_millis(500));
                std::process::exit(17);
            }
            Ok("send") => notify().unwrap(),
            _ => std::process::exit(86),
        }
    }

    #[test]
    fn rejects_a_same_user_process_that_is_not_the_spawned_child() {
        let user_sid = current_user_sid().unwrap();
        let pipe = HealthPipe::create(&user_sid).unwrap();
        let expected_challenge = challenge("candidate-a");
        let mut child = spawn_helper(&pipe.name, Some(&expected_challenge), "hold");
        let identity = ChildIdentity::capture(&mut child).unwrap();
        let mut other = spawn_helper(&pipe.name, Some(&expected_challenge), "send");
        assert!(matches!(
            wait_for_ready(
                &pipe,
                &identity,
                &user_sid,
                Some(&expected_challenge),
                Instant::now() + Duration::from_secs(3)
            ),
            Err(SupervisorError::HealthRejected)
        ));
        let _ = other.kill();
        let _ = other.wait();
        let _ = child.kill();
        let _ = child.wait();
    }

    #[test]
    fn rejects_a_peer_with_a_different_process_creation_identity() {
        let user_sid = current_user_sid().unwrap();
        let pipe = HealthPipe::create(&user_sid).unwrap();
        let expected_challenge = challenge("candidate-a");
        let mut child = spawn_helper(&pipe.name, Some(&expected_challenge), "send");
        let mut identity = ChildIdentity::capture(&mut child).unwrap();
        identity.creation_time = identity.creation_time.saturating_add(1);
        assert!(matches!(
            wait_for_ready(
                &pipe,
                &identity,
                &user_sid,
                Some(&expected_challenge),
                Instant::now() + Duration::from_secs(3)
            ),
            Err(SupervisorError::HealthRejected)
        ));
        let _ = child.kill();
        let _ = child.wait();
    }

    #[test]
    fn overlapped_connect_deadline_is_bounded() {
        let user_sid = current_user_sid().unwrap();
        let pipe = HealthPipe::create(&user_sid).unwrap();
        let mut child = spawn_helper(&pipe.name, None, "hold");
        let identity = ChildIdentity::capture(&mut child).unwrap();
        let start = Instant::now();
        let result = wait_for_ready(
            &pipe,
            &identity,
            &user_sid,
            None,
            start + Duration::from_millis(50),
        );
        assert!(matches!(result, Err(SupervisorError::HealthTimeout)));
        assert!(start.elapsed() < Duration::from_secs(2));
        let _ = child.kill();
        let _ = child.wait();
    }

    #[test]
    fn overlapped_read_deadline_is_bounded_after_client_connects() {
        let user_sid = current_user_sid().unwrap();
        let pipe = HealthPipe::create(&user_sid).unwrap();
        let mut child = spawn_helper(&pipe.name, None, "connect");
        let identity = ChildIdentity::capture(&mut child).unwrap();
        connect_pipe(
            pipe.handle.raw(),
            identity.process.raw(),
            Instant::now() + Duration::from_secs(3),
        )
        .unwrap();
        let start = Instant::now();
        let result = read_exact(
            pipe.handle.raw(),
            &mut [0u8; 4],
            start + Duration::from_millis(50),
            Some(identity.process.raw()),
        );
        assert!(matches!(result, Err(SupervisorError::HealthTimeout)));
        assert!(start.elapsed() < Duration::from_secs(2));
        let _ = child.kill();
        let _ = child.wait();
    }

    #[test]
    fn child_exit_interrupts_the_overlapped_connect_wait() {
        let user_sid = current_user_sid().unwrap();
        let pipe = HealthPipe::create(&user_sid).unwrap();
        let mut child = spawn_helper(&pipe.name, None, "exit");
        let identity = ChildIdentity::capture(&mut child).unwrap();
        assert!(matches!(
            wait_for_ready(
                &pipe,
                &identity,
                &user_sid,
                None,
                Instant::now() + Duration::from_secs(3)
            ),
            Err(SupervisorError::ChildExited(_))
        ));
        let _ = child.wait();
    }

    #[test]
    fn child_exit_interrupts_the_overlapped_read_wait() {
        let user_sid = current_user_sid().unwrap();
        let pipe = HealthPipe::create(&user_sid).unwrap();
        let mut child = spawn_helper(&pipe.name, None, "connect-exit");
        let identity = ChildIdentity::capture(&mut child).unwrap();
        let start = Instant::now();
        let result = wait_for_ready(
            &pipe,
            &identity,
            &user_sid,
            None,
            start + Duration::from_secs(3),
        );
        assert!(result.is_err(), "{result:?}");
        assert!(start.elapsed() < Duration::from_secs(2));
        assert!(!child.wait().unwrap().success());
    }

    #[test]
    fn windows_slot_verification_checks_layout_and_bundle_digest() {
        let dir = tempfile::tempdir().unwrap();
        let slot = "a".repeat(64);
        let digest = "b".repeat(64);
        let app_dir = dir.path().join("update-slots").join(&slot).join("Boru");
        fs::create_dir_all(&app_dir).unwrap();
        let executable = app_dir.join("boru-desktop.exe");
        fs::write(&executable, b"verified executable fixture").unwrap();
        fs::write(app_dir.parent().unwrap().join(WINDOWS_SLOT_MARKER), &digest).unwrap();

        assert_eq!(
            verify_materialized_windows_slot(dir.path(), &slot, &digest).unwrap(),
            executable
        );
        assert!(matches!(
            verify_materialized_windows_slot(dir.path(), &slot, &"c".repeat(64)),
            Err(SupervisorError::Bundle(
                update_bundle::BundleError::DigestMismatch
            ))
        ));
    }

    #[test]
    fn wrong_challenge_leaves_the_durable_candidate_unconfirmed() {
        let dir = tempfile::tempdir().unwrap();
        let durable = challenge("candidate-a");
        let mut journal = pending_journal(dir.path(), &durable);
        let wrong = challenge("candidate-b");
        assert!(matches!(
            confirm_after_validated_message(&mut journal, Some(wrong)),
            Err(SupervisorError::ChallengeMismatch)
        ));
        assert_eq!(journal.state().phase, Phase::PendingHealth);
        assert_eq!(journal.state().candidate.as_ref(), Some(&durable));
        assert_eq!(journal.state().known_good, INSTALLED_SLOT);
    }

    #[test]
    fn wrong_challenge_over_pipe_leaves_the_durable_candidate_unconfirmed() {
        let dir = tempfile::tempdir().unwrap();
        let durable = challenge("candidate-a");
        let mut journal = pending_journal(dir.path(), &durable);
        let wrong = challenge("candidate-b");
        let user_sid = current_user_sid().unwrap();
        let pipe = HealthPipe::create(&user_sid).unwrap();
        let mut child = spawn_helper(&pipe.name, Some(&wrong), "send");
        let identity = ChildIdentity::capture(&mut child).unwrap();
        assert!(matches!(
            wait_for_ready(
                &pipe,
                &identity,
                &user_sid,
                Some(&durable),
                Instant::now() + Duration::from_secs(3)
            ),
            Err(SupervisorError::ChallengeMismatch)
        ));
        assert!(matches!(
            confirm_after_validated_message(&mut journal, Some(wrong)),
            Err(SupervisorError::ChallengeMismatch)
        ));
        assert_eq!(journal.state().phase, Phase::PendingHealth);
        assert_eq!(journal.state().candidate.as_ref(), Some(&durable));
        let _ = child.kill();
        let _ = child.wait();
    }

    #[test]
    fn confirmed_journal_selects_only_known_good_and_pending_candidate_recovers() {
        let dir = tempfile::tempdir().unwrap();
        let durable = challenge("candidate-a");
        let mut journal = pending_journal(dir.path(), &durable);

        assert_eq!(selected_slot(&journal, Some(&durable)), durable.slot());

        // A restart before AppReady confirmation must discard pending intent;
        // launcher selection then falls back to the installed known-good slot.
        journal.recover().unwrap();
        assert_eq!(journal.state().phase, Phase::RolledBack);
        assert_eq!(journal.state().known_good, INSTALLED_SLOT);
        assert!(pending_challenge(&journal).unwrap().is_none());
        assert_eq!(selected_slot(&journal, None), INSTALLED_SLOT);
    }

    #[test]
    fn rollback_after_missing_or_mismatched_ack_keeps_known_good() {
        let dir = tempfile::tempdir().unwrap();
        let durable = challenge("candidate-a");
        let mut journal = pending_journal(dir.path(), &durable);
        assert!(matches!(
            confirm_after_validated_message(&mut journal, None),
            Err(SupervisorError::ChallengeMismatch)
        ));
        journal.recover().unwrap();
        assert_eq!(journal.state().phase, Phase::RolledBack);
        assert_eq!(journal.state().known_good, INSTALLED_SLOT);
        assert!(journal.state().candidate.is_none());
    }

    #[test]
    fn exact_journal_challenge_confirms_only_after_child_message_validation() {
        let dir = tempfile::tempdir().unwrap();
        let durable = challenge("candidate-a");
        let mut journal = pending_journal(dir.path(), &durable);
        let user_sid = current_user_sid().unwrap();
        let pipe = HealthPipe::create(&user_sid).unwrap();
        let mut child = spawn_helper(&pipe.name, Some(&durable), "send");
        let identity = ChildIdentity::capture(&mut child).unwrap();
        let received = wait_for_ready(
            &pipe,
            &identity,
            &user_sid,
            Some(&durable),
            Instant::now() + Duration::from_secs(3),
        )
        .unwrap();
        assert_eq!(journal.state().phase, Phase::PendingHealth);
        confirm_after_validated_message(&mut journal, received).unwrap();
        assert_eq!(journal.state().phase, Phase::Confirmed);
        assert_eq!(journal.state().known_good, durable.slot());
        assert_eq!(selected_slot(&journal, None), durable.slot());
        assert!(journal.state().candidate.is_none());
        write_exact(
            pipe.handle.raw(),
            &[HEALTH_ACK_BYTE],
            Instant::now() + Duration::from_secs(3),
            None,
        )
        .unwrap();
        assert!(child.wait().unwrap().success());
    }

    fn pending_journal(directory: &Path, durable: &HealthChallenge) -> ActivationJournal {
        let path = directory.join(ACTIVATION_FILE);
        let mut journal = ActivationJournal::open(&path, INSTALLED_SLOT).unwrap();
        let state = serde_json::json!({
            "knownGood": INSTALLED_SLOT,
            "previousKnownGood": null,
            "candidate": durable,
            "phase": "pending_health",
            "generation": durable.generation(),
        });
        fs::write(&path, serde_json::to_vec(&state).unwrap()).unwrap();
        journal.reload().unwrap();
        journal
    }
}
