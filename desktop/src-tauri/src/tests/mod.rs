pub(crate) mod common;

#[test]
fn send_message_bridge_json_uses_camel_case_contract() {
    let request_json = serde_json::json!({
        "request": {
            "idempotencyKey": "sample-key",
            "conversationId": vec![0; 32],
            "text": "hello",
            "threadTarget": null
        }
    });
    let args: crate::SendMessageArgs = serde_json::from_value(request_json.clone())
        .expect("sample request matches the bridge contract");
    let round_trip = serde_json::to_value(args).expect("request serialization succeeds");
    assert_eq!(round_trip, request_json);

    let response_json = serde_json::to_value(crate::SendMessageResponse {
        event_id: 42,
        message_hash: "00".repeat(32),
    })
    .expect("response serialization succeeds");
    assert_eq!(response_json.as_object().map(|object| object.keys().cloned().collect::<Vec<_>>()),
        Some(vec!["eventId".to_owned(), "messageHash".to_owned()]));
}

#[tokio::test]
async fn get_bootstrap_smoke_test() {
    let harness = common::Harness::new().await;
    let response = harness.invoke("get_bootstrap", serde_json::json!({}));
    assert!(response.is_ok(), "get_bootstrap IPC response: {response:?}");
}
