use super::common::Harness;
use serde_json::{json, Value};

fn payload(result: Result<Value, String>, command: &str) -> Value {
    result.unwrap_or_else(|error| panic!("{command} IPC failed: {error}"))
}

fn assert_error_code(result: Result<Value, String>, expected: &str) {
    let envelope = match result {
        Ok(Value::String(encoded)) => serde_json::from_str::<Value>(&encoded)
            .unwrap_or_else(|_| panic!("expected structured JSON error envelope, got: {encoded}")),
        Ok(value) => value,
        Err(serialized_error) => {
            // Tauri routes command errors through the IPC error callback; the
            // harness surfaces that callback as a Debug-formatted Value.
            let marker = format!("\"code\": String(\"{expected}\")");
            assert!(
                serialized_error.contains(&marker),
                "expected error code {expected}, got IPC error: {serialized_error}"
            );
            return;
        }
    };
    assert_eq!(envelope["code"], expected, "error envelope: {envelope}");
}

#[tokio::test]
async fn read_commands_return_seeded_happy_paths() {
    let harness = Harness::new().await;

    let bootstrap = payload(harness.invoke("get_bootstrap", json!({})), "get_bootstrap");
    assert_eq!(bootstrap["schema_version"], 1);
    assert!(!bootstrap["rooms"].as_array().unwrap().is_empty());

    let conversations = payload(
        harness.invoke("list_conversations", json!({})),
        "list_conversations",
    );
    assert_eq!(conversations.as_array().unwrap().len(), 2);
    assert_eq!(conversations[0]["name"], "Fixture Alpha");
    assert_eq!(conversations[1]["name"], "Fixture Beta");

    let contacts = payload(harness.invoke("get_contacts", json!({})), "get_contacts");
    assert_eq!(contacts.as_array().unwrap().len(), 2);

    let network = payload(
        harness.invoke("get_network_status", json!({})),
        "get_network_status",
    );
    assert!(network["status"].is_string());

    let settings = payload(harness.invoke("get_settings", json!({})), "get_settings");
    assert_eq!(settings["schema_version"], 1);
    assert_eq!(settings["theme"], "dark");

    let messages = payload(
        harness.invoke(
            "get_messages_page",
            json!({
                "conversationId": "a1".repeat(32),
                "requestId": "happy-page",
                "limit": 20
            }),
        ),
        "get_messages_page",
    );
    assert_eq!(messages["schema_version"], 1);
    assert_eq!(messages["items"].as_array().unwrap().len(), 20);
    assert!(messages["next_cursor"].is_string());
}

#[tokio::test]
async fn message_page_validation_and_lookup_errors_have_stable_codes() {
    let harness = Harness::new().await;
    let conversation_id = "a1".repeat(32);
    let invoke = |args| harness.invoke("get_messages_page", args);

    for limit in [0, 201] {
        assert_error_code(
            invoke(json!({
                "conversationId": conversation_id,
                "requestId": format!("bad-limit-{limit}"),
                "limit": limit
            })),
            "INVALID_PARAM",
        );
    }

    assert_error_code(
        invoke(json!({
            "conversationId": conversation_id,
            "requestId": "garbage-cursor",
            "cursor": "garbage"
        })),
        "INVALID_PARAM",
    );

    let unknown_conversation = "77".repeat(32);
    assert_error_code(
        invoke(json!({
            "conversationId": unknown_conversation,
            "requestId": "unknown-conversation"
        })),
        "NOT_FOUND",
    );
}

#[tokio::test]
async fn missing_required_fields_have_invalid_param_envelope() {
    let harness = Harness::new().await;
    // conversationId and requestId are both required by the IPC command.
    assert_error_code(
        harness.invoke("get_messages_page", json!({})),
        "INVALID_PARAM",
    );
}
