use super::{get_messages_page_impl, page_cancel, test_harness::Harness};
use crate::bridge::AppError;
use boru_core::{chat_core::{Message, SignedMessage}, proto::TopicId};

#[tokio::test]
async fn next_cursor_is_none_exactly_on_the_last_page() {
    let harness = Harness::new().await;
    let topic = TopicId::from_bytes([0xA1; 32]);
    let topic_text = topic.to_string();
    let key = iroh::SecretKey::generate();
    {
        let guard = harness.app.runtime();
        let runtime = guard.as_ref().unwrap();
        for n in 0..5u64 {
            let bytes = SignedMessage::sign_and_encode(&key, &Message::Message { text: format!("page-{n}") }).unwrap();
            runtime.storage().insert_chat_message(&[n as u8 + 1; 32], &topic, key.public().as_bytes(), 100 + n, &bytes).unwrap();
        }
    }
    let mut cursor = None;
    let mut seen = Vec::new();
    let mut page_lengths = Vec::new();
    loop {
        let page = get_messages_page_impl(&harness.app.state, topic_text.clone(), cursor, Some(2), format!("pagination-{}", seen.len())).await.unwrap();
        page_lengths.push(page.items.len());
        seen.extend(page.items.iter().map(|item| item.body.clone()));
        if let Some(next) = page.next_cursor {
            assert!(page_lengths.len() < 3, "cursor present on final page");
            assert!(!page.items.is_empty());
            cursor = Some(next.as_str().to_owned());
        } else {
            assert_eq!(page_lengths.len(), 3);
            assert_eq!(seen.len(), 5);
            break;
        }
    }
    assert_eq!(page_lengths, [2, 2, 1]);
    assert_eq!(seen, (0..5).rev().map(|n| format!("page-{n}")).collect::<Vec<_>>());
}

#[tokio::test]
async fn unknown_conversation_returns_not_found_instead_of_empty_page() {
    let harness = Harness::new().await;
    let unknown = TopicId::from_bytes([0xD4; 32]).to_string();
    let result = get_messages_page_impl(&harness.app.state, unknown.clone(), None, Some(10), "missing".into()).await;
    assert!(matches!(result, Err(AppError::NotFound { entity, id }) if entity == "conversation" && id == unknown));
}

#[tokio::test]
async fn cancelled_before_fetch_returns_cancelled_ten_times() {
    for _ in 0..10 {
        let cancel = page_cancel::RequestCancel::new();
        cancel.cancel();
        let result = page_cancel::run_cancellable_blocking(cancel, || Ok(())).await;
        assert!(matches!(result, Err(AppError::Cancelled)));
    }
}

#[tokio::test]
async fn dropped_caller_cancels_mid_flight_repeatedly_without_leaking_worker() {
    for _ in 0..10 {
        let cancel = page_cancel::RequestCancel::new();
        let worker_token = cancel.clone();
        let observed_token = worker_token.clone();
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let task = tokio::spawn(page_cancel::run_cancellable_blocking(cancel, move || {
            let _ = started_tx.send(());
            let _ = release_rx.recv();
            if worker_token.is_cancelled() {
                return Err(AppError::Cancelled);
            }
            Ok(())
        }));
        tokio::time::timeout(std::time::Duration::from_secs(3), started_rx)
            .await.expect("blocking worker started before timeout").expect("start signal");
        task.abort();
        tokio::task::yield_now().await;
        assert!(observed_token.is_cancelled(), "dropped caller cancels request");
        release_tx.send(()).expect("worker still waiting");
    }
}
