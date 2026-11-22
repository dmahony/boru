//! Real Tauri mock-runtime IPC coverage for the read-command handlers.

use super::test_fixture::{test_app_state, TestApp};
use super::{
    get_bootstrap, get_contacts, get_network_status, get_settings, list_conversations, AppState,
};
use crate::{
    __cmd__get_bootstrap, __cmd__get_contacts, __cmd__get_network_status, __cmd__get_settings,
    __cmd__list_conversations, __tauri_command_name_get_bootstrap,
    __tauri_command_name_get_contacts, __tauri_command_name_get_network_status,
    __tauri_command_name_get_settings, __tauri_command_name_list_conversations,
};
use std::sync::{Arc, Mutex};
use tauri::test::{mock_builder, mock_context, noop_assets};
use tauri::webview::InvokeRequest;
use tauri::{
    ipc::{CallbackFn, InvokeBody},
    WebviewWindowBuilder,
};

struct MockApp {
    // Keeps the temporary profile alive for the app/runtime's full lifetime.
    _fixture: TestApp,
    app: tauri::App<tauri::test::MockRuntime>,
}

fn mock_app() -> MockApp {
    let fixture = tauri::async_runtime::block_on(test_app_state());
    let runtime: Arc<Mutex<Option<super::DesktopRuntime>>> = Arc::clone(&fixture.state.runtime);
    let app = mock_builder()
        .manage(AppState { runtime })
        .invoke_handler(tauri::generate_handler![
            get_bootstrap,
            get_settings,
            get_contacts,
            get_network_status,
            list_conversations
        ])
        .build(mock_context(noop_assets()))
        .expect("build mock Tauri app");
    MockApp {
        _fixture: fixture,
        app,
    }
}

fn invoke(app: &tauri::App<tauri::test::MockRuntime>, command: &str) -> serde_json::Value {
    static NEXT_WINDOW: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let label = format!(
        "main-{}",
        NEXT_WINDOW.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    );
    let webview = WebviewWindowBuilder::new(app, &label, Default::default())
        .build()
        .expect("build mock webview");
    let response = tauri::test::get_ipc_response(
        &webview,
        InvokeRequest {
            cmd: command.into(),
            callback: CallbackFn(0),
            error: CallbackFn(1),
            url: "tauri://localhost".parse().expect("valid mock URL"),
            body: InvokeBody::default(),
            headers: Default::default(),
            invoke_key: tauri::test::INVOKE_KEY.into(),
        },
    )
    .expect("IPC command succeeds");
    response
        .deserialize()
        .expect("deserialize command response")
}

#[test]
fn read_commands_execute_through_mock_ipc() {
    let mock = mock_app();
    let bootstrap = invoke(&mock.app, "get_bootstrap");
    assert_eq!(
        bootstrap["schema_version"],
        boru_core::snapshot::SNAPSHOT_SCHEMA_VERSION
    );
    assert!(!bootstrap["identity"]["id"]
        .as_str()
        .unwrap_or_default()
        .is_empty());
    assert_eq!(
        bootstrap["rooms"][0]["name"],
        super::test_fixture::SEED_ROOM_ALPHA.0
    );

    let settings = invoke(&mock.app, "get_settings");
    assert_eq!(settings["theme"], super::test_fixture::SEED_THEME);
    assert_eq!(
        settings["schema_version"],
        boru_core::snapshot::SNAPSHOT_SCHEMA_VERSION
    );

    let contacts = invoke(&mock.app, "get_contacts");
    assert_eq!(contacts.as_array().map(Vec::len), Some(2));

    let network = invoke(&mock.app, "get_network_status");
    assert_eq!(network["ready"], true);

    let conversations = invoke(&mock.app, "list_conversations");
    assert_eq!(conversations.as_array().map(Vec::len), Some(2));
    assert_eq!(
        conversations[0]["name"],
        super::test_fixture::SEED_ROOM_ALPHA.0
    );
    assert_eq!(
        conversations[0]["last_activity_at_ms"],
        super::test_fixture::SEED_ROOM_ALPHA.1
    );
    assert_eq!(
        conversations[1]["name"],
        super::test_fixture::SEED_ROOM_BETA.0
    );
    assert_eq!(
        conversations[1]["last_activity_at_ms"],
        super::test_fixture::SEED_ROOM_BETA.1
    );
}
