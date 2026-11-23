pub(crate) mod common;

#[tokio::test]
async fn read_commands_are_invokable_without_a_desktop_window() {
    let harness = common::Harness::new().await;
    for command in [
        "get_bootstrap",
        "list_conversations",
        "get_contacts",
        "get_network_status",
        "get_settings",
    ] {
        let response = harness.invoke(command, serde_json::json!({}));
        assert!(response.is_ok(), "{command} IPC response: {response:?}");
    }
}

#[tokio::test]
async fn message_page_rejects_bad_parameters_and_accepts_cancellation_for_unknown_id() {
    let harness = common::Harness::new().await;
    let invalid_limit = harness.invoke(
        "get_messages_page",
        serde_json::json!({
            "conversationId": "a1".repeat(32),
            "cursor": null,
            "limit": 0,
            "requestId": "invalid-limit",
        }),
    );
    assert!(
        invalid_limit.is_err(),
        "zero limit must be rejected: {invalid_limit:?}"
    );

    let malformed_cursor = harness.invoke(
        "get_messages_page",
        serde_json::json!({
            "conversationId": "a1".repeat(32),
            "cursor": "not-a-valid-cursor",
            "limit": 10,
            "requestId": "malformed-cursor",
        }),
    );
    assert!(
        malformed_cursor.is_err(),
        "malformed cursor must be rejected: {malformed_cursor:?}"
    );

    let cancel_unknown = harness.invoke(
        "cancel_messages_page",
        serde_json::json!({
            "requestId": "already-completed-or-unknown",
        }),
    );
    assert!(
        cancel_unknown.is_ok(),
        "unknown cancellation should be harmless: {cancel_unknown:?}"
    );
}
