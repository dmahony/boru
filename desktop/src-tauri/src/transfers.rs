//! Tauri IPC for durable inbound file downloads. SQLite-backed runtime rows
//! are the source of truth; frontends should refresh with get/list after actions.
use serde::Serialize;
use tauri::State;
use crate::{bridge::AppError, AppState};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadDto {
    id: i64, content_hash: String, remote_peer: String, state: String,
    bytes_downloaded: u64, total_bytes: u64, created_at_ms: u64, updated_at_ms: u64,
    last_error: Option<String>, retry_count: u32, next_retry_at_ms: Option<u64>,
}
impl From<boru_core::storage::Download> for DownloadDto {
    fn from(d: boru_core::storage::Download) -> Self { Self { id:d.id, content_hash:d.content_hash, remote_peer:d.remote_peer, state:d.state, bytes_downloaded:d.bytes_downloaded, total_bytes:d.total_bytes, created_at_ms:d.created_at_ms, updated_at_ms:d.updated_at_ms, last_error:d.last_error, retry_count:d.retry_count, next_retry_at_ms:d.next_retry_at_ms } }
}
async fn act(state: State<'_, AppState>, id:i64, action: fn(&boru_core::desktop_runtime::DesktopRuntime,i64)->anyhow::Result<()>) -> Result<(),AppError> {
    super::with_runtime(state, move |r| action(r,id).map_err(|e| AppError::Internal(e.to_string()))).await
}
#[tauri::command]
pub async fn pause_download(state:State<'_,AppState>, id:i64)->Result<(),AppError>{act(state,id,boru_core::desktop_runtime::DesktopRuntime::pause_file_download).await}
#[tauri::command]
pub async fn cancel_download(state:State<'_,AppState>, id:i64)->Result<(),AppError>{act(state,id,boru_core::desktop_runtime::DesktopRuntime::cancel_file_download).await}
#[tauri::command]
pub async fn retry_download(state:State<'_,AppState>, id:i64)->Result<(),AppError>{act(state,id,boru_core::desktop_runtime::DesktopRuntime::retry_file_download).await}
#[tauri::command]
pub async fn get_download(state:State<'_,AppState>, id:i64)->Result<Option<DownloadDto>,AppError>{super::with_runtime(state,move|r|r.file_download(id).map(|d|d.map(Into::into)).map_err(|e|AppError::Internal(e.to_string()))).await}
#[tauri::command]
pub async fn list_downloads(state:State<'_,AppState>)->Result<Vec<DownloadDto>,AppError>{super::with_runtime(state,|r|r.file_downloads().map(|ds|ds.into_iter().map(Into::into).collect()).map_err(|e|AppError::Internal(e.to_string()))).await}
