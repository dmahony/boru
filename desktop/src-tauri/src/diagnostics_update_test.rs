//! One-shot, debug-only signed updater staging protocol for native validation.
//!
//! Every input is supplied by the test fixture. Production updater configuration
//! and release builds are not consulted or changed by this module.

use std::{
    env,
    ffi::{OsStr, OsString},
    path::{Component, Path, PathBuf},
    process::Command,
};
use tauri_plugin_updater::UpdaterExt;
use url::{Host, Url};

use crate::{update_stage::StagedUpdate, update_supervisor};

pub(crate) const STAGE_TRIGGER_ENV: &str = "BORU_DIAGNOSTICS_UPDATE_STAGE_ONCE";
const PUBLIC_KEY_ENV: &str = "BORU_DIAGNOSTICS_UPDATE_PUBLIC_KEY";
const ENDPOINT_ENV: &str = "BORU_DIAGNOSTICS_UPDATE_ENDPOINT";
const DATA_DIR_ENV: &str = "BORU_DIAGNOSTICS_UPDATE_DATA_DIR";
const STAGE_TRIGGER_VALUE: &str = "once";
const MAX_PUBLIC_KEY_BYTES: usize = 512;

struct StageInputs {
    public_key: String,
    endpoint: Url,
    data_dir: PathBuf,
}

impl StageInputs {
    fn parse(
        trigger: &OsStr,
        public_key: &str,
        endpoint: &str,
        data_dir: PathBuf,
    ) -> anyhow::Result<Self> {
        anyhow::ensure!(
            trigger.to_str() == Some(STAGE_TRIGGER_VALUE),
            "invalid one-shot staging trigger"
        );
        anyhow::ensure!(
            !public_key.is_empty()
                && public_key.len() <= MAX_PUBLIC_KEY_BYTES
                && public_key.trim() == public_key
                && !public_key.bytes().any(|byte| byte.is_ascii_whitespace()),
            "invalid diagnostics updater public key"
        );
        let endpoint = validate_loopback_endpoint(endpoint)?;
        validate_data_dir(&data_dir)?;
        Ok(Self {
            public_key: public_key.to_owned(),
            endpoint,
            data_dir,
        })
    }
}

/// Carry the trigger to only the first successfully spawned supervised child.
pub(crate) struct OneShotStageTrigger(Option<OsString>);

impl OneShotStageTrigger {
    #[cfg(all(
        any(target_os = "linux", windows),
        feature = "diagnostics-test",
        debug_assertions
    ))]
    pub(crate) fn from_environment() -> Self {
        Self(env::var_os(STAGE_TRIGGER_ENV))
    }

    pub(crate) fn is_armed(&self) -> bool {
        self.0.is_some()
    }

    pub(crate) fn forward_to(&self, command: &mut Command) {
        if let Some(value) = self.0.as_ref() {
            command.env(STAGE_TRIGGER_ENV, value);
        }
    }

    /// Consume after a successful spawn; the caller also removes it from its env.
    pub(crate) fn consume_after_spawn(&mut self) -> bool {
        self.0.take().is_some()
    }
}

pub(crate) fn launcher_data_dir_override() -> Result<Option<PathBuf>, String> {
    if let Some(trigger) = env::var_os(STAGE_TRIGGER_ENV) {
        return read_stage_inputs(trigger)
            .map(|inputs| Some(inputs.data_dir))
            .map_err(|error| error.to_string());
    }
    env::var_os(DATA_DIR_ENV)
        .map(|raw| {
            let path = PathBuf::from(raw);
            validate_data_dir(&path).map_err(|error| error.to_string())?;
            Ok(path)
        })
        .transpose()
}

pub(crate) fn data_dir_override() -> Result<Option<PathBuf>, String> {
    launcher_data_dir_override()
}

pub(crate) fn selected_data_dir(
    default: PathBuf,
    explicit: Option<PathBuf>,
) -> anyhow::Result<PathBuf> {
    match explicit {
        Some(path) => {
            validate_data_dir(&path)?;
            Ok(path)
        }
        None => Ok(default),
    }
}

fn read_stage_inputs(trigger: OsString) -> anyhow::Result<StageInputs> {
    parse_stage_inputs(
        Some(trigger),
        env::var(PUBLIC_KEY_ENV).ok(),
        env::var(ENDPOINT_ENV).ok(),
        env::var_os(DATA_DIR_ENV).map(PathBuf::from),
    )?
    .ok_or_else(|| anyhow::anyhow!("missing one-shot staging trigger"))
}

fn parse_stage_inputs(
    trigger: Option<OsString>,
    public_key: Option<String>,
    endpoint: Option<String>,
    data_dir: Option<PathBuf>,
) -> anyhow::Result<Option<StageInputs>> {
    let Some(trigger) = trigger else {
        return Ok(None);
    };
    let public_key =
        public_key.ok_or_else(|| anyhow::anyhow!("missing diagnostics updater public key"))?;
    let endpoint =
        endpoint.ok_or_else(|| anyhow::anyhow!("missing diagnostics updater endpoint"))?;
    let data_dir =
        data_dir.ok_or_else(|| anyhow::anyhow!("missing diagnostics updater data directory"))?;
    StageInputs::parse(&trigger, &public_key, &endpoint, data_dir).map(Some)
}

fn validate_loopback_endpoint(raw: &str) -> anyhow::Result<Url> {
    let endpoint = Url::parse(raw)?;
    anyhow::ensure!(
        endpoint.scheme() == "http",
        "endpoint must use loopback HTTP"
    );
    anyhow::ensure!(
        endpoint.port().is_some(),
        "endpoint must include an explicit port"
    );
    anyhow::ensure!(
        endpoint.username().is_empty()
            && endpoint.password().is_none()
            && endpoint.query().is_none()
            && endpoint.fragment().is_none(),
        "endpoint must not contain credentials, query, or fragment"
    );
    let is_loopback = match endpoint.host() {
        Some(Host::Ipv4(address)) => address.is_loopback(),
        Some(Host::Ipv6(address)) => address.is_loopback(),
        Some(Host::Domain(_)) => false,
        None => false,
    };
    anyhow::ensure!(is_loopback, "endpoint host must be loopback");
    Ok(endpoint)
}

fn validate_data_dir(path: &Path) -> anyhow::Result<()> {
    anyhow::ensure!(path.is_absolute(), "data directory must be absolute");
    anyhow::ensure!(
        !path
            .components()
            .any(|component| component == Component::ParentDir),
        "data directory must not contain parent traversal"
    );
    anyhow::ensure!(
        path.components()
            .any(|component| matches!(component, Component::Normal(_))),
        "filesystem root cannot be used as the test data directory"
    );
    Ok(())
}

pub(crate) fn maybe_stage_signed_update(
    app: &tauri::AppHandle,
    data_dir: &Path,
) -> anyhow::Result<bool> {
    let staged = run_if_triggered(env::var_os(STAGE_TRIGGER_ENV), |trigger| {
        eprintln!("BORU_DIAGNOSTICS_UPDATE_TRIGGER_SEEN");
        anyhow::ensure!(
            update_supervisor::is_supervised_child(),
            "signed test staging requires a launcher-supervised child"
        );
        let inputs = read_stage_inputs(trigger)?;
        anyhow::ensure!(
            inputs.data_dir == data_dir,
            "launcher and staging data directories differ"
        );

        let updater = app
            .updater_builder()
            .pubkey(inputs.public_key)
            .endpoints(vec![inputs.endpoint])?
            .build()?;
        let staged = tauri::async_runtime::block_on(async {
            let update = match updater.check().await {
                Ok(Some(update)) => update,
                Ok(None) => {
                    return Err(tauri_plugin_updater::Error::Network(
                        "loopback updater returned no candidate".into(),
                    ));
                }
                Err(error) => {
                    eprintln!("BORU_DIAGNOSTICS_UPDATE_CHECK_REJECTED: {error}");
                    return Err(error);
                }
            };
            match StagedUpdate::download(update, |_, _| {}, || {}).await {
                Ok(staged) => Ok(staged),
                Err(error) => {
                    eprintln!("BORU_DIAGNOSTICS_UPDATE_DOWNLOAD_REJECTED: {error}");
                    Err(error)
                }
            }
        })?;
        update_supervisor::stage_signed_update(staged, &inputs.data_dir, "Boru")?;
        Ok(())
    })?;
    Ok(staged.is_some())
}

fn run_if_triggered<T>(
    trigger: Option<OsString>,
    run: impl FnOnce(OsString) -> anyhow::Result<T>,
) -> anyhow::Result<Option<T>> {
    trigger.map(run).transpose()
}

#[cfg(test)]
mod tests {
    use super::{
        parse_stage_inputs, run_if_triggered, selected_data_dir, validate_data_dir,
        validate_loopback_endpoint, OneShotStageTrigger, StageInputs, DATA_DIR_ENV, ENDPOINT_ENV,
        PUBLIC_KEY_ENV, STAGE_TRIGGER_ENV, STAGE_TRIGGER_VALUE,
    };
    use std::{
        ffi::OsString,
        io::{Read, Write},
        net::{TcpListener, TcpStream},
        path::PathBuf,
        process::Command,
        thread,
    };

    fn disposable_data_dir() -> PathBuf {
        std::env::temp_dir().join("boru-updater-test")
    }

    #[test]
    fn accepts_only_loopback_http_endpoints_with_explicit_ports() {
        assert!(validate_loopback_endpoint("http://127.0.0.1:43127/update").is_ok());
        assert!(validate_loopback_endpoint("http://[::1]:43127/update").is_ok());
        for endpoint in [
            "https://127.0.0.1:43127/update",
            "http://192.0.2.1:43127/update",
            "http://localhost:43127/update",
            "http://localhost.evil.example:43127/update",
            "http://127.0.0.1/update",
            "http://user@127.0.0.1:43127/update",
            "http://127.0.0.1:43127/update?target=windows",
            "http://127.0.0.1:43127/update#fragment",
        ] {
            assert!(validate_loopback_endpoint(endpoint).is_err(), "{endpoint}");
        }
    }

    #[test]
    fn rejects_missing_or_invalid_test_inputs_and_never_falls_back() {
        let trigger = OsString::from(STAGE_TRIGGER_VALUE);
        let valid_key = Some("public-key".to_owned());
        let valid_endpoint = Some("http://127.0.0.1:43127/update".to_owned());
        let valid_data_dir = Some(disposable_data_dir());
        assert!(parse_stage_inputs(None, None, None, None)
            .expect("ordinary launch has no fixture inputs")
            .is_none());
        assert!(parse_stage_inputs(
            Some(trigger.clone()),
            None,
            valid_endpoint.clone(),
            valid_data_dir.clone()
        )
        .is_err());
        assert!(parse_stage_inputs(
            Some(trigger.clone()),
            valid_key.clone(),
            None,
            valid_data_dir.clone()
        )
        .is_err());
        assert!(parse_stage_inputs(
            Some(trigger.clone()),
            valid_key.clone(),
            valid_endpoint.clone(),
            None
        )
        .is_err());
        assert!(StageInputs::parse(
            &trigger,
            "public-key",
            "http://127.0.0.1:43127/update",
            disposable_data_dir()
        )
        .is_ok());
        assert!(StageInputs::parse(
            &OsString::from("wrong"),
            "public-key",
            "http://127.0.0.1:43127/update",
            disposable_data_dir()
        )
        .is_err());
        assert!(StageInputs::parse(
            &trigger,
            "",
            "http://127.0.0.1:43127/update",
            disposable_data_dir()
        )
        .is_err());
        assert!(StageInputs::parse(
            &trigger,
            "public-key",
            "http://example.com:43127/update",
            disposable_data_dir()
        )
        .is_err());
        assert!(validate_data_dir(PathBuf::from("relative/test").as_path()).is_err());
        assert!(
            validate_data_dir(std::env::temp_dir().join("..").join("boru-test").as_path()).is_err()
        );
        let root = std::env::current_dir()
            .unwrap()
            .ancestors()
            .last()
            .unwrap()
            .to_path_buf();
        assert!(validate_data_dir(root.as_path()).is_err());
        assert!(!DATA_DIR_ENV.is_empty());
    }

    #[test]
    fn ordinary_launch_without_stage_trigger_never_enters_updater_path() {
        let entered = std::cell::Cell::new(false);
        let result = run_if_triggered(None, |_| {
            entered.set(true);
            Ok(())
        })
        .unwrap();

        assert!(result.is_none());
        assert!(!entered.get());
    }

    #[test]
    fn stage_trigger_is_forwarded_once_across_relaunches() {
        let mut trigger = OneShotStageTrigger(Some(OsString::from(STAGE_TRIGGER_VALUE)));
        let mut first = Command::new("boru-desktop");
        trigger.forward_to(&mut first);
        let expected = OsString::from(STAGE_TRIGGER_VALUE);
        assert_eq!(
            first
                .get_envs()
                .find(|(name, _)| *name == STAGE_TRIGGER_ENV)
                .and_then(|(_, value)| value),
            Some(expected.as_os_str())
        );
        assert!(trigger.consume_after_spawn());
        assert!(!trigger.consume_after_spawn());

        let mut relaunch = Command::new("boru-desktop");
        trigger.forward_to(&mut relaunch);
        assert!(relaunch
            .get_envs()
            .all(|(name, _)| name != STAGE_TRIGGER_ENV));
    }

    #[test]
    fn supervised_child_request_helper() {
        if std::env::var_os("BORU_DIAGNOSTICS_REQUEST_HELPER").is_none() {
            return;
        }
        let inputs = super::read_stage_inputs(
            std::env::var_os(STAGE_TRIGGER_ENV).expect("supervisor forwarded trigger"),
        )
        .expect("child parses forwarded updater inputs");
        let address = format!(
            "{}:{}",
            inputs.endpoint.host_str().unwrap(),
            inputs.endpoint.port().unwrap()
        );
        let mut stream = TcpStream::connect(address).expect("connect to loopback updater fixture");
        let path = inputs.endpoint.path();
        write!(
            stream,
            "GET {path} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n",
            inputs.endpoint.host_str().unwrap()
        )
        .unwrap();
        let mut response = [0u8; 512];
        let count = stream.read(&mut response).unwrap();
        let response = String::from_utf8_lossy(&response[..count]);
        assert!(response.starts_with("HTTP/1.1 500"), "{response}");
    }

    #[test]
    fn forwarded_trigger_reaches_child_and_makes_loopback_request() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let endpoint = format!(
            "http://127.0.0.1:{}/update",
            listener.local_addr().unwrap().port()
        );
        assert!(!endpoint.is_empty());
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let (observed_tx, observed_rx) = std::sync::mpsc::channel();
        let server = thread::spawn(move || {
            ready_tx.send(()).unwrap();
            let (mut stream, peer) = listener.accept().expect("accept updater request");
            stream
                .set_read_timeout(Some(std::time::Duration::from_secs(2)))
                .unwrap();
            let mut request = Vec::new();
            let mut bytes = [0u8; 4096];
            while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                let count = stream.read(&mut bytes).expect("read updater request");
                if count == 0 {
                    break;
                }
                request.extend_from_slice(&bytes[..count]);
            }
            stream.write_all(b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
            observed_tx
                .send((peer, String::from_utf8_lossy(&request).into_owned()))
                .unwrap();
        });
        ready_rx
            .recv_timeout(std::time::Duration::from_secs(2))
            .expect("server ready before child launch");
        let data_dir =
            std::env::temp_dir().join(format!("boru-updater-child-{}", std::process::id()));
        std::fs::create_dir_all(&data_dir).unwrap();
        let mut child = Command::new(std::env::current_exe().unwrap())
            .arg("--exact")
            .arg("diagnostics_update_test::tests::supervised_child_request_helper")
            .arg("--nocapture")
            .env("BORU_DIAGNOSTICS_REQUEST_HELPER", "1")
            .env(STAGE_TRIGGER_ENV, STAGE_TRIGGER_VALUE)
            .env(PUBLIC_KEY_ENV, "ephemeral-test-public-key")
            .env(ENDPOINT_ENV, &endpoint)
            .env(DATA_DIR_ENV, &data_dir)
            .spawn()
            .unwrap();
        let status = child.wait().unwrap();
        let (peer, request) = observed_rx
            .recv_timeout(std::time::Duration::from_secs(2))
            .expect("server observed an accepted request");
        server.join().expect("server thread completed");
        assert!(
            status.success(),
            "supervised-child test helper failed: {status}"
        );
        assert!(peer.ip().is_loopback(), "unexpected peer: {peer}");
        assert!(request.starts_with("GET /update HTTP/1.1"), "{request}");
        let _ = std::fs::remove_dir_all(data_dir);
    }

    #[test]
    fn explicit_test_data_directory_is_selected_without_user_profile_fallback() {
        let default = std::env::temp_dir().join("user/boru-profile");
        let explicit = disposable_data_dir();
        assert_eq!(
            selected_data_dir(default.clone(), Some(explicit.clone())).unwrap(),
            explicit
        );
        assert_eq!(selected_data_dir(default.clone(), None).unwrap(), default);
        assert!(selected_data_dir(default, Some(PathBuf::from("relative/test"))).is_err());
    }
}
