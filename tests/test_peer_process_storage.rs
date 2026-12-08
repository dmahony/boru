#![cfg(feature = "net")]

//! Process-boundary storage smoke test. This deliberately tests persistence in
//! separate OS processes and isolated app-data directories; transport is still
//! covered by `test_peer_chat_e2e` and is not simulated here.

use std::{path::PathBuf, process::Command};

use boru_core::{
    chat_core::{message_hash, Message, SignedMessage},
    storage::Storage,
    TopicId,
};
use iroh::SecretKey;

const CHILD_ENV: &str = "BORU_PEER_PROCESS_TEST_DIR";

#[test]
fn isolated_peer_storage_worker() {
    let Some(data_dir) = std::env::var_os(CHILD_ENV) else {
        return;
    };
    let data_dir = PathBuf::from(data_dir);
    let role = std::env::var("BORU_PEER_PROCESS_ROLE").expect("worker role");
    let (sender_key, recipient_key, text) = match role.as_str() {
        "alice" => (
            SecretKey::from_bytes(&[0x11; 32]),
            [0x22; 32],
            "alice-to-bob",
        ),
        "bob" => (
            SecretKey::from_bytes(&[0x22; 32]),
            [0x11; 32],
            "bob-to-alice",
        ),
        _ => panic!("unexpected worker role"),
    };
    let topic = TopicId::from_bytes([0x33; 32]);
    let message = Message::Message {
        text: text.to_owned(),
    };
    let signed = SignedMessage::sign_and_encode(&sender_key, &message).expect("sign text");
    let hash = message_hash(&message);
    let storage = Storage::open(&data_dir).expect("open isolated peer database");

    assert!(storage
        .insert_chat_message(&hash, &topic, sender_key.public().as_bytes(), 1, &signed)
        .expect("first message insert"));
    assert!(!storage
        .insert_chat_message(&hash, &topic, sender_key.public().as_bytes(), 1, &signed)
        .expect("duplicate is ignored"));

    // Record a signed exact-receipt outcome in the recipient's own DB. The
    // assertion is durable-state evidence, not a claim that gossip delivered it.
    let receipt = Message::ReadReceiptExact {
        message_hash: hash,
        message_id: [0x44; 32],
    };
    let receipt_bytes =
        SignedMessage::sign_and_encode(&SecretKey::from_bytes(&recipient_key), &receipt)
            .expect("sign receipt");
    let receipt_hash = message_hash(&receipt);
    assert!(storage
        .insert_chat_message(&receipt_hash, &topic, &recipient_key, 2, &receipt_bytes)
        .expect("persist receipt"));
}

#[test]
fn two_os_processes_persist_peer_messages_and_receipts_once() {
    let temp = tempfile::tempdir().expect("temporary root");
    let executable = std::env::current_exe().expect("integration test executable");
    for role in ["alice", "bob"] {
        let data_dir = temp.path().join(role);
        std::fs::create_dir_all(&data_dir).expect("peer data dir");
        let output = Command::new(&executable)
            .args(["--exact", "isolated_peer_storage_worker", "--nocapture"])
            .env(CHILD_ENV, &data_dir)
            .env("BORU_PEER_PROCESS_ROLE", role)
            .output()
            .expect("spawn isolated peer worker");
        assert!(
            output.status.success(),
            "{role} process failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );

        // Reopen the exact database from the parent process and prove the
        // child's signed text and receipt rows survived process exit.
        let reopened = Storage::open(&data_dir).expect("reopen child database");
        let rows = reopened
            .get_recent_chat_messages_for_topic(&TopicId::from_bytes([0x33; 32]), 10)
            .expect("read persisted rows");
        assert_eq!(rows.len(), 2, "one text and one receipt row for {role}");
        assert_ne!(rows[0].1, rows[1].1, "text and receipt are distinct");
    }
}
