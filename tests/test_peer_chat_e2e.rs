//! Process-isolated signed gossip and SQLite persistence acceptance test.
use std::{
    io::{BufRead, BufReader, BufWriter, Read, Write},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{mpsc, Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use boru_core::{
    api::{Event as GossipEvent, GossipTopic},
    chat_core::{message_hash, Message, SignedMessage},
    net::{Gossip, GOSSIP_ALPN},
    proto::TopicId,
    store::MessageStore,
};
use iroh::{
    address_lookup::memory::MemoryLookup, endpoint::presets, protocol::Router, Endpoint, RelayMap,
    RelayMode, SecretKey,
};
use n0_future::StreamExt;
use tempfile::TempDir;
use tokio::time::timeout;

const PREFIX: &str = "BORU_E2E";
const JOIN_TIMEOUT: Duration = Duration::from_secs(25);
const MESSAGE_TIMEOUT: Duration = Duration::from_secs(20);
const CHILD_EXIT_TIMEOUT: Duration = Duration::from_secs(15);

fn emit(line: &str) {
    println!("{PREFIX}:{line}");
    std::io::stdout()
        .flush()
        .expect("flush child protocol line");
}

fn read_parent_line() -> String {
    let mut line = String::new();
    std::io::stdin()
        .lock()
        .read_line(&mut line)
        .expect("read parent command");
    assert!(!line.is_empty(), "parent closed child stdin unexpectedly");
    line.trim_end().to_owned()
}

async fn next_signed_message(topic: &mut GossipTopic) -> Vec<u8> {
    timeout(MESSAGE_TIMEOUT, async {
        loop {
            match topic.next().await {
                Some(Ok(GossipEvent::Received(message))) => return message.content,
                Some(Ok(_)) => continue,
                Some(Err(error)) => panic!("gossip receive failed: {error}"),
                None => panic!("gossip stream ended before expected message"),
            }
        }
    })
    .await
    .expect("timed out waiting for signed gossip message")
    .to_vec()
}

fn persist_received(
    store: &MessageStore,
    payload: &[u8],
    topic: &TopicId,
    local: &iroh::PublicKey,
    kind: &str,
    body: &str,
) -> ([u8; 32], bool) {
    let (sender, _message, sent_at) = SignedMessage::verify_and_decode(payload)
        .expect("received envelope signature and payload must verify");
    let row_hash = *blake3::hash(payload).as_bytes();
    let inserted = store
        .insert_chat_message(
            &row_hash,
            topic.as_bytes(),
            sender.as_bytes(),
            sent_at.saturating_mul(1000),
            kind,
            body,
            Some(payload),
            None,
            local.as_bytes(),
        )
        .expect("persist received signed message");
    (row_hash, inserted)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn child_peer_process() {
    let Some(role) = std::env::var_os("BORU_E2E_ROLE") else {
        return;
    };
    let role = role.to_string_lossy().into_owned();
    let secret_bytes: [u8; 32] = hex::decode(std::env::var("BORU_E2E_SECRET").unwrap())
        .unwrap()
        .try_into()
        .expect("secret key must have 32 bytes");
    let secret = SecretKey::from_bytes(&secret_bytes);
    let topic_bytes: [u8; 32] = hex::decode(std::env::var("BORU_E2E_TOPIC").unwrap())
        .unwrap()
        .try_into()
        .expect("topic must have 32 bytes");
    let topic = TopicId::from_bytes(topic_bytes);
    let db_path = std::env::var("BORU_E2E_DB").unwrap();
    let relay_url: iroh::RelayUrl = std::env::var("BORU_E2E_RELAY")
        .unwrap()
        .parse()
        .expect("parse local test relay URL");

    let lookup = MemoryLookup::new();
    let endpoint = Endpoint::builder(presets::Minimal)
        .secret_key(secret.clone())
        .address_lookup(lookup.clone())
        .relay_mode(RelayMode::Custom(RelayMap::from(relay_url)))
        .ca_tls_config(iroh::tls::CaTlsConfig::insecure_skip_verify())
        .bind_addr("127.0.0.1:0".parse::<std::net::SocketAddr>().unwrap())
        .expect("configure loopback endpoint")
        .bind()
        .await
        .expect("bind child Iroh endpoint");
    endpoint.online().await;
    let gossip = Gossip::builder().spawn(endpoint.clone());
    let _router = Router::builder(endpoint.clone())
        .accept(GOSSIP_ALPN, gossip.clone())
        .spawn();
    let local = endpoint.id();
    let local_addr = endpoint.addr();
    emit(&format!(
        "READY {role} {} {}",
        local,
        serde_json::to_string(&local_addr).unwrap()
    ));

    let peer_addresses: Vec<iroh::EndpointAddr> = if role.starts_with("peer") {
        serde_json::from_str(&read_parent_line()).expect("parent sends peer addresses")
    } else {
        vec![serde_json::from_str(&read_parent_line())
            .expect("parent sends peer's serialized EndpointAddr")]
    };
    for address in &peer_addresses {
        lookup.set_endpoint_info(address.clone());
    }
    let peer_address = peer_addresses
        .first()
        .cloned()
        .expect("at least one rendezvous peer address");
    let bootstrap_peers = if role == "bob" {
        vec![peer_address.id]
    } else if role.starts_with("peer") {
        peer_addresses.iter().map(|address| address.id).collect()
    } else {
        Vec::new()
    };
    let mut subscription = gossip
        .subscribe(topic, bootstrap_peers)
        .await
        .expect("subscribe to shared gossip topic");
    timeout(JOIN_TIMEOUT, async {
        while !subscription.is_joined() {
            match subscription.next().await {
                Some(Ok(_)) => {}
                Some(Err(error)) => panic!("gossip join failed: {error}"),
                None => panic!("gossip stream ended before joining"),
            }
        }
    })
    .await
    .expect("timed out waiting for gossip neighbor");
    emit(&format!("JOINED {role}"));

    let store = MessageStore::open(db_path).expect("open child SQLite message store");
    if role.starts_with("peer") {
        assert_eq!(
            read_parent_line(),
            "THREE",
            "parent starts three-peer round"
        );
        let text = format!("signed broadcast from {role}");
        let payload =
            SignedMessage::sign_and_encode(&secret, &Message::Message { text: text.clone() })
                .expect("sign three-peer broadcast");
        subscription
            .broadcast(payload)
            .await
            .expect("broadcast three-peer message");
        let mut senders = std::collections::HashSet::new();
        for _ in 0..2 {
            let payload = next_signed_message(&mut subscription).await;
            let (sender, message, _) = SignedMessage::verify_and_decode(&payload)
                .expect("verify received three-peer signed message");
            assert!(peer_addresses.iter().any(|address| address.id == sender));
            let Message::Message { text } = message else {
                panic!("expected three-peer signed text")
            };
            assert_ne!(text, format!("signed broadcast from {role}"));
            assert!(senders.insert(sender), "each other peer sends once");
            let (hash, inserted) =
                persist_received(&store, &payload, &topic, &local, "text", &text);
            assert!(inserted, "persist each peer's broadcast");
            let (duplicate_hash, duplicate_inserted) =
                persist_received(&store, &payload, &topic, &local, "text", &text);
            assert_eq!(duplicate_hash, hash);
            assert!(!duplicate_inserted, "duplicate delivery is suppressed");
        }
        assert_eq!(senders.len(), 2);
        assert_eq!(store.count_messages_for_topic(topic.as_bytes()).unwrap(), 2);
        emit(&format!("RESULT {role}_persisted_two"));
        assert_eq!(read_parent_line(), "STOP");
        drop(subscription);
        drop(store);
        endpoint.close().await;
        emit(&format!("DONE {role}"));
        return;
    }
    for _phase in 0..2 {
        let command = read_parent_line();
        match (role.as_str(), command.as_str()) {
            ("alice", "TEXT_A") => {
                let text = "signed message Alice to Bob";
                let message = Message::Message { text: text.into() };
                let expected_hash = message_hash(&message);
                let signed =
                    SignedMessage::sign_and_encode(&secret, &message).expect("sign Alice message");
                subscription
                    .broadcast(signed)
                    .await
                    .expect("broadcast Alice message");
                let receipt_bytes = next_signed_message(&mut subscription).await;
                let (sender, receipt, sent_at) = SignedMessage::verify_and_decode(&receipt_bytes)
                    .expect("verify Bob's signed receipt");
                assert_eq!(sender, peer_address.id, "receipt must be signed by Bob");
                assert!(
                    matches!(receipt, Message::ReadReceipt { message_hash } if message_hash == expected_hash),
                    "Bob must acknowledge the exact Alice message"
                );
                let (_, inserted) = persist_received(
                    &store,
                    &receipt_bytes,
                    &topic,
                    &local,
                    "receipt",
                    &hex::encode(expected_hash),
                );
                assert!(inserted, "Alice must durably record Bob's receipt");
                assert_eq!(
                    store.count_messages_for_topic(topic.as_bytes()).unwrap(),
                    1,
                    "Alice's store must contain the receipt received so far"
                );
                let receipt_hash = *blake3::hash(&receipt_bytes).as_bytes();
                let row = store
                    .find_message_by_hash(&receipt_hash)
                    .unwrap()
                    .expect("receipt row exists");
                assert_eq!(row.kind, "receipt");
                assert_eq!(row.body, hex::encode(expected_hash));
                assert_eq!(row.signed_bytes.as_deref(), Some(receipt_bytes.as_slice()));
                assert_eq!(sent_at.saturating_mul(1000) as i64, row.timestamp_ms);
                emit("RESULT alice_receipt_persisted");
            }
            ("bob", "TEXT_A") => {
                let payload = next_signed_message(&mut subscription).await;
                let (sender, message, _) =
                    SignedMessage::verify_and_decode(&payload).expect("verify Alice's signed text");
                assert_eq!(sender, peer_address.id, "Alice message sender identity");
                let Message::Message { text } = message else {
                    panic!("expected Alice's signed text message")
                };
                assert_eq!(text, "signed message Alice to Bob");
                let (hash, inserted) =
                    persist_received(&store, &payload, &topic, &local, "text", &text);
                assert!(inserted, "Bob must persist Alice's received message");
                let before = store.count_messages_for_topic(topic.as_bytes()).unwrap();
                assert_eq!(before, 1);
                // Replay the same received envelope through the durable
                // receiver insertion path to exercise at-least-once delivery.
                let (duplicate_hash, duplicate_inserted) =
                    persist_received(&store, &payload, &topic, &local, "text", &text);
                assert_eq!(duplicate_hash, hash);
                assert!(!duplicate_inserted, "redelivery must be deduplicated");
                assert_eq!(
                    store.count_messages_for_topic(topic.as_bytes()).unwrap(),
                    before
                );
                let receipt = SignedMessage::sign_and_encode(
                    &secret,
                    &Message::ReadReceipt {
                        message_hash: message_hash(&Message::Message { text }),
                    },
                )
                .expect("sign exact read receipt");
                subscription
                    .broadcast(receipt)
                    .await
                    .expect("broadcast Bob's signed receipt");
                emit("RESULT bob_received_a_and_sent_receipt");
            }
            ("bob", "TEXT_B") => {
                let text = "signed message Bob to Alice";
                let payload = SignedMessage::sign_and_encode(
                    &secret,
                    &Message::Message { text: text.into() },
                )
                .expect("sign Bob message");
                subscription
                    .broadcast(payload)
                    .await
                    .expect("broadcast Bob message");
                emit("RESULT bob_sent_reverse_text");
            }
            ("alice", "TEXT_B") => {
                let payload = next_signed_message(&mut subscription).await;
                let (sender, message, _) = SignedMessage::verify_and_decode(&payload)
                    .expect("verify Bob's signed reverse text");
                assert_eq!(sender, peer_address.id, "reverse message sender identity");
                let Message::Message { text } = message else {
                    panic!("expected Bob's signed reverse text")
                };
                assert_eq!(text, "signed message Bob to Alice");
                let (_, inserted) =
                    persist_received(&store, &payload, &topic, &local, "text", &text);
                assert!(inserted, "Alice must persist Bob's received message");
                let before = store.count_messages_for_topic(topic.as_bytes()).unwrap();
                assert_eq!(before, 2, "Alice store has receipt plus reverse text");
                let (_, duplicate_inserted) =
                    persist_received(&store, &payload, &topic, &local, "text", &text);
                assert!(!duplicate_inserted, "reverse text redelivery deduplicates");
                assert_eq!(
                    store.count_messages_for_topic(topic.as_bytes()).unwrap(),
                    before
                );
                emit("RESULT alice_received_b");
            }
            _ => panic!("unexpected role/command combination: {role}/{command}"),
        }
    }

    assert_eq!(
        read_parent_line(),
        "STOP",
        "parent must explicitly stop child"
    );
    drop(subscription);
    drop(store);
    endpoint.close().await;
    emit(&format!("DONE {role}"));
}

struct ChildProcess {
    role: &'static str,
    child: Child,
    input: BufWriter<ChildStdin>,
    lines: mpsc::Receiver<String>,
    stderr: Arc<Mutex<Vec<u8>>>,
}

impl ChildProcess {
    fn start(
        role: &'static str,
        db_path: &std::path::Path,
        secret: [u8; 32],
        topic: [u8; 32],
        relay: &str,
    ) -> Self {
        let exe = std::env::current_exe().expect("current integration test executable");
        let mut child = Command::new(exe)
            .args(["--exact", "child_peer_process", "--nocapture"])
            .env("BORU_E2E_ROLE", role)
            .env("BORU_E2E_DB", db_path)
            .env(
                "XDG_DATA_HOME",
                db_path.parent().expect("app-data directory"),
            )
            .env("APPDATA", db_path.parent().expect("app-data directory"))
            .env("BORU_E2E_SECRET", hex::encode(secret))
            .env("BORU_E2E_TOPIC", hex::encode(topic))
            .env("BORU_E2E_RELAY", relay)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap_or_else(|error| panic!("spawn {role} child process: {error}"));
        let input = BufWriter::new(child.stdin.take().expect("child stdin"));
        let stdout = child.stdout.take().expect("child stdout");
        let (tx, lines) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                match line {
                    Ok(line) => {
                        let _ = tx.send(line);
                    }
                    Err(error) => {
                        let _ = tx.send(format!("__STDOUT_ERROR__ {error}"));
                        break;
                    }
                }
            }
        });
        let stderr = Arc::new(Mutex::new(Vec::new()));
        let stderr_reader = child.stderr.take().expect("child stderr");
        let stderr_capture = Arc::clone(&stderr);
        thread::spawn(move || {
            let mut reader = BufReader::new(stderr_reader);
            let mut bytes = Vec::new();
            let _ = reader.read_to_end(&mut bytes);
            *stderr_capture.lock().expect("stderr lock") = bytes;
        });
        Self {
            role,
            child,
            input,
            lines,
            stderr,
        }
    }

    fn send(&mut self, message: &str) {
        writeln!(self.input, "{message}").expect("write child command");
        self.input.flush().expect("flush child command");
    }

    fn wait_for(&self, prefix: &str, duration: Duration) -> String {
        let deadline = Instant::now() + duration;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            assert!(
                !remaining.is_zero(),
                "{} did not emit {prefix}; stderr: {}",
                self.role,
                self.stderr_text()
            );
            match self.lines.recv_timeout(remaining) {
                Ok(line) if line.starts_with(prefix) => return line,
                Ok(line) if line.starts_with("__STDOUT_ERROR__") => panic!(
                    "{} stdout failed: {line}; stderr: {}",
                    self.role,
                    self.stderr_text()
                ),
                Ok(line) if line.contains("FAILED") || line.contains("panicked at") => {
                    let mut context = vec![line];
                    while context.len() < 10 {
                        match self.lines.recv_timeout(Duration::from_millis(100)) {
                            Ok(next) => context.push(next),
                            Err(_) => break,
                        }
                    }
                    panic!(
                        "{} child failed before {prefix}: {}; stderr: {}",
                        self.role,
                        context.join("\\n"),
                        self.stderr_text()
                    );
                }
                Ok(_) => continue,
                Err(error) => panic!(
                    "{} timed out waiting for {prefix}: {error}; stderr: {}",
                    self.role,
                    self.stderr_text()
                ),
            }
        }
    }

    fn stderr_text(&self) -> String {
        String::from_utf8_lossy(&self.stderr.lock().expect("stderr lock")).into_owned()
    }

    fn wait_success(&mut self) {
        let deadline = Instant::now() + CHILD_EXIT_TIMEOUT;
        loop {
            if let Some(status) = self.child.try_wait().expect("poll child exit") {
                assert!(
                    status.success(),
                    "{} child exited {status}; stderr: {}",
                    self.role,
                    self.stderr_text()
                );
                return;
            }
            assert!(
                Instant::now() < deadline,
                "{} child did not exit within {CHILD_EXIT_TIMEOUT:?}; stderr: {}",
                self.role,
                self.stderr_text()
            );
            thread::sleep(Duration::from_millis(25));
        }
    }
}

impl Drop for ChildProcess {
    fn drop(&mut self) {
        if self.child.try_wait().ok().flatten().is_none() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

fn endpoint_from_ready(line: &str, relay_url: &iroh::RelayUrl) -> iroh::EndpointAddr {
    let fields: Vec<_> = line.splitn(4, ' ').collect();
    assert_eq!(fields.len(), 4, "READY line format: {line:?}");
    let node_id: iroh::PublicKey = fields[2].parse().expect("parse reported NodeId");
    let mut address: iroh::EndpointAddr =
        serde_json::from_str(fields[3]).expect("parse actual EndpointAddr JSON");
    assert_eq!(address.id, node_id, "reported NodeId matches EndpointAddr");
    address = address.with_relay_url(relay_url.clone());
    address
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn three_process_signed_broadcasts_persist_and_deduplicate() -> anyhow::Result<()> {
    let (relay_map, relay_url, _relay_guard) = iroh::test_utils::run_relay_server().await?;
    drop(relay_map);
    let dir = TempDir::new()?;
    let topic = [0xC3; 32];
    let mut peers = Vec::new();
    for (index, role) in ["peer0", "peer1", "peer2"].into_iter().enumerate() {
        let data_dir = dir.path().join(role);
        std::fs::create_dir_all(&data_dir)?;
        peers.push(ChildProcess::start(
            role,
            &data_dir.join("message_store.db"),
            [0x40 + index as u8; 32],
            topic,
            &relay_url.to_string(),
        ));
    }
    let ready: Vec<_> = peers
        .iter()
        .map(|peer| peer.wait_for(&format!("BORU_E2E:READY {} ", peer.role), JOIN_TIMEOUT))
        .collect();
    let addresses: Vec<_> = ready
        .iter()
        .map(|line| endpoint_from_ready(line, &relay_url))
        .collect();
    assert_eq!(
        addresses
            .iter()
            .map(|addr| addr.id)
            .collect::<std::collections::HashSet<_>>()
            .len(),
        3
    );
    for index in 0..3 {
        let others: Vec<_> = addresses
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != index)
            .map(|(_, a)| a)
            .cloned()
            .collect();
        peers[index].send(&serde_json::to_string(&others)?);
    }
    for peer in &peers {
        peer.wait_for(&format!("BORU_E2E:JOINED {}", peer.role), JOIN_TIMEOUT);
    }
    for peer in &mut peers {
        peer.send("THREE");
    }
    for peer in &peers {
        peer.wait_for(
            &format!("BORU_E2E:RESULT {}_persisted_two", peer.role),
            MESSAGE_TIMEOUT + Duration::from_secs(5),
        );
    }
    for peer in &mut peers {
        peer.send("STOP");
    }
    for peer in &peers {
        peer.wait_for(&format!("BORU_E2E:DONE {}", peer.role), CHILD_EXIT_TIMEOUT);
    }
    for peer in &mut peers {
        peer.wait_success();
    }
    for role in ["peer0", "peer1", "peer2"] {
        let store = MessageStore::open(dir.path().join(role).join("message_store.db"))?;
        let rows = store.get_messages_for_topic(&topic, 10, 0)?;
        assert_eq!(rows.len(), 2, "{role} stores both other peers' messages");
        assert_eq!(store.count_messages_for_topic(&topic)?, 2);
        assert!(rows.iter().all(|row| row.kind == "text"));
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn bidirectional_signed_messages_receipt_and_sqlite_persistence() -> anyhow::Result<()> {
    let (relay_map, relay_url, _relay_guard) = iroh::test_utils::run_relay_server().await?;
    drop(relay_map); // Children reconstruct the same relay map from its URL and trust its test TLS cert explicitly.
    let dir = TempDir::new()?;
    let alice_dir = dir.path().join("alice-data");
    let bob_dir = dir.path().join("bob-data");
    std::fs::create_dir_all(&alice_dir)?;
    std::fs::create_dir_all(&bob_dir)?;
    let alice_db = alice_dir.join("message_store.db");
    let bob_db = bob_dir.join("message_store.db");
    let alice_secret = [0x31; 32];
    let bob_secret = [0x72; 32];
    let topic = [0xA5; 32];

    let mut alice = ChildProcess::start(
        "alice",
        &alice_db,
        alice_secret,
        topic,
        &relay_url.to_string(),
    );
    let mut bob = ChildProcess::start("bob", &bob_db, bob_secret, topic, &relay_url.to_string());
    let alice_ready = alice.wait_for("BORU_E2E:READY alice ", JOIN_TIMEOUT);
    let bob_ready = bob.wait_for("BORU_E2E:READY bob ", JOIN_TIMEOUT);
    let alice_addr = endpoint_from_ready(&alice_ready, &relay_url);
    let bob_addr = endpoint_from_ready(&bob_ready, &relay_url);
    assert_ne!(
        alice_addr.id, bob_addr.id,
        "isolated processes must have distinct identities"
    );
    alice.send(&serde_json::to_string(&bob_addr)?);
    bob.send(&serde_json::to_string(&alice_addr)?);
    alice.wait_for("BORU_E2E:JOINED alice", JOIN_TIMEOUT);
    bob.wait_for("BORU_E2E:JOINED bob", JOIN_TIMEOUT);

    alice.send("TEXT_A");
    bob.send("TEXT_A");
    alice.wait_for(
        "BORU_E2E:RESULT alice_receipt_persisted",
        MESSAGE_TIMEOUT + Duration::from_secs(5),
    );
    bob.wait_for(
        "BORU_E2E:RESULT bob_received_a_and_sent_receipt",
        MESSAGE_TIMEOUT + Duration::from_secs(5),
    );

    alice.send("TEXT_B");
    bob.send("TEXT_B");
    alice.wait_for(
        "BORU_E2E:RESULT alice_received_b",
        MESSAGE_TIMEOUT + Duration::from_secs(5),
    );
    bob.wait_for(
        "BORU_E2E:RESULT bob_sent_reverse_text",
        MESSAGE_TIMEOUT + Duration::from_secs(5),
    );
    alice.send("STOP");
    bob.send("STOP");
    alice.wait_for("BORU_E2E:DONE alice", CHILD_EXIT_TIMEOUT);
    bob.wait_for("BORU_E2E:DONE bob", CHILD_EXIT_TIMEOUT);
    alice.wait_success();
    bob.wait_success();

    let alice_store = MessageStore::open(&alice_db)?;
    let bob_store = MessageStore::open(&bob_db)?;
    let alice_rows = alice_store.get_messages_for_topic(&topic, 20, 0)?;
    let bob_rows = bob_store.get_messages_for_topic(&topic, 20, 0)?;
    assert_eq!(
        alice_rows.len(),
        2,
        "Alice durably stores the receipt and Bob's reverse message"
    );
    assert_eq!(
        bob_rows.len(),
        1,
        "Bob durably stores Alice's message exactly once"
    );
    assert!(alice_rows.iter().any(|row| row.kind == "receipt"
        && row.body
            == hex::encode(message_hash(&Message::Message {
                text: "signed message Alice to Bob".into()
            }))));
    assert!(alice_rows
        .iter()
        .any(|row| row.kind == "text" && row.body == "signed message Bob to Alice"));
    assert!(bob_rows
        .iter()
        .any(|row| row.kind == "text" && row.body == "signed message Alice to Bob"));
    assert_eq!(alice_store.count_messages_for_topic(&topic)?, 2);
    assert_eq!(bob_store.count_messages_for_topic(&topic)?, 1);
    Ok(())
}
