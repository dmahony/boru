//! Create a disposable app-data profile with a normal Boru runtime and signed history.
//! Usage: seed_benchmark_profile <empty-app-data-dir> [message-count]
use anyhow::{bail, Context, Result};
use boru_core::{
    conversations::{ConversationEntry, ConversationStore},
    desktop_runtime::{DesktopRuntime, DesktopRuntimeConfig},
    proto::TopicId,
};
use std::path::PathBuf;

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let dir = PathBuf::from(
        args.next()
            .context("usage: seed_benchmark_profile <empty-app-data-dir> [message-count]")?,
    );
    let count = args
        .next()
        .map(|v| v.to_string_lossy().parse::<usize>())
        .transpose()?
        .unwrap_or(10_000);
    if args.next().is_some() || count != 10_000 {
        bail!("this benchmark seeder requires exactly 10,000 messages");
    }
    std::fs::create_dir_all(&dir)?;
    if std::fs::read_dir(&dir)?.next().is_some() {
        bail!(
            "refusing to seed a non-empty profile directory: {}",
            dir.display()
        );
    }
    let key = iroh::SecretKey::generate();
    let encoded = key
        .to_bytes()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    std::fs::write(dir.join("secret_key.txt"), format!("{encoded}\n"))?;
    let rt = tokio::runtime::Runtime::new().context("create runtime")?;
    rt.block_on(async {
        let config = DesktopRuntimeConfig {
            data_dir: dir.clone(),
            secret_key: Some(key.clone()),
            relay_mode: iroh::RelayMode::Disabled,
            bind_port: 0,
            enable_mdns: false,
            enable_dht: false,
            publish_direct_addresses: false,
        };
        let (mut runtime, _handles) = DesktopRuntime::start_from_config(config).await?;
        let topic = TopicId::from_bytes([0xA1; 32]);
        let mut conversations = ConversationStore::empty_at(&dir);
        let mut room = ConversationEntry::new_group(topic, "BRT-065 benchmark room");
        room.created_at_unix_ms = 1_700_000_000_000;
        room.last_seen_at_unix_ms = 1_700_000_000_000;
        conversations.upsert(room);
        conversations.save_to_sqlite(runtime.storage())?;
        let topic_bytes = *topic.as_bytes();
        for index in 1..=count {
            let text = format!("benchmark-message-{index:05} — representative room history");
            let message = boru_core::chat_core::Message::Message { text: text.clone() };
            let signed = boru_core::chat_core::SignedMessage::sign_and_encode(&key, &message)?;
            let hash = blake3::hash(&signed);
            runtime.message_store().insert_chat_message(
                hash.as_bytes(),
                &topic_bytes,
                key.public().as_bytes(),
                1_700_000_000_000 + index as u64,
                "text",
                &text,
                Some(&signed),
                None,
                key.public().as_bytes(),
            )?;
        }
        let actual = runtime
            .message_store()
            .count_signed_messages_for_topic(&topic_bytes)?;
        anyhow::ensure!(
            actual == count,
            "stored signed row count mismatch: {actual}"
        );
        let first = runtime.message_store().get_messages_keyset(
            &topic_bytes,
            None,
            runtime
                .message_store()
                .message_history_snapshot(&topic_bytes)?,
            1,
        )?;
        anyhow::ensure!(
            first.len() == 1,
            "production keyset reader did not return the first row"
        );
        runtime.stop().await?;
        println!(
            "profile={} topic={:?} signed_messages={} page_reader_verified=true",
            dir.display(),
            topic,
            actual
        );
        Ok::<(), anyhow::Error>(())
    })?;
    Ok(())
}
