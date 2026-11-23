use super::common::Harness;
use crate::test_fixture::{SEED_LONG_TOPIC, SEED_LONG_TOTAL};
use serde_json::Value;
use std::collections::HashSet;

fn page(harness: &Harness, cursor: Option<String>, request_id: &str) -> Value {
    harness
        .invoke(
            "get_messages_page",
            serde_json::json!({
                "conversationId": SEED_LONG_TOPIC.to_string(),
                "cursor": cursor,
                "limit": 50,
                "requestId": request_id,
            }),
        )
        .unwrap_or_else(|error| panic!("get_messages_page IPC failed: {error}"))
}

#[tokio::test]
async fn traverses_all_messages_in_stable_descending_order() {
    let harness = Harness::new().await;
    let mut cursor = None;
    let mut ids = Vec::new();
    let mut page_count = 0;

    loop {
        let response = page(&harness, cursor, &format!("page-{page_count}"));
        let items = response["items"].as_array().expect("page items array");
        assert!(
            !items.is_empty(),
            "pagination returned an empty intermediate page"
        );
        for item in items {
            ids.push((
                item["timestamp_ms"].as_u64().expect("timestamp"),
                item["id"].as_str().expect("message id").to_owned(),
            ));
        }
        page_count += 1;
        let next = response["next_cursor"].as_str().map(str::to_owned);
        match next {
            Some(next) => {
                assert_eq!(items.len(), 50, "non-final page must be full");
                cursor = Some(next);
            }
            None => {
                assert!(items.len() <= 50, "final page exceeds requested limit");
                break;
            }
        }
    }

    assert_eq!(ids.len(), SEED_LONG_TOTAL);
    assert_eq!(page_count, SEED_LONG_TOTAL.div_ceil(50));
    let unique: HashSet<_> = ids.iter().map(|(_, id)| id).collect();
    assert_eq!(
        unique.len(),
        ids.len(),
        "duplicate message ids across pages"
    );
    assert!(
        ids.windows(2).all(|pair| pair[0].0 > pair[1].0),
        "messages are not globally descending"
    );
}

#[tokio::test]
async fn rejected_page_request_does_not_corrupt_following_queries() {
    let harness = Harness::new().await;
    // Malformed cursor is rejected before the blocking page operation starts. This
    // is the deterministic cancellation boundary available through mock IPC; the
    // harness cannot pause a running blocking closure to race a real abort against it.
    let rejected = harness.invoke(
        "get_messages_page",
        serde_json::json!({
            "conversationId": SEED_LONG_TOPIC.to_string(),
            "cursor": "not-a-valid-cursor",
            "limit": 50,
            "requestId": "aborted-page",
        }),
    );
    assert!(
        rejected.is_err(),
        "malformed cursor should reject the page request"
    );

    let response = page(&harness, None, "following-page");
    let items = response["items"].as_array().expect("subsequent page items");
    assert_eq!(items.len(), 50);
    assert!(response["next_cursor"].as_str().is_some());
}
