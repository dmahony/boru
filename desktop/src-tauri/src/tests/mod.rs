use crate::{bridge, delivery_status_for_state};

pub(crate) mod common;

#[test]
fn page_delivery_status_maps_only_known_store_rows() {
    let store = boru_core::store::MessageStore::memory().unwrap();
    let present = [11u8; 32];
    let absent = [12u8; 32];
    store.insert_chat_message(&present, &[1; 32], &[2; 32], 1, "text", "hello", None, None, &[3; 32]).unwrap();
    store.update_message_delivery_state_monotonic(&present, "delivered").unwrap();
    let states = store.delivery_states_for_hashes(&[present.to_vec(), absent.to_vec()]).unwrap();
    assert_eq!(delivery_status_for_state(Some("delivered")), Some(bridge::dto::DeliveryStatusDto::Delivered));
    assert_eq!(delivery_status_for_state(states.get(absent.as_slice()).map(String::as_str)), None);
}

#[tokio::test]
async fn get_bootstrap_smoke_test() {
    let harness = common::Harness::new().await;
    let response = harness.invoke("get_bootstrap", serde_json::json!({}));
    assert!(response.is_ok(), "get_bootstrap IPC response: {response:?}");
}
