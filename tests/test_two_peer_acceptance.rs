//! Independent-peer acceptance test: two real `boru` GUI processes.
//!
//! Opt-in (`cargo test -- --ignored`) because it launches real desktop
//! processes on a private Xvfb display and needs a built `boru` binary in
//! `BORU_BIN`. Linux/X11 only.
//!
//! Proven here, using only the running application's own loopback MCP
//! controls and read-only observers:
//!
//! 1. two independent processes with distinct disposable data roots,
//! 2. a real signed friend request accepted through the normal handler using
//!    the receiver's actual pending request id (read-only observer),
//! 3. both processes open the SAME deterministic direct topic through the
//!    normal conversation-open / friends-sidebar handlers and each report a
//!    live gossip neighbor on it,
//! 4. unique-marker messages in BOTH directions through the normal composer,
//!    each correlated with the peer's persisted `message_store` row (matching
//!    message hash). Sender-side `AckReceived` telemetry is *recorded* but is
//!    not produced by the gossip direct-topic path — see
//!    `tests/iced_peer_acceptance_gaps.md`; this test does not fabricate it,
//! 5. a real file share/grant/catalogue/download correlated with the
//!    receiver's durable `boru_get_download_status` (complete, byte count,
//!    content hash),
//! 6. persisted-state reopen: terminate and relaunch the receiver on the same
//!    data root, then re-read the message row and download row.
//!
//! Nothing here seeds or edits SQLite and no application state is fabricated.
//!
//! Unsupported peer combinations (Tauri→Tauri, Tauri→Iced, Iced→Tauri) are
//! documented as NOT VERIFIED in `tests/iced_peer_acceptance_gaps.md` with
//! exact `path:symbol` evidence.

#[path = "support/app_process.rs"]
mod app_process;

use app_process::{AppKind, AppProcess, McpClient};
use serde_json::{json, Value};
use std::net::{SocketAddr, TcpListener, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

fn required_path(variable: &str) -> PathBuf {
    let path = std::env::var_os(variable)
        .unwrap_or_else(|| panic!("{variable} must point at a built `boru` executable"));
    let path = PathBuf::from(path);
    assert!(path.is_file(), "{variable} does not exist: {}", path.display());
    path
}

fn binary_sha256(path: &Path) -> String {
    let output = std::process::Command::new("sha256sum")
        .arg(path).output().expect("run sha256sum");
    assert!(output.status.success(), "sha256sum failed for {}", path.display());
    String::from_utf8(output.stdout).expect("sha256sum output is UTF-8")
        .split_whitespace().next().expect("sha256 digest").to_string()
}

fn required_revision(variable: &str) -> String {
    std::env::var(variable).unwrap_or_else(|_| panic!("{variable} must identify the source revision used to build the executable"))
}

fn free_tcp_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .expect("bind ephemeral tcp port")
        .local_addr()
        .expect("tcp local addr")
        .port()
}

fn free_udp_port() -> u16 {
    UdpSocket::bind("127.0.0.1:0")
        .expect("bind ephemeral udp port")
        .local_addr()
        .expect("udp local addr")
        .port()
}

static DISPLAY_SEQ: AtomicU32 = AtomicU32::new(0);

fn reserve_display() -> u32 {
    let base = 240 + (std::process::id() % 20) * 4;
    loop {
        let n = base + DISPLAY_SEQ.fetch_add(1, Ordering::Relaxed);
        if !Path::new(&format!("/tmp/.X11-unix/X{n}")).exists() {
            return n;
        }
    }
}

/// Owns the private Xvfb server used by the peer processes.
struct Xvfb {
    child: std::process::Child,
    display: u32,
}

impl Xvfb {
    fn start() -> Self {
        let display = reserve_display();
        let child = std::process::Command::new("Xvfb")
            .arg(format!(":{display}"))
            .args(["-screen", "0", "1024x768x24", "-nolisten", "tcp"])
            .spawn()
            .expect("spawn Xvfb (is Xvfb installed?)");
        let socket = format!("/tmp/.X11-unix/X{display}");
        let deadline = Instant::now() + Duration::from_secs(20);
        while !Path::new(&socket).exists() {
            assert!(
                Instant::now() < deadline,
                "Xvfb :{display} did not create {socket}"
            );
            std::thread::sleep(Duration::from_millis(100));
        }
        Self { child, display }
    }
}

impl Drop for Xvfb {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn peer_args(data_dir: &Path, bind_port: u16, mcp_port: u16, name: &str) -> Vec<String> {
    vec![
        "--data-dir".into(),
        data_dir.display().to_string(),
        "--bind-port".into(),
        bind_port.to_string(),
        "--no-dht".into(),
        "--no-relay".into(),
        "--mcp".into(),
        "--mcp-bind".into(),
        format!("127.0.0.1:{mcp_port}"),
        "--enable-gui-test-actions".into(),
        "--name".into(),
        name.into(),
    ]
}

fn wait_until<T>(what: &str, timeout: Duration, mut probe: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(value) = probe() {
            return value;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(500));
    }
}

fn wait_mcp(addr: SocketAddr, timeout: Duration) -> McpClient {
    wait_until(&format!("MCP ping on {addr}"), timeout, || {
        let client = McpClient::new(addr, Duration::from_secs(5)).ok()?;
        client.ping().ok().map(|_| client)
    })
}

fn evidence_path() -> PathBuf {
    std::env::var_os("BORU_EVIDENCE")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("boru-peer-acceptance-evidence.json"))
}

fn record(evidence: &mut Value, step: &str, payload: Value) {
    if let Some(arr) = evidence.get_mut("steps").and_then(Value::as_array_mut) {
        arr.push(json!({"step": step, "detail": payload}));
    }
    let _ = std::fs::write(
        evidence_path(),
        serde_json::to_vec_pretty(evidence).unwrap(),
    );
}

fn run_two_peer_acceptance(a_bin: &Path, b_bin: &Path, binaries: Value) {
    let xvfb = Xvfb::start();
    std::env::set_var("DISPLAY", format!(":{}", xvfb.display));
    std::env::remove_var("WAYLAND_DISPLAY");

    let mut evidence = json!({
        "kind": "iced-to-iced independent process acceptance",
        "binaries": binaries,
        "display": format!(":{}", xvfb.display),
        "steps": [],
        "sender_ack": "NOT OBSERVED — direct-topic gossip path emits no AckReceived; see tests/iced_peer_acceptance_gaps.md",
        "unsupported": {
            "tauri_to_tauri": "NOT VERIFIED (no peer DM/file commands; see tests/iced_peer_acceptance_gaps.md)",
            "tauri_to_iced": "NOT VERIFIED (same)",
            "iced_to_tauri": "NOT VERIFIED (same)"
        }
    });

    let a_root = tempfile::Builder::new()
        .prefix("boru-peer-a-")
        .tempdir()
        .expect("peer A temp root");
    let b_root = tempfile::Builder::new()
        .prefix("boru-peer-b-")
        .tempdir()
        .expect("peer B temp root");
    let a_data = a_root.path().join("profile");
    let b_data = b_root.path().join("profile");
    std::fs::create_dir_all(&a_data).unwrap();
    std::fs::create_dir_all(&b_data).unwrap();
    assert_ne!(a_data, b_data, "peers must not share a data root");

    let a_bind = free_udp_port();
    let b_bind = free_udp_port();
    let a_mcp = free_tcp_port();
    let b_mcp = free_tcp_port();

    let mut a = AppProcess::spawn(
        AppKind::Iced,
        a_bin,
        peer_args(&a_data, a_bind, a_mcp, "peer-a"),
    )
    .expect("spawn peer A");
    let mut b = AppProcess::spawn(
        AppKind::Iced,
        b_bin,
        peer_args(&b_data, b_bind, b_mcp, "peer-b"),
    )
    .expect("spawn peer B");
    record(
        &mut evidence,
        "spawn",
        json!({
            "a": {"pid": a.pid(), "data": a_data.display().to_string(), "bind": a_bind, "mcp": a_mcp},
            "b": {"pid": b.pid(), "data": b_data.display().to_string(), "bind": b_bind, "mcp": b_mcp},
        }),
    );

    let a_addr: SocketAddr = format!("127.0.0.1:{a_mcp}").parse().unwrap();
    let b_addr: SocketAddr = format!("127.0.0.1:{b_mcp}").parse().unwrap();
    let ac = wait_mcp(a_addr, Duration::from_secs(180));
    let bc = wait_mcp(b_addr, Duration::from_secs(180));

    let a_node = ac.node_status().unwrap()["node_id"].as_str().unwrap().to_string();
    let b_node = bc.node_status().unwrap()["node_id"].as_str().unwrap().to_string();
    assert_ne!(a_node, b_node);
    record(&mut evidence, "node_ids", json!({"a": a_node, "b": b_node}));

    ac.add_peer_address(&b_node, format!("127.0.0.1:{b_bind}").parse().unwrap())
        .expect("register B address on A");
    bc.add_peer_address(&a_node, format!("127.0.0.1:{a_bind}").parse().unwrap())
        .expect("register A address on B");

    // ── Real signed friend request + receiver-owned pending id ────────────
    let sent = ac
        .send_friend_request(&b_node, "friend-request-a-b")
        .expect("A sends friend request");
    record(&mut evidence, "friend_request_sent", sent);

    let pending = wait_until("receiver pending friend request", Duration::from_secs(180), || {
        let ids = bc.pending_friend_requests().ok()?;
        let ids = ids.get("pending_request_ids")?.as_array()?.clone();
        if ids.is_empty() {
            None
        } else {
            Some(ids)
        }
    });
    record(&mut evidence, "pending_friend_requests", json!(pending));
    let request_id = pending[0].as_str().expect("request id string").to_string();

    let accepted = bc
        .accept_friend_request(&request_id, "friend-accept-b-a")
        .expect("B accepts friend request");
    record(&mut evidence, "friend_accepted", accepted);

    // ── Both peers open the SAME direct topic through normal handlers ─────
    // The action-status store only records the enqueue for these paths, so
    // completion is observed on the resulting application state instead.
    let mut a_state = None;
    let open_deadline = Instant::now() + Duration::from_secs(120);
    while Instant::now() < open_deadline {
        ac.open_conversation(&b_node).ok();
        if let Ok(state) = ac.call("boru_get_iced_state", json!({})) {
            if state.get("active_screen").and_then(Value::as_str) == Some("Chat")
                && state.get("active_room").and_then(Value::as_str).is_some()
            {
                a_state = Some(state);
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(600));
    }
    let a_state = a_state.expect("A opens the direct conversation");

    // B's accepted-friend sidebar row uses the normal `OpenFriendChat`
    // handler; then the ordinary conversation-open action selects it.
    bc.open_friend_chat(&a_node, "open-friend-chat-b-a")
        .expect("B opens the friend chat");
    let mut b_state = None;
    let b_deadline = Instant::now() + Duration::from_secs(120);
    while Instant::now() < b_deadline {
        bc.open_conversation(&a_node).ok();
        if let Ok(state) = bc.call("boru_get_iced_state", json!({})) {
            if state.get("active_screen").and_then(Value::as_str) == Some("Chat")
                && state.get("active_room").and_then(Value::as_str).is_some()
            {
                b_state = Some(state);
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(600));
    }
    let b_state = b_state.expect("B opens the direct conversation");
    let topic = a_state["active_room"].as_str().unwrap().to_string();
    let a_neighbors = a_state["neighbor_count"].as_u64().unwrap_or(0);
    let b_neighbors = b_state["neighbor_count"].as_u64().unwrap_or(0);
    record(
        &mut evidence,
        "conversation_open",
        json!({"a": a_state.clone(), "b": b_state.clone()}),
    );

    assert_eq!(
        b_state["active_room"].as_str(),
        Some(topic.as_str()),
        "both processes must be on the same direct topic"
    );
    assert!(a_neighbors >= 1, "A must have a live gossip neighbor: {a_state}");
    assert!(b_neighbors >= 1, "B must have a live gossip neighbor: {b_state}");
    record(
        &mut evidence,
        "connected_membership",
        json!({
            "topic": topic,
            "a": {"active_room": a_state["active_room"], "neighbor_count": a_neighbors,
                  "conversation_count": a_state["conversation_count"]},
            "b": {"active_room": b_state["active_room"], "neighbor_count": b_neighbors,
                  "conversation_count": b_state["conversation_count"]},
        }),
    );

    // ── A -> B message through the normal composer ────────────────────────
    let marker = format!(
        "peer-msg-{}-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs(),
        std::process::id()
    );
    ac.set_composer(&marker).expect("A sets composer");
    ac.submit_composer("submit-a").expect("A submits composer");

    let row = wait_until("recipient persisted message row", Duration::from_secs(120), || {
        let store = bc.received_messages(&a_node, &topic, 50).ok()?;
        store
            .get("messages")?
            .as_array()?
            .iter()
            .find(|m| {
                m.get("body")
                    .and_then(Value::as_str)
                    .map(|body| body.contains(&marker))
                    .unwrap_or(false)
            })
            .cloned()
    });
    assert_eq!(row["sender"].as_str(), Some(a_node.as_str()));
    assert_eq!(row["topic"].as_str(), Some(topic.as_str()));

    // Record (do not fabricate) sender-side ACK telemetry for this hash.
    let ack = ac
        .delivery_telemetry(&topic, 500)
        .ok()
        .and_then(|t| {
            t.get("entries")?.as_array()?.iter().find_map(|e| {
                let matches_hash = e.get("message_hash").and_then(Value::as_str)
                    == row.get("msg_hash").and_then(Value::as_str);
                (e.get("kind").and_then(Value::as_str) == Some("ack_received") && matches_hash)
                    .then(|| e.clone())
            })
        });
    assert!(
        ack.is_none(),
        "unexpected AckReceived for the direct-topic gossip path: {ack:?}"
    );
    record(
        &mut evidence,
        "message_a_to_b",
        json!({"marker": marker, "topic": topic, "recipient_row": row, "ack_entry": ack}),
    );

    // ── B -> A message through the normal composer (reverse direction) ────
    let marker_rev = format!(
        "peer-rev-{}-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs(),
        std::process::id()
    );
    bc.set_composer(&marker_rev).expect("B sets composer");
    bc.submit_composer("submit-b").expect("B submits composer");
    let row_rev = wait_until("reverse-direction persisted row", Duration::from_secs(120), || {
        let store = ac.received_messages(&b_node, &topic, 50).ok()?;
        store
            .get("messages")?
            .as_array()?
            .iter()
            .find(|m| {
                m.get("body")
                    .and_then(Value::as_str)
                    .map(|body| body.contains(&marker_rev))
                    .unwrap_or(false)
            })
            .cloned()
    });
    assert_eq!(row_rev["sender"].as_str(), Some(b_node.as_str()));
    record(
        &mut evidence,
        "message_b_to_a",
        json!({"marker": marker_rev, "persisted_row": row_rev}),
    );

    // ── Real file share / catalogue / download ────────────────────────────
    let fixture = a_root.path().join(format!("fixture-{}.bin", std::process::id()));
    let payload: Vec<u8> = b"boru-independent-peer-fixture\n".repeat(97);
    std::fs::write(&fixture, &payload).expect("write fixture");
    ac.share_file(&fixture, "share-fixture")
        .expect("A shares the fixture");
    let shared = wait_until("local shared file registration", Duration::from_secs(180), || {
        let files = ac.local_shared_files().ok()?;
        files
            .get("files")?
            .as_array()?
            .iter()
            .find(|f| {
                f.get("display_name").and_then(Value::as_str)
                    == fixture.file_name().and_then(|n| n.to_str())
            })
            .cloned()
    });
    let content_hash = shared["content_hash"].as_str().unwrap().to_string();
    ac.grant_file_access(&content_hash, &b_node)
        .expect("A grants B read access");
    let catalogue = wait_until("peer catalogue with files", Duration::from_secs(180), || {
        let c = bc.browse_catalogue(&a_node).ok()?;
        if c.get("file_count").and_then(Value::as_u64).unwrap_or(0) > 0 {
            Some(c)
        } else {
            None
        }
    });
    assert!(
        catalogue
            .get("files")
            .and_then(Value::as_array)
            .map(|files| files.iter().any(|f| f["content_hash"] == content_hash.as_str()))
            .unwrap_or(false),
        "catalogue must list the shared file: {catalogue}"
    );
    let download = bc
        .download_file(&a_node, &content_hash)
        .expect("B starts the download");
    let download_id = download["download_id"].as_i64().expect("download id");
    let status = wait_until("download terminal state", Duration::from_secs(300), || {
        let status = bc.download_status(download_id).ok()?;
        match status.get("state").and_then(Value::as_str) {
            Some("complete") | Some("failed") => Some(status),
            _ => None,
        }
    });
    assert_eq!(status["state"].as_str(), Some("complete"), "{status}");
    assert_eq!(status["bytes_downloaded"].as_i64(), Some(payload.len() as i64));
    assert_eq!(status["content_hash"].as_str(), Some(content_hash.as_str()));
    record(
        &mut evidence,
        "file_transfer",
        json!({"shared": shared, "download_id": download_id, "status": status,
               "fixture_bytes": payload.len()}),
    );

    // ── Persisted-state reopen on the same receiver data root ─────────────
    let reopen_mcp = free_tcp_port();
    b.reopen(b_bin, peer_args(&b_data, b_bind, reopen_mcp, "peer-b"))
        .expect("relaunch peer B on the same data root");
    let bc2 = wait_mcp(
        format!("127.0.0.1:{reopen_mcp}").parse().unwrap(),
        Duration::from_secs(180),
    );
    let b2_node = bc2.node_status().unwrap()["node_id"].as_str().unwrap().to_string();
    assert_eq!(b2_node, b_node, "reopen must reuse the persisted identity");
    let rows_after = wait_until("message row after reopen", Duration::from_secs(120), || {
        let store = bc2.received_messages(&a_node, &topic, 50).ok()?;
        let found: Vec<Value> = store
            .get("messages")?
            .as_array()?
            .iter()
            .filter(|m| {
                m.get("body")
                    .and_then(Value::as_str)
                    .map(|body| body.contains(&marker))
                    .unwrap_or(false)
            })
            .cloned()
            .collect();
        (!found.is_empty()).then_some(found)
    });
    let status_after = bc2
        .download_status(download_id)
        .expect("download row after reopen");
    assert_eq!(status_after["state"].as_str(), Some("complete"));
    record(
        &mut evidence,
        "reopen",
        json!({
            "kind": "state reopen after process termination (no MCP shutdown control exists)",
            "node_id": b2_node,
            "message_rows": rows_after,
            "download_status": status_after,
        }),
    );

    evidence["result"] = json!("PASS");
    let _ = std::fs::write(
        evidence_path(),
        serde_json::to_vec_pretty(&evidence).unwrap(),
    );

    a.shutdown(Duration::from_secs(5)).ok();
    b.shutdown(Duration::from_secs(5)).ok();
}

#[test]
#[ignore = "launches real GUI peers; requires BORU_BIN and Xvfb"]
fn two_iced_processes_exchange_message_and_file_with_reopen() {
    let bin = required_path("BORU_BIN");
    let hash = binary_sha256(&bin);
    run_two_peer_acceptance(&bin, &bin, json!({
        "mode": "same-version",
        "binary": bin.display().to_string(),
        "sha256": hash,
    }));
}

#[test]
#[ignore = "opt-in old/new executable interoperability; requires both builds and Xvfb"]
fn old_and_new_iced_executables_exchange_message_and_file_with_reopen() {
    let old_bin = required_path("BORU_OLD_BIN");
    let new_bin = required_path("BORU_NEW_BIN");
    let old_revision = required_revision("BORU_OLD_REVISION");
    let new_revision = required_revision("BORU_NEW_REVISION");
    assert_ne!(old_revision, new_revision, "source revisions must differ");
    let old_hash = binary_sha256(&old_bin);
    let new_hash = binary_sha256(&new_bin);
    assert_ne!(old_hash, new_hash, "executable hashes must differ");
    run_two_peer_acceptance(&old_bin, &new_bin, json!({
        "mode": "mixed-version",
        "old": {"path": old_bin.display().to_string(), "revision": old_revision, "sha256": old_hash},
        "new": {"path": new_bin.display().to_string(), "revision": new_revision, "sha256": new_hash},
    }));
}