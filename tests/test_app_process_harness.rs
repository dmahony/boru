#[path = "support/app_process.rs"]
mod app_process;

use app_process::{AppKind, AppProcess};
use std::time::Duration;

#[test]
fn friend_controls_route_typed_actions_to_loopback_gui_endpoint() {
    use app_process::McpClient;
    use serde_json::{json, Value};
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        thread,
    };

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        for expected in [
            json!({"command":"test_send_friend_request","peer_id":"peer-123"}),
            json!({"command":"test_accept_friend_request","request_id":"request-456"}),
            json!({"command":"test_open_friend_chat","peer_id":"peer-789"}),
        ] {
            let (mut stream, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(stream.try_clone().unwrap())
                .read_line(&mut line)
                .unwrap();
            let request: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(request["method"], "boru_send_gui_action");
            assert_eq!(request["params"]["command"], expected);
            writeln!(
                stream,
                "{}",
                json!({"jsonrpc":"2.0","id":request["id"],"result":{"queued":true}})
            )
            .unwrap();
        }
    });
    let client = McpClient::new(address, Duration::from_secs(2)).unwrap();
    assert_eq!(
        client
            .send_friend_request("peer-123", "friend-request")
            .unwrap()["queued"],
        true
    );
    assert_eq!(
        client
            .accept_friend_request("request-456", "friend-accept")
            .unwrap()["queued"],
        true
    );
    assert_eq!(
        client
            .open_friend_chat("peer-789", "friend-open-chat")
            .unwrap()["queued"],
        true
    );
    server.join().unwrap();
}

#[test]
fn pending_friend_requests_observer_is_read_only_loopback() {
    use app_process::McpClient;
    use serde_json::{json, Value};
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        thread,
    };

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut line = String::new();
        BufReader::new(stream.try_clone().unwrap())
            .read_line(&mut line)
            .unwrap();
        let request: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(request["method"], "boru_get_pending_friend_requests");
        assert_eq!(request["params"], json!({}));
        writeln!(
            stream,
            "{}",
            json!({
                "jsonrpc": "2.0",
                "id": request["id"],
                "result": {"pending_request_ids": ["897a35db:28dede07:1a274203f7c"]}
            })
        )
        .unwrap();
    });
    let client = McpClient::new(address, Duration::from_secs(2)).unwrap();
    let observed = client.pending_friend_requests().unwrap();
    assert_eq!(
        observed["pending_request_ids"],
        json!(["897a35db:28dede07:1a274203f7c"])
    );
    server.join().unwrap();
}

#[test]
fn process_harness_isolates_profiles_and_observes_lifecycle() {
    let script = "printf 'PROFILE=%s\\nXDG_CONFIG=%s\\nXDG_DATA=%s\\nXDG_CACHE=%s\\nXDG_RUNTIME=%s\\nREADY\\n' \"$BORU_DATA_DIR\" \"$XDG_CONFIG_HOME\" \"$XDG_DATA_HOME\" \"$XDG_CACHE_HOME\" \"$XDG_RUNTIME_DIR\"; sleep 30";
    let mut tauri = AppProcess::spawn(AppKind::Tauri, "sh", ["-c", script]).unwrap();
    let mut iced = AppProcess::spawn(AppKind::Iced, "sh", ["-c", script]).unwrap();
    assert_ne!(tauri.data_dir(), iced.data_dir());
    tauri.wait_ready("READY", Duration::from_secs(3)).unwrap();
    iced.wait_ready("READY", Duration::from_secs(3)).unwrap();
    let tauri_lines = tauri.output(Duration::ZERO);
    let iced_lines = iced.output(Duration::ZERO);
    for (lines, root) in [
        (&tauri_lines, tauri.data_dir()),
        (&iced_lines, iced.data_dir()),
    ] {
        let root = root.display().to_string();
        for (name, suffix) in [
            ("PROFILE", ""),
            ("XDG_CONFIG", "/xdg-config"),
            ("XDG_DATA", "/xdg-data"),
            ("XDG_CACHE", "/xdg-cache"),
            ("XDG_RUNTIME", "/xdg-runtime"),
        ] {
            assert!(
                lines
                    .iter()
                    .any(|line| line.contains(&format!("{name}={root}{suffix}"))),
                "missing isolated {name} under {root}: {lines:?}"
            );
        }
    }
    for (a, b) in [(&tauri_lines, &iced_lines)] {
        for name in [
            "PROFILE",
            "XDG_CONFIG",
            "XDG_DATA",
            "XDG_CACHE",
            "XDG_RUNTIME",
        ] {
            let value_a = a
                .iter()
                .find(|line| line.contains(&format!("{name}=")))
                .unwrap();
            let value_b = b
                .iter()
                .find(|line| line.contains(&format!("{name}=")))
                .unwrap();
            assert_ne!(value_a, value_b, "peers must not share {name}");
        }
    }
    assert!(tauri.shutdown(Duration::from_secs(1)).is_ok());
    assert!(iced.shutdown(Duration::from_secs(1)).is_ok());
}
