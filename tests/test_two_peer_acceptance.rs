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
#[path = "support/app_process_two_peer.rs"]
mod app_process_two_peer;
use app_process_two_peer::TwoPeerMcpClientExt;

use app_process::{AppKind, AppProcess, McpClient};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

fn required_path(variable: &str) -> PathBuf {
    let path = std::env::var_os(variable)
        .unwrap_or_else(|| panic!("{variable} must point at a built `boru` executable"));
    let path = PathBuf::from(path);
    assert!(
        path.is_file(),
        "{variable} does not exist: {}",
        path.display()
    );
    path
}

fn binary_sha256(path: &Path) -> String {
    let output = std::process::Command::new("sha256sum")
        .arg(path)
        .output()
        .expect("run sha256sum");
    assert!(
        output.status.success(),
        "sha256sum failed for {}",
        path.display()
    );
    String::from_utf8(output.stdout)
        .expect("sha256sum output is UTF-8")
        .split_whitespace()
        .next()
        .expect("sha256 digest")
        .to_string()
}

fn required_revision(variable: &str) -> String {
    std::env::var(variable).unwrap_or_else(|_| {
        panic!("{variable} must identify the source revision used to build the executable")
    })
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

    let a_node = ac.node_status().unwrap()["node_id"]
        .as_str()
        .unwrap()
        .to_string();
    let b_node = bc.node_status().unwrap()["node_id"]
        .as_str()
        .unwrap()
        .to_string();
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

    let pending = wait_until(
        "receiver pending friend request",
        Duration::from_secs(180),
        || {
            let ids = bc.pending_friend_requests().ok()?;
            let ids = ids.get("pending_request_ids")?.as_array()?.clone();
            if ids.is_empty() {
                None
            } else {
                Some(ids)
            }
        },
    );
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
    assert!(
        a_neighbors >= 1,
        "A must have a live gossip neighbor: {a_state}"
    );
    assert!(
        b_neighbors >= 1,
        "B must have a live gossip neighbor: {b_state}"
    );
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

    let row = wait_until(
        "recipient persisted message row",
        Duration::from_secs(120),
        || {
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
        },
    );
    assert_eq!(row["sender"].as_str(), Some(a_node.as_str()));
    assert_eq!(row["topic"].as_str(), Some(topic.as_str()));

    // Record (do not fabricate) sender-side ACK telemetry for this hash.
    let ack = ac.delivery_telemetry(&topic, 500).ok().and_then(|t| {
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
    let row_rev = wait_until(
        "reverse-direction persisted row",
        Duration::from_secs(120),
        || {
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
        },
    );
    assert_eq!(row_rev["sender"].as_str(), Some(b_node.as_str()));
    record(
        &mut evidence,
        "message_b_to_a",
        json!({"marker": marker_rev, "persisted_row": row_rev}),
    );

    // ── Real file share / catalogue / download ────────────────────────────
    let fixture = a_root
        .path()
        .join(format!("fixture-{}.bin", std::process::id()));
    let payload: Vec<u8> = b"boru-independent-peer-fixture\n".repeat(97);
    std::fs::write(&fixture, &payload).expect("write fixture");
    ac.share_file(&fixture, "share-fixture")
        .expect("A shares the fixture");
    let shared = wait_until(
        "local shared file registration",
        Duration::from_secs(180),
        || {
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
        },
    );
    let content_hash = shared["content_hash"].as_str().unwrap().to_string();
    ac.grant_file_access(&content_hash, &b_node)
        .expect("A grants B read access");
    let catalogue = wait_until(
        "peer catalogue with files",
        Duration::from_secs(180),
        || {
            let c = bc.browse_catalogue(&a_node).ok()?;
            if c.get("file_count").and_then(Value::as_u64).unwrap_or(0) > 0 {
                Some(c)
            } else {
                None
            }
        },
    );
    assert!(
        catalogue
            .get("files")
            .and_then(Value::as_array)
            .map(|files| files
                .iter()
                .any(|f| f["content_hash"] == content_hash.as_str()))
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
    assert_eq!(
        status["bytes_downloaded"].as_i64(),
        Some(payload.len() as i64)
    );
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
    let b2_node = bc2.node_status().unwrap()["node_id"]
        .as_str()
        .unwrap()
        .to_string();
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

/// Shared setup for the mixed-workflow acceptance tests: two isolated real
/// `boru` GUI processes become friends and open the same direct topic with a
/// live gossip neighbor on both sides.
struct PeerPair {
    _xvfb: Xvfb,
    _a_root: tempfile::TempDir,
    _b_root: tempfile::TempDir,
    a: AppProcess,
    b: AppProcess,
    a_data: PathBuf,
    b_data: PathBuf,
    a_bind: u16,
    b_bind: u16,
    ac: McpClient,
    bc: McpClient,
    a_node: String,
    b_node: String,
}

fn setup_connected_friends(a_bin: &Path, b_bin: &Path, evidence: &mut Value) -> PeerPair {
    if let Ok(filter) = std::env::var("BORU_TEST_RUST_LOG") {
        std::env::set_var("RUST_LOG", filter);
    }
    let xvfb = Xvfb::start();
    std::env::set_var("DISPLAY", format!(":{}", xvfb.display));
    std::env::remove_var("WAYLAND_DISPLAY");
    evidence["display"] = json!(format!(":{}", xvfb.display));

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

    let a = AppProcess::spawn(
        AppKind::Iced,
        a_bin,
        peer_args(&a_data, a_bind, a_mcp, "peer-a"),
    )
    .expect("spawn peer A");
    let b = AppProcess::spawn(
        AppKind::Iced,
        b_bin,
        peer_args(&b_data, b_bind, b_mcp, "peer-b"),
    )
    .expect("spawn peer B");
    record(
        evidence,
        "spawn",
        json!({
            "a": {"pid": a.pid(), "data": a_data.display().to_string(), "bind": a_bind, "mcp": a_mcp},
            "b": {"pid": b.pid(), "data": b_data.display().to_string(), "bind": b_bind, "mcp": b_mcp},
        }),
    );

    let ac = wait_mcp(
        format!("127.0.0.1:{a_mcp}").parse().unwrap(),
        Duration::from_secs(180),
    );
    let bc = wait_mcp(
        format!("127.0.0.1:{b_mcp}").parse().unwrap(),
        Duration::from_secs(180),
    );
    let a_node = ac.node_status().unwrap()["node_id"]
        .as_str()
        .unwrap()
        .to_string();
    let b_node = bc.node_status().unwrap()["node_id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_ne!(a_node, b_node);
    record(evidence, "node_ids", json!({"a": a_node, "b": b_node}));

    ac.add_peer_address(&b_node, format!("127.0.0.1:{b_bind}").parse().unwrap())
        .expect("register B address on A");
    bc.add_peer_address(&a_node, format!("127.0.0.1:{a_bind}").parse().unwrap())
        .expect("register A address on B");

    let sent = ac
        .send_friend_request(&b_node, "friend-request-a-b")
        .expect("A sends friend request");
    record(evidence, "friend_request_sent", sent);
    let pending = wait_until(
        "receiver pending friend request",
        Duration::from_secs(180),
        || {
            let ids = bc.pending_friend_requests().ok()?;
            let ids = ids.get("pending_request_ids")?.as_array()?.clone();
            if ids.is_empty() {
                None
            } else {
                Some(ids)
            }
        },
    );
    record(evidence, "pending_friend_requests", json!(pending));
    let request_id = pending[0].as_str().expect("request id string").to_string();
    let accepted = bc
        .accept_friend_request(&request_id, "friend-accept-b-a")
        .expect("B accepts friend request");
    record(evidence, "friend_accepted", accepted);

    // Both sides run the friends-sidebar OpenFriendChat handler (which also
    // advertises each peer's mailbox key) and then open the conversation.
    ac.open_friend_chat(&b_node, "open-friend-chat-a-b").ok();
    bc.open_friend_chat(&a_node, "open-friend-chat-b-a")
        .expect("B opens the friend chat");

    let mut a_state = None;
    let open_deadline = Instant::now() + Duration::from_secs(120);
    while Instant::now() < open_deadline {
        ac.open_conversation(&b_node).ok();
        if let Ok(state) = ac.iced_state() {
            if state.get("active_screen").and_then(Value::as_str) == Some("Chat")
                && state.get("active_room").and_then(Value::as_str).is_some()
                && state
                    .get("neighbor_count")
                    .and_then(Value::as_u64)
                    .unwrap_or(0)
                    >= 1
            {
                a_state = Some(state);
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(600));
    }
    let a_state = a_state.expect("A opens the direct conversation with a live neighbor");
    let mut b_state = None;
    let b_deadline = Instant::now() + Duration::from_secs(120);
    while Instant::now() < b_deadline {
        bc.open_conversation(&a_node).ok();
        if let Ok(state) = bc.iced_state() {
            if state.get("active_screen").and_then(Value::as_str) == Some("Chat")
                && state.get("active_room").and_then(Value::as_str).is_some()
                && state
                    .get("neighbor_count")
                    .and_then(Value::as_u64)
                    .unwrap_or(0)
                    >= 1
            {
                b_state = Some(state);
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(600));
    }
    let b_state = b_state.expect("B opens the direct conversation with a live neighbor");
    let topic = a_state["active_room"].as_str().unwrap().to_string();
    assert_eq!(
        b_state["active_room"].as_str(),
        Some(topic.as_str()),
        "both processes must be on the same direct topic"
    );
    record(
        evidence,
        "conversation_open",
        json!({"a": a_state, "b": b_state, "topic": topic}),
    );

    PeerPair {
        _xvfb: xvfb,
        _a_root: a_root,
        _b_root: b_root,
        a,
        b,
        a_data,
        b_data,
        a_bind,
        b_bind,
        ac,
        bc,
        a_node,
        b_node,
    }
}

fn spawn_echo_server() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind echo server");
    let port = listener.local_addr().expect("echo local addr").port();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            std::thread::spawn(move || {
                let mut stream = stream;
                let mut buf = [0u8; 1024];
                loop {
                    match stream.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            if stream.write_all(&buf[..n]).is_err() {
                                break;
                            }
                        }
                    }
                }
            });
        }
    });
    port
}

/// Offline relay/mailbox acceptance across two real Iced processes.
///
/// Known production flakiness (observed 2 pass / 3 fail on DEBSRV): the inbox
/// sender (`src/inbox.rs::send_deliver` / `send_ack`) drops its QUIC connection
/// immediately after writing, while the recipient's `InboxProtocol::accept`
/// runs the `authorization_fn` SQLite friend lookup before `accept_bi`, so the
/// close can arrive before the payload is read and the envelope or ACK is
/// lost. The outbox retries until a delivery and acknowledgement both win the
/// race, so this test doubles as a reproducer; do not treat a pass as proof
/// the production race is fixed.
fn run_offline_relay_acceptance(a_bin: &Path, b_bin: &Path) {
    let mut evidence = json!({
        "kind": "iced offline relay/mailbox acceptance",
        "steps": [],
        "durable_state": {
            "sender": "SQLite dm_messages row + acknowledged_at_ms (dm_acknowledgements row)",
            "recipient": "durable MailboxStore entry on disk"
        }
    });
    let mut pair = setup_connected_friends(a_bin, b_bin, &mut evidence);

    // Both sides must have authenticated the other's mailbox key: the sender
    // encrypts to the recipient's key, and the recipient's inbox authorization
    // requires the sender's key.
    let a_friend = wait_until(
        "A authenticated B mailbox key",
        Duration::from_secs(120),
        || {
            let status = pair.ac.friend_status().ok()?;
            let record = status
                .get("friends")?
                .as_array()?
                .iter()
                .find(|f| f["friend_id"].as_str() == Some(pair.b_node.as_str()))?
                .clone();
            (record["mailbox_key_present"].as_bool() == Some(true)
                && record["relationship"].as_str() == Some("friends"))
            .then_some(record)
        },
    );
    let b_friend = wait_until(
        "B authenticated A mailbox key",
        Duration::from_secs(120),
        || {
            let status = pair.bc.friend_status().ok()?;
            let record = status
                .get("friends")?
                .as_array()?
                .iter()
                .find(|f| f["friend_id"].as_str() == Some(pair.a_node.as_str()))?
                .clone();
            (record["mailbox_key_present"].as_bool() == Some(true)
                && record["relationship"].as_str() == Some("friends"))
            .then_some(record)
        },
    );
    record(
        &mut evidence,
        "mailbox_keys_authenticated",
        json!({"a_friend": a_friend, "b_friend": b_friend}),
    );

    // Stop the recipient process; its data root is retained for the reopen.
    let _ = pair.b.shutdown(Duration::from_secs(5));
    record(
        &mut evidence,
        "recipient_stopped",
        json!({"b_data_root": pair.b_data.display().to_string()}),
    );

    // Queue several durable offline DMs while the recipient is stopped. Each
    // queued row is an independent envelope delivered through the production
    // outbox worker and re-acknowledged by the recipient on every duplicate
    // delivery. Multiple rows widen the window in which a recipient
    // acknowledgement reaches the sender despite the known connection-close
    // race in `boru_core::inbox::send_deliver` / `send_ack` (see
    // tests/iced_peer_acceptance_gaps.md). No production networking behavior
    // is changed here and no state is seeded.
    const OFFLINE_MESSAGE_COUNT: usize = 3;
    let mut queued: Vec<(String, Value)> = Vec::new();
    for index in 0..OFFLINE_MESSAGE_COUNT {
        let marker = format!(
            "offline-marker-{}-{}-{index}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs(),
            std::process::id()
        );

        // Drive the normal composer `/whisper` path. While the dead whisper
        // connection is still cached, send_dm may report success without a
        // durable row; retry until the app takes the durable offline path.
        let mut queued_row = None;
        let queue_deadline = Instant::now() + Duration::from_secs(180);
        let mut attempt = 0;
        while Instant::now() < queue_deadline {
            pair.ac
                .set_composer(&format!("/whisper {} {marker}", pair.b_node))
                .expect("A sets whisper composer");
            pair.ac
                .submit_composer(&format!("submit-whisper-{index}-{attempt}"))
                .expect("A submits whisper");
            let poll_until = Instant::now() + Duration::from_secs(8);
            while Instant::now() < poll_until {
                if let Ok(status) = pair.ac.dm_status(&pair.b_node, 50) {
                    if let Some(row) =
                        status
                            .get("messages")
                            .and_then(Value::as_array)
                            .and_then(|rows| {
                                rows.iter()
                                    .find(|m| {
                                        m["plaintext"]
                                            .as_str()
                                            .map(|p| p.contains(&marker))
                                            .unwrap_or(false)
                                            && m["acknowledged"].as_bool() == Some(false)
                                    })
                                    .cloned()
                            })
                    {
                        queued_row = Some((row, attempt + 1));
                        break;
                    }
                }
                std::thread::sleep(Duration::from_millis(500));
            }
            if queued_row.is_some() {
                break;
            }
            attempt += 1;
        }
        let (row, attempts) = queued_row
            .unwrap_or_else(|| panic!("durable queued offline DM row for {marker} on sender"));
        queued.push((marker.clone(), row.clone()));
        record(
            &mut evidence,
            "queued_offline_dm",
            json!({"marker": marker, "attempts": attempts, "dm_row": row}),
        );
    }

    // Restart the recipient on the same isolated profile and bind port.
    let reopen_mcp = free_tcp_port();
    pair.b
        .reopen(
            b_bin,
            peer_args(&pair.b_data, pair.b_bind, reopen_mcp, "peer-b"),
        )
        .expect("relaunch peer B on the same data root");
    let bc2 = wait_mcp(
        format!("127.0.0.1:{reopen_mcp}").parse().unwrap(),
        Duration::from_secs(180),
    );
    let b2_node = bc2.node_status().unwrap()["node_id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        b2_node, pair.b_node,
        "reopen must reuse the persisted identity"
    );

    let mut samples: Vec<Value> = Vec::new();
    let mut delivered: Option<(String, Value, Value, Value)> = None;
    let delivery_wait_s = std::env::var("BORU_OFFLINE_WAIT_SECS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(420);
    let delivery_deadline = Instant::now() + Duration::from_secs(delivery_wait_s);
    while Instant::now() < delivery_deadline {
        let mailbox = bc2.mailbox_status().ok();
        let dm = pair.ac.dm_status(&pair.b_node, 50).ok();
        if let (Some(entries), Some(rows)) = (
            mailbox
                .as_ref()
                .and_then(|m| m.get("entries"))
                .and_then(Value::as_array),
            dm.as_ref()
                .and_then(|d| d.get("messages"))
                .and_then(Value::as_array),
        ) {
            for (marker, queued_row) in &queued {
                let envelope_id = queued_row["pending_envelope_id"]
                    .as_str()
                    .unwrap_or_default();
                let entry = entries
                    .iter()
                    .find(|e| e["message_id"].as_str() == Some(envelope_id));
                let row = rows
                    .iter()
                    .find(|m| m["message_id"].as_str() == queued_row["message_id"].as_str());
                if let (Some(entry), Some(row)) = (entry, row) {
                    if row["acknowledged"].as_bool() == Some(true) {
                        delivered = Some((
                            marker.clone(),
                            queued_row.clone(),
                            entry.clone(),
                            row.clone(),
                        ));
                        break;
                    }
                }
            }
        }
        if delivered.is_some() {
            break;
        }
        if samples.len() < 40 {
            let telemetry = pair
                .ac
                .delivery_telemetry("", 50)
                .ok()
                .and_then(|t| t.get("entries").cloned());
            samples.push(json!({
                "elapsed_s": samples.len(),
                "mailbox": mailbox,
                "dm": dm,
                "telemetry": telemetry,
                "b_node_status": bc2.node_status().ok(),
            }));
        }
        std::thread::sleep(Duration::from_secs(8));
    }
    if delivered.is_none() {
        let a_out = pair.a.output(Duration::ZERO);
        let b_out = pair.b.output(Duration::ZERO);
        let tail_file = |path: std::path::PathBuf| -> Vec<String> {
            std::fs::read_to_string(path)
                .map(|text| text.lines().rev().take(60).map(str::to_string).collect())
                .unwrap_or_default()
        };
        if let Ok(dir) = std::env::var("BORU_LOG_COPY_DIR") {
            let _ = std::fs::copy(
                pair.a_data.join("logs").join("boru.log"),
                std::path::Path::new(&dir).join("brt063-offline-a.log"),
            );
            let _ = std::fs::copy(
                pair.b_data.join("logs").join("boru.log"),
                std::path::Path::new(&dir).join("brt063-offline-b.log"),
            );
            for (src, name) in [
                (&pair.a_data, "brt063-offline-a-data"),
                (&pair.b_data, "brt063-offline-b-data"),
            ] {
                let dest = std::path::Path::new(&dir).join(name);
                let _ = std::fs::remove_dir_all(&dest);
                let _ = std::process::Command::new("cp")
                    .arg("-r")
                    .arg(src)
                    .arg(&dest)
                    .status();
            }
        }
        record(
            &mut evidence,
            "delivery_timeout_diagnostics",
            json!({
                "samples": samples,
                "a_output_tail": a_out.iter().rev().take(40).cloned().collect::<Vec<_>>(),
                "b_output_tail": b_out.iter().rev().take(40).cloned().collect::<Vec<_>>(),
                "a_log_tail": tail_file(pair.a_data.join("logs").join("boru.log")),
                "b_log_tail": tail_file(pair.b_data.join("logs").join("boru.log")),
            }),
        );
    }
    let (marker, queued_row, mailbox_entry, acked_row) =
        delivered.expect("recipient durable inbox acceptance and sender acknowledgement");
    let envelope_id = queued_row["pending_envelope_id"]
        .as_str()
        .expect("pending envelope id")
        .to_string();
    assert_eq!(mailbox_entry["from"].as_str(), Some(pair.a_node.as_str()));
    assert_eq!(
        mailbox_entry["recipient"].as_str(),
        Some(pair.b_node.as_str())
    );
    record(
        &mut evidence,
        "offline_delivery_acknowledged",
        json!({
            "marker": marker,
            "queued_message_count": queued.len(),
            "mailbox_entry": mailbox_entry,
            "sender_dm_row": acked_row
        }),
    );

    // Restart the recipient again and verify the accepted envelope survives.
    let reopen2_mcp = free_tcp_port();
    pair.b
        .reopen(
            b_bin,
            peer_args(&pair.b_data, pair.b_bind, reopen2_mcp, "peer-b"),
        )
        .expect("relaunch peer B for durable inbox readback");
    let bc3 = wait_mcp(
        format!("127.0.0.1:{reopen2_mcp}").parse().unwrap(),
        Duration::from_secs(180),
    );
    let mailbox_after = wait_until(
        "durable inbox after restart",
        Duration::from_secs(120),
        || {
            let mailbox = bc3.mailbox_status().ok()?;
            let entry = mailbox
                .get("entries")?
                .as_array()?
                .iter()
                .find(|e| e["message_id"].as_str() == Some(envelope_id.as_str()))?
                .clone();
            Some(entry)
        },
    );
    record(
        &mut evidence,
        "recipient_durable_inbox_after_restart",
        json!({"mailbox_entry": mailbox_after}),
    );

    // Restart the sender and verify the durable acknowledgement row survives.
    let a_reopen_mcp = free_tcp_port();
    pair.a
        .reopen(
            a_bin,
            peer_args(&pair.a_data, pair.a_bind, a_reopen_mcp, "peer-a"),
        )
        .expect("relaunch peer A on the same data root");
    let ac2 = wait_mcp(
        format!("127.0.0.1:{a_reopen_mcp}").parse().unwrap(),
        Duration::from_secs(180),
    );
    let a2_node = ac2.node_status().unwrap()["node_id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        a2_node, pair.a_node,
        "sender reopen must reuse persisted identity"
    );
    let dm_after = wait_until(
        "sender durable ack row after restart",
        Duration::from_secs(120),
        || {
            let status = ac2.dm_status(&pair.b_node, 50).ok()?;
            let row = status
                .get("messages")?
                .as_array()?
                .iter()
                .find(|m| m["message_id"].as_str() == queued_row["message_id"].as_str())?
                .clone();
            (row["acknowledged"].as_bool() == Some(true)).then_some(row)
        },
    );
    record(
        &mut evidence,
        "sender_durable_ack_after_restart",
        json!({"dm_row": dm_after}),
    );

    evidence["result"] = json!("PASS");
    let _ = std::fs::write(
        evidence_path(),
        serde_json::to_vec_pretty(&evidence).unwrap(),
    );

    let _ = ac2;
    pair.a.shutdown(Duration::from_secs(5)).ok();
    let _ = pair.b.shutdown(Duration::from_secs(5));
}

fn run_secure_tunnel_acceptance(a_bin: &Path, b_bin: &Path) {
    let mut evidence = json!({
        "kind": "iced secure tunnel acceptance",
        "steps": [],
        "restart_durability": "NOT VERIFIED — Iced tunnel definitions and received offers are in-memory only; no persisted recipient tunnel state API exists"
    });
    let pair = setup_connected_friends(a_bin, b_bin, &mut evidence);
    let echo_port = spawn_echo_server();
    record(
        &mut evidence,
        "echo_target",
        json!({"port": echo_port, "service_name": "test-echo"}),
    );

    // Retry the normal share flow until the capability gate has observed the
    // peer's advertised TUNNELS capability and a tunnel is registered.
    let mut shared_entry = None;
    let share_deadline = Instant::now() + Duration::from_secs(180);
    let mut attempt = 0;
    while Instant::now() < share_deadline {
        let _ = pair.ac.share_tunnel(
            &pair.b_node,
            echo_port,
            "test-echo",
            true,
            &format!("share-tunnel-{attempt}"),
        );
        for _ in 0..10 {
            std::thread::sleep(Duration::from_millis(500));
            if let Ok(state) = pair.ac.iced_state() {
                if let Some(entry) = state
                    .get("shared_tunnels")
                    .and_then(Value::as_array)
                    .and_then(|tunnels| {
                        tunnels
                            .iter()
                            .find(|t| t["allowed_peer"].as_str() == Some(pair.b_node.as_str()))
                            .cloned()
                    })
                {
                    shared_entry = Some((entry, state));
                    break;
                }
            }
        }
        if shared_entry.is_some() {
            break;
        }
        attempt += 1;
    }
    let (shared_entry, a_state) = shared_entry.expect("A registers the shared tunnel");
    let tunnel_id = shared_entry["tunnel_id"]
        .as_str()
        .expect("tunnel id")
        .to_string();
    assert_eq!(
        shared_entry["target"].as_str(),
        Some(format!("127.0.0.1:{echo_port}").as_str())
    );
    record(
        &mut evidence,
        "tunnel_shared",
        json!({"attempts": attempt + 1, "shared_entry": shared_entry, "a_state": a_state}),
    );

    let b_offer = wait_until(
        "B receives the tunnel offer",
        Duration::from_secs(120),
        || {
            let state = pair.bc.iced_state().ok()?;
            state
                .get("received_tunnels")?
                .as_array()?
                .iter()
                .find(|t| t["tunnel_id"].as_str() == Some(tunnel_id.as_str()))
                .cloned()
        },
    );
    assert_eq!(b_offer["service_name"].as_str(), Some("test-echo"));
    assert_eq!(b_offer["is_http"].as_bool(), Some(true));
    assert_eq!(b_offer["sharer"].as_str(), Some(pair.a_node.as_str()));
    record(
        &mut evidence,
        "tunnel_offer_received",
        json!({"offer": b_offer}),
    );

    pair.bc
        .accept_tunnel_request(&tunnel_id, "accept-tunnel")
        .expect("B accepts the tunnel request");
    let b_connected = wait_until(
        "B binds the receiver loopback listener",
        Duration::from_secs(120),
        || {
            let state = pair.bc.iced_state().ok()?;
            let entry = state
                .get("received_tunnels")?
                .as_array()?
                .iter()
                .find(|t| t["tunnel_id"].as_str() == Some(tunnel_id.as_str()))?
                .clone();
            (entry["connected"].as_bool() == Some(true)).then_some(entry)
        },
    );
    let local_addr = b_connected["local_addr"]
        .as_str()
        .expect("receiver local listener address")
        .to_string();
    let addr: SocketAddr = local_addr.parse().expect("parse receiver local addr");
    record(
        &mut evidence,
        "tunnel_listener_connected",
        json!({"b_state": b_connected, "local_addr": local_addr}),
    );

    // Push real bytes through the tunnel: test client -> B loopback listener ->
    // tunnel -> A TunnelService -> A's local echo target -> back.
    let marker = format!(
        "tunnel-echo-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
    );
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(10))
        .expect("connect to receiver loopback listener");
    stream
        .set_read_timeout(Some(Duration::from_secs(30)))
        .expect("set tunnel read timeout");
    stream
        .write_all(marker.as_bytes())
        .expect("write tunnel marker");
    stream.flush().ok();
    let mut buf = vec![0u8; marker.len()];
    let mut read = 0usize;
    while read < buf.len() {
        match stream.read(&mut buf[read..]) {
            Ok(0) => break,
            Ok(n) => read += n,
            Err(err) => panic!("tunnel read failed after {read} bytes: {err}"),
        }
    }
    assert_eq!(
        &buf[..read],
        marker.as_bytes(),
        "tunnel must echo the exact marker bytes"
    );
    let a_during = wait_until(
        "A observes an active tunnel connection",
        Duration::from_secs(30),
        || {
            let state = pair.ac.iced_state().ok()?;
            let entry = state
                .get("shared_tunnels")?
                .as_array()?
                .iter()
                .find(|t| t["tunnel_id"].as_str() == Some(tunnel_id.as_str()))?
                .clone();
            (entry["active_connections"].as_u64().unwrap_or(0) >= 1).then_some((entry, state))
        },
    );
    drop(stream);
    record(
        &mut evidence,
        "tunnel_bytes_round_trip",
        json!({
            "marker": marker,
            "echoed_bytes": read,
            "a_state_during_connection": a_during.1,
            "a_shared_entry": a_during.0
        }),
    );

    // Cleanup controls: revoke/terminate on the owner and disconnect on the
    // receiver.
    pair.ac
        .stop_sharing_tunnel(&tunnel_id, "stop-sharing")
        .expect("A stops sharing the tunnel");
    pair.bc
        .disconnect_received_tunnel(&tunnel_id, "disconnect-received")
        .expect("B disconnects the received tunnel");
    let cleanup = wait_until("tunnel cleanup", Duration::from_secs(60), || {
        let a = pair.ac.iced_state().ok()?;
        let b = pair.bc.iced_state().ok()?;
        let a_gone = !a
            .get("shared_tunnels")?
            .as_array()?
            .iter()
            .any(|t| t["tunnel_id"].as_str() == Some(tunnel_id.as_str()));
        let b_disconnected = b
            .get("received_tunnels")?
            .as_array()?
            .iter()
            .find(|t| t["tunnel_id"].as_str() == Some(tunnel_id.as_str()))
            .map(|t| t["connected"].as_bool() == Some(false))
            .unwrap_or(true);
        (a_gone && b_disconnected).then(|| json!({"a_state": a, "b_state": b}))
    });
    record(&mut evidence, "cleanup", cleanup);

    // Restart readback: record honestly that tunnel state is in-memory only.
    let reopen_mcp = free_tcp_port();
    let mut b = pair.b;
    b.reopen(
        b_bin,
        peer_args(&pair.b_data, pair.b_bind, reopen_mcp, "peer-b"),
    )
    .expect("relaunch peer B for restart readback");
    let bc2 = wait_mcp(
        format!("127.0.0.1:{reopen_mcp}").parse().unwrap(),
        Duration::from_secs(180),
    );
    let after_restart = bc2.iced_state().expect("B state after restart");
    record(
        &mut evidence,
        "restart_readback",
        json!({
            "received_tunnels": after_restart.get("received_tunnels"),
            "shared_tunnels": after_restart.get("shared_tunnels"),
            "note": "Iced tunnel state is in-memory only; no persisted recipient tunnel state exists"
        }),
    );

    evidence["result"] =
        json!("PASS (live process bytes + state readback; restart durability NOT VERIFIED)");
    let _ = std::fs::write(
        evidence_path(),
        serde_json::to_vec_pretty(&evidence).unwrap(),
    );

    let _ = bc2;
    let _ = b.shutdown(Duration::from_secs(5));
    let mut a = pair.a;
    let _ = a.shutdown(Duration::from_secs(5));
}

#[test]
#[ignore = "launches real GUI peers; requires BORU_BIN and Xvfb"]
fn two_iced_processes_exchange_message_and_file_with_reopen() {
    let bin = required_path("BORU_BIN");
    let hash = binary_sha256(&bin);
    run_two_peer_acceptance(
        &bin,
        &bin,
        json!({
            "mode": "same-version",
            "binary": bin.display().to_string(),
            "sha256": hash,
        }),
    );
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
    run_two_peer_acceptance(
        &old_bin,
        &new_bin,
        json!({
            "mode": "mixed-version",
            "old": {"path": old_bin.display().to_string(), "revision": old_revision, "sha256": old_hash},
            "new": {"path": new_bin.display().to_string(), "revision": new_revision, "sha256": new_hash},
        }),
    );
}
#[test]
#[ignore = "launches real GUI peers; requires BORU_BIN and Xvfb"]
fn two_iced_processes_offline_relay_mailbox_ack_with_reopen() {
    let bin = required_path("BORU_BIN");
    run_offline_relay_acceptance(&bin, &bin);
}

#[test]
#[ignore = "launches real GUI peers; requires BORU_BIN and Xvfb"]
fn two_iced_processes_secure_tunnel_bytes_and_state() {
    let bin = required_path("BORU_BIN");
    run_secure_tunnel_acceptance(&bin, &bin);
}
