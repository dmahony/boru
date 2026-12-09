#![cfg(feature = "net")]

//! Real gossip round-trip coverage for the signed chat-message envelope.
//!
//! This is a deterministic in-process network test, not a Tauri process/GUI
//! test. It verifies signed text reaches the other peer in both directions and
//! that replaying the same signed envelope creates no second SQLite row.

use std::{
    io::Write,
    process::{Command, Stdio},
    time::Duration,
};

use boru_core::{
    chat_core::{message_hash, Message, SignedMessage},
    net::{Gossip, GOSSIP_ALPN},
    proto::TopicId,
    store::MessageStore,
};
use iroh::{
    address_lookup::memory::MemoryLookup, endpoint::presets, protocol::Router, tls::CaTlsConfig,
    Endpoint, RelayMode, SecretKey,
};
use n0_error::Result;
use n0_future::StreamExt;

// Child-side startup probe: invoke this exact test with --nocapture and read READY.
#[tokio::test]
async fn process_endpoint_ready_worker() {
    let Ok(config) = std::env::var("BORU_RELAY_CONFIG") else {
        return;
    };
    let relay_config: iroh::RelayConfig = serde_json::from_str(&config).expect("relay config");
    let relay = iroh::RelayMap::from(relay_config);
    let endpoint = Endpoint::builder(presets::Minimal)
        .relay_mode(RelayMode::Custom(relay))
        .secret_key(SecretKey::generate())
        .alpns(vec![GOSSIP_ALPN.to_vec()])
        .ca_tls_config(CaTlsConfig::insecure_skip_verify())
        .bind()
        .await
        .expect("bind endpoint");
    println!(
        "READY {}",
        serde_json::to_string(&endpoint.addr()).expect("encode address")
    );
    std::io::stdout().flush().expect("flush READY line");
    // Keep this startup probe bounded: endpoint bind/READY is the rendezvous contract.
}

#[tokio::test]
async fn subprocess_endpoint_start_probe_reports_rendezvous() -> Result<()> {
    let (relay_map, relay_url, _guard) = iroh::test_utils::run_relay_server().await?;
    let relay_config = relay_map.get(&relay_url).expect("relay config");
    let relay_json = serde_json::to_string(relay_config.as_ref()).expect("serialize relay config");
    let executable = std::env::current_exe()?;
    let argv = ["--exact", "process_endpoint_ready_worker", "--nocapture"];
    let output = Command::new("timeout")
        .args(["30s", executable.to_str().expect("test exe")])
        .args(argv)
        .env("BORU_RELAY_CONFIG", relay_json)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "argv={argv:?}, status={}, stdout={stdout}, stderr={stderr}",
        output.status
    );
    let ready = stdout
        .lines()
        .find(|line| line.starts_with("READY "))
        .unwrap_or_else(|| {
            panic!(
                "argv={argv:?}, status={}, stdout={stdout}, stderr={stderr}",
                output.status
            )
        });
    let address: iroh::EndpointAddr =
        serde_json::from_str(ready.trim_start_matches("READY ")).expect("decode address");
    assert_eq!(address.id.as_bytes().len(), 32);
    Ok(())
}

async fn endpoint(relay: iroh::RelayMap, secret: SecretKey) -> Result<Endpoint> {
    let endpoint = Endpoint::builder(presets::Minimal)
        .relay_mode(RelayMode::Custom(relay))
        .secret_key(secret)
        .alpns(vec![GOSSIP_ALPN.to_vec()])
        .ca_tls_config(CaTlsConfig::insecure_skip_verify())
        .bind()
        .await?;
    endpoint.online().await;
    Ok(endpoint)
}

async fn receive_text(
    receiver: &mut boru_core::api::GossipReceiver,
    store: &MessageStore,
    topic: &[u8; 32],
    local: &[u8; 32],
    expected_sender: iroh::PublicKey,
    expected_text: &str,
) -> Result<[u8; 32]> {
    loop {
        let event = tokio::time::timeout(Duration::from_secs(20), receiver.next())
            .await
            .expect("gossip message timeout")
            .expect("gossip stream closed")?;
        let boru_core::api::Event::Received(envelope) = event else {
            continue;
        };
        let (sender, message, sent_at, message_id) =
            SignedMessage::verify_and_decode_with_id(&envelope.content)?;
        let Message::Message { text } = message else {
            continue;
        };
        if sender != expected_sender || text != expected_text {
            continue;
        }
        let content_hash = message_hash(&Message::Message { text: text.clone() });
        let is_new = store.insert_chat_message(
            &content_hash,
            topic,
            sender.as_bytes(),
            sent_at.saturating_mul(1_000),
            "text",
            &text,
            Some(&envelope.content),
            None,
            local,
        )?;
        assert!(is_new, "first delivery must insert a durable row");
        // A duplicate network delivery must be acknowledged by storage as a no-op.
        assert!(
            !store.insert_chat_message(
                &content_hash,
                topic,
                sender.as_bytes(),
                sent_at.saturating_mul(1_000),
                "text",
                &text,
                Some(&envelope.content),
                None,
                local,
            )?,
            "replayed envelope must not create another durable row"
        );
        return Ok(message_id);
    }
}

async fn receive_exact_receipt(
    receiver: &mut boru_core::api::GossipReceiver,
    expected_sender: iroh::PublicKey,
    expected_id: [u8; 32],
) -> Result<()> {
    loop {
        let event = tokio::time::timeout(Duration::from_secs(20), receiver.next())
            .await
            .expect("read receipt timeout")
            .expect("gossip stream closed")?;
        let boru_core::api::Event::Received(envelope) = event else {
            continue;
        };
        let (sender, message, _, _) = SignedMessage::verify_and_decode_with_id(&envelope.content)?;
        if sender == expected_sender
            && matches!(message, Message::ReadReceiptExact { message_id, .. } if message_id == expected_id)
        {
            return Ok(());
        }
    }
}

#[tokio::test]
async fn signed_chat_text_is_bidirectional_and_persisted_once() -> Result<()> {
    let (relay_map, relay_url, _relay_guard) = iroh::test_utils::run_relay_server().await?;
    let lookup = MemoryLookup::new();
    let key_a = SecretKey::generate();
    let key_b = SecretKey::generate();
    let endpoint_a = endpoint(relay_map.clone(), key_a.clone()).await?;
    let endpoint_b = endpoint(relay_map.clone(), key_b.clone()).await?;
    lookup.add_endpoint_info(endpoint_a.addr().with_relay_url(relay_url.clone()));
    lookup.add_endpoint_info(endpoint_b.addr().with_relay_url(relay_url));
    endpoint_a.address_lookup()?.add(lookup.clone());
    endpoint_b.address_lookup()?.add(lookup);

    let gossip_a = Gossip::builder().spawn(endpoint_a.clone());
    let gossip_b = Gossip::builder().spawn(endpoint_b.clone());
    let _router_a = Router::builder(endpoint_a.clone())
        .accept(GOSSIP_ALPN, gossip_a.clone())
        .spawn();
    let _router_b = Router::builder(endpoint_b.clone())
        .accept(GOSSIP_ALPN, gossip_b.clone())
        .spawn();
    let topic = TopicId::from_bytes(*blake3::hash(b"signed-chat-roundtrip").as_bytes());
    let (joined_a, joined_b) = tokio::try_join!(
        gossip_a.subscribe_and_join(topic, vec![]),
        gossip_b.subscribe_and_join(topic, vec![endpoint_a.id()]),
    )?;
    let (sender_a, mut receiver_a) = joined_a.split();
    let (sender_b, mut receiver_b) = joined_b.split();

    let dir = tempfile::tempdir()?;
    let store_a = MessageStore::open(dir.path().join("peer-a.sqlite"))?;
    let store_b = MessageStore::open(dir.path().join("peer-b.sqlite"))?;

    let text_a = "real signed text from peer A";
    let signed_a = SignedMessage::sign_and_encode(
        &key_a,
        &Message::Message {
            text: text_a.into(),
        },
    )?;
    sender_a.broadcast(signed_a.clone()).await?;
    let id_a_at_b = receive_text(
        &mut receiver_b,
        &store_b,
        topic.as_bytes(),
        key_b.public().as_bytes(),
        key_a.public(),
        text_a,
    )
    .await?;
    assert_eq!(
        store_b
            .get_messages_for_topic(topic.as_bytes(), 10, 0)?
            .len(),
        1
    );

    let receipt = SignedMessage::sign_and_encode(
        &key_b,
        &Message::ReadReceiptExact {
            message_hash: message_hash(&Message::Message {
                text: text_a.into(),
            }),
            message_id: id_a_at_b,
        },
    )?;
    sender_b.broadcast(receipt).await?;
    receive_exact_receipt(&mut receiver_a, key_b.public(), id_a_at_b).await?;

    let text_b = "real signed text from peer B";
    let signed_b = SignedMessage::sign_and_encode(
        &key_b,
        &Message::Message {
            text: text_b.into(),
        },
    )?;
    sender_b.broadcast(signed_b.clone()).await?;
    receive_text(
        &mut receiver_a,
        &store_a,
        topic.as_bytes(),
        key_a.public().as_bytes(),
        key_b.public(),
        text_b,
    )
    .await?;
    assert_eq!(
        store_a
            .get_messages_for_topic(topic.as_bytes(), 10, 0)?
            .len(),
        1
    );

    // Re-deliver the exact signed envelope to exercise the duplicate path
    // independently of gossip's own transport-level deduplication.
    let (_, Message::Message { text }, sent_at, _) =
        SignedMessage::verify_and_decode_with_id(&signed_a)?
    else {
        unreachable!("encoded text envelope decodes as text")
    };
    let hash = message_hash(&Message::Message { text: text.clone() });
    assert!(!store_b.insert_chat_message(
        &hash,
        topic.as_bytes(),
        key_a.public().as_bytes(),
        sent_at.saturating_mul(1_000),
        "text",
        &text,
        Some(&signed_a),
        None,
        key_b.public().as_bytes(),
    )?);
    assert_eq!(
        store_b
            .get_messages_for_topic(topic.as_bytes(), 10, 0)?
            .len(),
        1
    );
    Ok(())
}
