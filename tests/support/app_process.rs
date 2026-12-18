//! Isolated subprocess supervisor for application integration tests.
use serde_json::{json, Value};
use std::net::{SocketAddr, TcpStream};
use std::sync::atomic::{AtomicU64, Ordering};
use std::{
    ffi::OsStr,
    io::{BufRead, BufReader, Read, Write},
    path::Path,
    process::{Child, Command, ExitStatus, Stdio},
    sync::mpsc::{self, Receiver, RecvTimeoutError},
    thread,
    time::{Duration, Instant},
};
use tempfile::TempDir;

/// Bounded client for the opt-in loopback JSON-RPC endpoint used by Iced peers.
/// It intentionally accepts an explicit loopback address and never retries writes.
pub struct McpClient {
    address: SocketAddr,
    timeout: Duration,
    /// Timestamp of the last rate-limited action, so back-to-back calls do not
    /// trip the application's 10-actions/sec burst limiter.
    last_action: std::sync::Mutex<Option<Instant>>,
}

/// Methods the application's GUI action rate limiter counts.
fn is_rate_limited_action(method: &str) -> bool {
    matches!(method, "boru_send_gui_action")
        || matches!(
            method,
            "boru_grant_file_read_access" | "boru_get_local_shared_files"
        )
        || (method.starts_with("boru_gui_")
            && !matches!(
                method,
                "boru_gui_get_action_status" | "boru_gui_wait_for_state"
            ))
}

impl McpClient {
    pub fn new(address: SocketAddr, timeout: Duration) -> Result<Self, String> {
        if !address.ip().is_loopback() {
            return Err("MCP test client requires a loopback address".into());
        }
        if timeout.is_zero() || timeout > Duration::from_secs(120) {
            return Err("MCP timeout must be between 1ms and 120s".into());
        }
        Ok(Self {
            address,
            timeout,
            last_action: std::sync::Mutex::new(None),
        })
    }
    pub fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        static NEXT_ID: AtomicU64 = AtomicU64::new(1);
        if method.is_empty() || method.len() > 128 || method.chars().any(char::is_control) {
            return Err("invalid MCP method".into());
        }
        if is_rate_limited_action(method) {
            // The app allows one GUI action per 100 ms; keep a small margin.
            let min_gap = Duration::from_millis(130);
            let mut last = self.last_action.lock().expect("throttle lock");
            if let Some(previous) = *last {
                let elapsed = previous.elapsed();
                if elapsed < min_gap {
                    thread::sleep(min_gap - elapsed);
                }
            }
            *last = Some(Instant::now());
        }
        let request = json!({"jsonrpc":"2.0", "id":NEXT_ID.fetch_add(1, Ordering::Relaxed), "method":method, "params":params});
        let mut stream =
            TcpStream::connect_timeout(&self.address, self.timeout).map_err(|e| e.to_string())?;
        stream
            .set_read_timeout(Some(self.timeout))
            .map_err(|e| e.to_string())?;
        stream
            .set_write_timeout(Some(self.timeout))
            .map_err(|e| e.to_string())?;
        let mut bytes = serde_json::to_vec(&request).map_err(|e| e.to_string())?;
        if bytes.len() > 64 * 1024 {
            return Err("MCP request exceeds 64 KiB".into());
        }
        bytes.push(b'\n');
        stream.write_all(&bytes).map_err(|e| e.to_string())?;
        let mut response = Vec::with_capacity(1024);
        let mut chunk = [0u8; 1024];
        loop {
            let n = stream.read(&mut chunk).map_err(|e| e.to_string())?;
            if n == 0 {
                return Err("MCP peer closed without a response".into());
            }
            let end = chunk[..n].iter().position(|b| *b == b'\n').unwrap_or(n);
            response.extend_from_slice(&chunk[..end]);
            if response.len() > 1024 * 1024 {
                return Err("MCP response exceeds 1 MiB".into());
            }
            if end < n {
                break;
            }
        }
        let value: Value = serde_json::from_slice(&response)
            .map_err(|e| format!("invalid MCP JSON-RPC response: {e}"))?;
        if let Some(error) = value.get("error") {
            return Err(format!("MCP {method} error: {error}"));
        }
        Ok(value.get("result").cloned().unwrap_or(value))
    }
    pub fn ping(&self) -> Result<Value, String> {
        self.call("boru_ping", json!({}))
    }
    pub fn add_peer_address(&self, node_id: &str, addr: SocketAddr) -> Result<Value, String> {
        if !addr.ip().is_loopback() {
            return Err("peer address must be loopback".into());
        }
        self.call(
            "boru_add_peer_address",
            json!({"node_id":node_id,"addr":addr.to_string()}),
        )
    }
    /// Queue the normal signed friend-request application action.
    pub fn send_friend_request(&self, peer_id: &str, key: &str) -> Result<Value, String> {
        self.action(
            json!({"command":"test_send_friend_request","peer_id":peer_id}),
            key,
        )
    }
    /// Queue the normal friend-request acceptance application action.
    pub fn accept_friend_request(&self, request_id: &str, key: &str) -> Result<Value, String> {
        self.action(
            json!({"command":"test_accept_friend_request","request_id":request_id}),
            key,
        )
    }
    /// Queue the normal friends-sidebar "open direct chat" application action.
    pub fn open_friend_chat(&self, peer_id: &str, key: &str) -> Result<Value, String> {
        self.action(
            json!({"command":"test_open_friend_chat","peer_id":peer_id}),
            key,
        )
    }
    pub fn open_conversation(&self, peer_id: &str) -> Result<Value, String> {
        self.call(
            "boru_gui_open_conversation",
            json!({"conversation_id":peer_id}),
        )
    }
    pub fn set_composer(&self, text: &str) -> Result<Value, String> {
        self.call("boru_gui_set_composer", json!({"text":text}))
    }
    pub fn submit_composer(&self, key: &str) -> Result<Value, String> {
        self.action(json!({"command":"submit_composer"}), key)
    }
    pub fn browse_catalogue(&self, peer_id: &str) -> Result<Value, String> {
        self.call("boru_browse_peer_catalogue", json!({"peer_id":peer_id}))
    }
    pub fn download_file(&self, peer_id: &str, content_hash: &str) -> Result<Value, String> {
        self.call(
            "boru_download_file",
            json!({"peer_id":peer_id,"content_hash":content_hash}),
        )
    }
    pub fn grant_file_access(&self, content_hash: &str, grantee_id: &str) -> Result<Value, String> {
        self.call(
            "boru_grant_file_read_access",
            json!({"content_hash":content_hash,"grantee_id":grantee_id}),
        )
    }
    /// Read-only listing of files this node shares.
    pub fn local_shared_files(&self) -> Result<Value, String> {
        self.call("boru_get_local_shared_files", json!({}))
    }
    pub fn share_file(&self, path: &Path, key: &str) -> Result<Value, String> {
        self.action(
            json!({"command":"test_share_file","path":path.to_string_lossy()}),
            key,
        )
    }
    pub fn action(&self, command: Value, idempotency_key: &str) -> Result<Value, String> {
        self.call(
            "boru_send_gui_action",
            json!({"command":command,"idempotency_key":idempotency_key}),
        )
    }
    pub fn action_status(&self, action_id: &str) -> Result<Value, String> {
        self.call("boru_gui_get_action_status", json!({"action_id":action_id}))
    }
    pub fn pending_friend_requests(&self) -> Result<Value, String> {
        self.call("boru_get_pending_friend_requests", json!({}))
    }
    pub fn node_status(&self) -> Result<Value, String> {
        self.call("boru_get_node_status", json!({}))
    }
    pub fn room_status(&self, topic_hex: &str) -> Result<Value, String> {
        self.call("boru_get_room_status", json!({"room_id":topic_hex}))
    }
    pub fn received_messages(
        &self,
        sender_hex: &str,
        topic_hex: &str,
        limit: u64,
    ) -> Result<Value, String> {
        self.call(
            "boru_get_message_store",
            json!({"sender_hex":sender_hex,"topic_hex":topic_hex,"limit":limit}),
        )
    }
    /// Sender-side lifecycle evidence; `AckReceived` is distinct from store polling.
    pub fn delivery_telemetry(&self, topic_hex: &str, limit: u64) -> Result<Value, String> {
        self.call(
            "boru_get_delivery_telemetry",
            json!({"topic_hex":topic_hex,"limit":limit}),
        )
    }
    pub fn wait_for_delivery(
        &self,
        peer_hex: &str,
        topic_hex: &str,
        timeout_ms: u64,
    ) -> Result<Value, String> {
        self.call(
            "boru_wait_for_message_delivery",
            json!({"peer_hex":peer_hex,"topic_hex":topic_hex,"timeout_ms":timeout_ms.min(120_000)}),
        )
    }
    pub fn download_status(&self, download_id: i64) -> Result<Value, String> {
        self.call(
            "boru_get_download_status",
            json!({"download_id": download_id}),
        )
    }
    /// Read-only live Iced snapshot (includes tunnel projections).
    pub fn iced_state(&self) -> Result<Value, String> {
        self.call("boru_get_iced_state", json!({}))
    }
    /// Read-only persisted friend records (relationship + mailbox key presence).
    pub fn friend_status(&self) -> Result<Value, String> {
        self.call("boru_get_friend_status", json!({}))
    }
    /// Read-only durable direct-message rows and acknowledgement state for a peer.
    pub fn dm_status(&self, peer_id: &str, limit: u64) -> Result<Value, String> {
        self.call(
            "boru_get_dm_status",
            json!({"peer_id": peer_id, "limit": limit}),
        )
    }
    /// Read-only durable recipient mailbox store view.
    pub fn mailbox_status(&self) -> Result<Value, String> {
        self.call("boru_get_mailbox_status", json!({}))
    }
    /// Queue the normal share-local-service tunnel flow for a friend.
    pub fn share_tunnel(
        &self,
        peer_id: &str,
        port: u16,
        service_name: &str,
        is_http: bool,
        key: &str,
    ) -> Result<Value, String> {
        self.action(
            json!({
                "command": "test_share_tunnel",
                "peer_id": peer_id,
                "port": port,
                "service_name": service_name,
                "is_http": is_http
            }),
            key,
        )
    }
    /// Accept a received tunnel request (binds the loopback listener).
    pub fn accept_tunnel_request(&self, tunnel_id: &str, key: &str) -> Result<Value, String> {
        self.action(
            json!({"command": "test_accept_tunnel_request", "tunnel_id": tunnel_id}),
            key,
        )
    }
    /// Disconnect a received tunnel listener.
    pub fn disconnect_received_tunnel(
        &self,
        tunnel_id: &str,
        key: &str,
    ) -> Result<Value, String> {
        self.action(
            json!({"command": "test_disconnect_received_tunnel", "tunnel_id": tunnel_id}),
            key,
        )
    }
    /// Revoke and terminate an owned tunnel.
    pub fn stop_sharing_tunnel(&self, tunnel_id: &str, key: &str) -> Result<Value, String> {
        self.action(
            json!({"command": "test_stop_sharing_tunnel", "tunnel_id": tunnel_id}),
            key,
        )
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AppKind {
    Tauri,
    Iced,
}
#[derive(Debug)]
enum Output {
    Stdout(String),
    Stderr(String),
}
fn forward_output<R: Read + Send + 'static>(stream: R, is_out: bool, tx: mpsc::Sender<Output>) {
    thread::spawn(move || {
        for line in BufReader::new(stream).lines() {
            let Ok(line) = line else { break };
            if tx
                .send(if is_out {
                    Output::Stdout(line)
                } else {
                    Output::Stderr(line)
                })
                .is_err()
            {
                break;
            }
        }
    });
}

/// Build and spawn a child with the isolated profile env rooted at `root`.
fn spawn_isolated<I, S>(
    root: &Path,
    executable: impl AsRef<OsStr>,
    args: I,
) -> std::io::Result<(Child, Receiver<Output>)>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let config_dir = root.join("xdg-config");
    let xdg_data_dir = root.join("xdg-data");
    let cache_dir = root.join("xdg-cache");
    let runtime_dir = root.join("xdg-runtime");
    for dir in [&config_dir, &xdg_data_dir, &cache_dir, &runtime_dir] {
        std::fs::create_dir_all(dir)?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&runtime_dir, std::fs::Permissions::from_mode(0o700))?;
    }
    let mut child = Command::new(executable)
        .args(args)
        .env("BORU_DATA_DIR", root)
        .env("XDG_CONFIG_HOME", config_dir)
        .env("XDG_DATA_HOME", xdg_data_dir)
        .env("XDG_CACHE_HOME", cache_dir)
        .env("XDG_RUNTIME_DIR", runtime_dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let stdout = child.stdout.take().expect("piped stdout");
    let stderr = child.stderr.take().expect("piped stderr");
    let (tx, rx) = mpsc::channel();
    forward_output(stdout, true, tx.clone());
    forward_output(stderr, false, tx.clone());
    Ok((child, rx))
}

/// One child process with an isolated profile and captured stdout/stderr.
pub struct AppProcess {
    kind: AppKind,
    data_dir: TempDir,
    child: Child,
    rx: Receiver<Output>,
    output: Vec<Output>,
}
impl AppProcess {
    /// Spawn directly (without a shell wrapper) with a fresh isolated profile.
    pub fn spawn<I, S>(
        kind: AppKind,
        executable: impl AsRef<OsStr>,
        args: I,
    ) -> std::io::Result<Self>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let data_dir = tempfile::Builder::new().prefix("boru-peer-").tempdir()?;
        let (child, rx) = spawn_isolated(data_dir.path(), executable, args)?;
        Ok(Self {
            kind,
            data_dir,
            child,
            rx,
            output: Vec::new(),
        })
    }
    /// Terminate the child and relaunch it with the SAME isolated profile root.
    ///
    /// The `TempDir` (identity, SQLite stores, downloads) is retained, so this
    /// exercises persisted-state reopen. It is NOT a graceful shutdown: the
    /// child is killed and the profile directory is reused as-is.
    pub fn reopen<I, S>(&mut self, executable: impl AsRef<OsStr>, args: I) -> std::io::Result<()>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        if self.child.try_wait()?.is_none() {
            self.child.kill()?;
        }
        let _ = self.child.wait();
        let (child, rx) = spawn_isolated(self.data_dir.path(), executable, args)?;
        self.child = child;
        self.rx = rx;
        self.output.clear();
        Ok(())
    }
    pub fn kind(&self) -> AppKind {
        self.kind
    }
    pub fn data_dir(&self) -> &Path {
        self.data_dir.path()
    }
    pub fn pid(&self) -> u32 {
        self.child.id()
    }
    /// Wait for an exact stdout line; apps must emit a marker for semantic readiness.
    pub fn wait_ready(&mut self, marker: &str, timeout: Duration) -> Result<(), String> {
        let deadline = Instant::now() + timeout;
        loop {
            self.drain_until(deadline);
            if self
                .output
                .iter()
                .any(|o| matches!(o, Output::Stdout(s) if s == marker))
            {
                return Ok(());
            }
            if let Some(status) = self.child.try_wait().map_err(|e| e.to_string())? {
                return Err(format!(
                    "{} exited before readiness ({status}); output: {}",
                    self.kind_label(),
                    self.output_text()
                ));
            }
            if Instant::now() >= deadline {
                return Err(format!(
                    "timed out waiting for {marker:?}; output: {}",
                    self.output_text()
                ));
            }
        }
    }
    pub fn output(&mut self, timeout: Duration) -> Vec<String> {
        self.drain_until(Instant::now() + timeout);
        self.output
            .iter()
            .map(|o| match o {
                Output::Stdout(s) => format!("stdout: {s}"),
                Output::Stderr(s) => format!("stderr: {s}"),
            })
            .collect()
    }
    /// Terminate and reap the child. Child exposes no portable graceful-signal API.
    pub fn shutdown(&mut self, _timeout: Duration) -> std::io::Result<ExitStatus> {
        if let Some(status) = self.child.try_wait()? {
            return Ok(status);
        }
        self.child.kill()?;
        self.child.wait()
    }
    fn drain_until(&mut self, deadline: Instant) {
        loop {
            let now = Instant::now();
            if now >= deadline {
                return;
            }
            match self.rx.recv_timeout(deadline - now) {
                Ok(v) => self.output.push(v),
                Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => return,
            }
        }
    }
    fn output_text(&self) -> String {
        self.output
            .iter()
            .map(|o| match o {
                Output::Stdout(s) | Output::Stderr(s) => s.as_str(),
            })
            .collect::<Vec<_>>()
            .join(" | ")
    }
    fn kind_label(&self) -> &'static str {
        match self.kind {
            AppKind::Tauri => "Tauri",
            AppKind::Iced => "Iced",
        }
    }
}
impl Drop for AppProcess {
    fn drop(&mut self) {
        if self.child.try_wait().ok().flatten().is_none() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn isolated_profiles_readiness_outputs_shutdown() {
        let script = "printf 'READY\\n'; sleep 30";
        let mut a = AppProcess::spawn(AppKind::Iced, "sh", ["-c", script]).unwrap();
        let mut b = AppProcess::spawn(AppKind::Tauri, "sh", ["-c", script]).unwrap();
        assert_ne!(a.data_dir(), b.data_dir());
        assert_ne!(a.pid(), b.pid());
        a.wait_ready("READY", Duration::from_secs(2)).unwrap();
        b.wait_ready("READY", Duration::from_secs(2)).unwrap();
        assert!(a
            .output(Duration::ZERO)
            .iter()
            .any(|s| s == "stdout: READY"));
        assert!(a.shutdown(Duration::from_secs(1)).is_ok());
        assert!(b.shutdown(Duration::from_secs(1)).is_ok());
    }
    #[test]
    fn mcp_client_is_loopback_only_and_decodes_json_rpc() {
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            for expected_method in ["boru_ping", "boru_get_delivery_telemetry"] {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = String::new();
                BufReader::new(stream.try_clone().unwrap())
                    .read_line(&mut request)
                    .unwrap();
                let request: Value = serde_json::from_str(&request).unwrap();
                assert_eq!(request["method"], expected_method);
                if expected_method == "boru_get_delivery_telemetry" {
                    assert_eq!(request["params"]["topic_hex"], "abcd");
                    assert_eq!(request["params"]["limit"], 17);
                }
                let response = json!({"jsonrpc":"2.0", "id":request["id"], "result":{"ok":true}});
                writeln!(stream, "{}", response).unwrap();
            }
        });
        let client = McpClient::new(addr, Duration::from_secs(1)).unwrap();
        assert_eq!(client.ping().unwrap()["ok"], true);
        assert_eq!(client.delivery_telemetry("abcd", 17).unwrap()["ok"], true);
        server.join().unwrap();
        let non_loopback: SocketAddr = "192.0.2.1:8765".parse().unwrap();
        assert!(McpClient::new(non_loopback, Duration::from_secs(1)).is_err());
    }
    #[test]
    fn readiness_reports_early_exit_and_output() {
        let mut peer = AppProcess::spawn(
            AppKind::Tauri,
            "sh",
            ["-c", "echo startup-failed >&2; exit 7"],
        )
        .unwrap();
        assert!(peer
            .wait_ready("READY", Duration::from_secs(2))
            .unwrap_err()
            .contains("startup-failed"));
    }
}
