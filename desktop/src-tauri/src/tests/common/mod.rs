use crate::{command_handler, test_fixture, AppState};
use serde_json::Value;

/// One isolated mock app and database-backed runtime per test.
pub(crate) struct Harness {
    _fixture: test_fixture::TestApp,
    app_handle: tauri::AppHandle<tauri::test::MockRuntime>,
    window: tauri::WebviewWindow<tauri::test::MockRuntime>,
}

impl Harness {
    pub(crate) async fn new() -> Self {
        let fixture = test_fixture::test_app_state().await;
        let state = AppState {
            runtime: fixture.state.runtime.clone(),
            peer_projections: fixture.state.peer_projections.clone(),
            tunnel_service: fixture.state.tunnel_service.clone(),
            whisper_handle: fixture.state.whisper_handle.clone(),
            whisper_events_rx: fixture.state.whisper_events_rx.clone(),
            runtime_handles: fixture.state.runtime_handles.clone(),
            page_requests: fixture.state.page_requests.clone(),
            sent_command_ids: fixture.state.sent_command_ids.clone(),
            data_dir: fixture.state.data_dir.clone(),
        };
        let app = tauri::test::mock_builder()
            .manage(state)
            .invoke_handler(command_handler())
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .expect("build mock Tauri app");
        let window = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .expect("build mock webview");
        Self { _fixture: fixture, app_handle: app.handle().clone(), window }
    }

    /// Restart the fixture runtime while retaining the shared test state.
    pub(crate) async fn restart(&mut self) {
        // The mock app and fixture share the runtime Arc in AppState, so the
        // existing window observes the restarted runtime without rebuilding.
        self._fixture.restart().await;
    }

    /// Invoke a registered command through Tauri's actual IPC dispatch.
    pub(crate) fn runtime(&self) -> std::sync::MutexGuard<'_, Option<boru_core::desktop_runtime::DesktopRuntime>> {
        self._fixture.runtime()
    }

    pub(crate) fn runtime_state(
        &self,
    ) -> std::sync::Arc<std::sync::Mutex<Option<boru_core::desktop_runtime::DesktopRuntime>>> {
        self._fixture.state.runtime.clone()
    }

    pub(crate) fn app_handle(&self) -> tauri::AppHandle<tauri::test::MockRuntime> {
        self.app_handle.clone()
    }

    pub(crate) fn invoke(&self, command: &str, args: Value) -> Result<Value, String> {
        self.invoke_raw(command, tauri::ipc::InvokeBody::Json(args))
    }

    /// Raw IPC entry point for malformed bodies and payload validation tests.
    pub(crate) fn invoke_raw(
        &self,
        command: &str,
        body: tauri::ipc::InvokeBody,
    ) -> Result<Value, String> {
        let request = tauri::webview::InvokeRequest {
            cmd: command.into(),
            callback: tauri::ipc::CallbackFn(0),
            error: tauri::ipc::CallbackFn(1),
            url: "tauri://localhost".parse().expect("valid test URL"),
            body,
            headers: Default::default(),
            invoke_key: tauri::test::INVOKE_KEY.to_owned(),
        };
        tauri::test::get_ipc_response(&self.window, request)
            .map(|response| response.deserialize::<Value>().expect("JSON IPC response"))
            .map_err(|error| format!("{error:?}"))
    }
}
