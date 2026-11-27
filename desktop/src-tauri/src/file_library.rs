use serde::{Deserialize, Serialize};
use tauri::State;

fn mime_for(path: &std::path::Path) -> String {
    match path
        .extension()
        .and_then(|x| x.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "txt" => "text/plain",
        "md" => "text/markdown",
        "pdf" => "application/pdf",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" => "audio/ogg",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "zip" => "application/zip",
        "json" => "application/json",
        "csv" => "text/csv",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        _ => "application/octet-stream",
    }
    .to_owned()
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileLibraryDto {
    pub id: String,
    pub display_name: String,
    pub description: Option<String>,
    pub content_hash: String,
    pub size_bytes: u64,
    pub mime_type: String,
    pub storage_mode: boru_core::file_library::StorageMode,
    pub source_path: Option<String>,
}
impl From<boru_core::file_library::FileLibraryRow> for FileLibraryDto {
    fn from(r: boru_core::file_library::FileLibraryRow) -> Self {
        Self {
            id: r.id,
            display_name: r.display_name,
            description: r.description,
            content_hash: r.content_hash,
            size_bytes: r.size_bytes,
            mime_type: r.mime_type,
            storage_mode: r.storage_mode,
            source_path: r.source_path,
        }
    }
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListRequest {
    pub filter: Option<String>,
    pub offset: Option<usize>,
    pub limit: Option<usize>,
}

#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum FileLibraryError {
    Validation { reason: boru_core::file_library::FileValidationError },
    Message { message: String },
}
impl From<String> for FileLibraryError {
    fn from(message: String) -> Self { Self::Message { message } }
}
impl From<&str> for FileLibraryError {
    fn from(message: &str) -> Self { Self::Message { message: message.to_owned() } }
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportRequest {
    pub source_path: String,
    pub display_name: String,
    pub description: Option<String>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReferenceRequest {
    pub source_path: String,
    pub display_name: String,
    pub description: Option<String>,
    pub conversation_id: String,
}

fn with_library<T>(
    state: &State<'_, crate::AppState>,
    f: impl FnOnce(&boru_core::storage::Storage, &str, &std::path::Path) -> Result<T, String>,
) -> Result<T, String> {
    let data = state
        .data_dir
        .lock()
        .map_err(|_| "data directory lock poisoned")?
        .clone()
        .ok_or("application data directory unavailable")?;
    let guard = state.runtime.lock().map_err(|_| "runtime lock poisoned")?;
    let runtime = guard.as_ref().ok_or("runtime unavailable")?;
    let profile = runtime
        .profile_snapshot()
        .ok_or("profile unavailable")?
        .user_id
        .to_string();
    let root = data.join("file-library");
    std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    f(runtime.storage().as_ref(), &profile, &root)
}
#[tauri::command]
pub fn file_library_catalogue(
    state: State<'_, crate::AppState>,
    request: ListRequest,
) -> Result<Vec<FileLibraryDto>, FileLibraryError> {
    with_library(&state, |db, profile, _| {
        db.file_library_rows(profile, request.filter.as_deref())
            .map(|v| {
                let offset = request.offset.unwrap_or(0);
                let limit = request.limit.unwrap_or(100).min(500);
                v.into_iter().skip(offset).take(limit).map(Into::into).collect()
            })
            .map_err(|e| e.to_string())
    }).map_err(Into::into)
}
#[tauri::command]
pub fn file_library_filter(
    state: State<'_, crate::AppState>,
    request: ListRequest,
) -> Result<Vec<FileLibraryDto>, FileLibraryError> {
    file_library_catalogue(state, request)
}
#[tauri::command]
pub fn file_library_detail(
    state: State<'_, crate::AppState>,
    id: String,
) -> Result<Option<FileLibraryDto>, String> {
    with_library(&state, |db, profile, _| {
        db.get_file_library_row(profile, &id)
            .map(|r| r.map(Into::into))
            .map_err(|e| e.to_string())
    })
}
#[tauri::command]
pub fn file_library_import(
    state: State<'_, crate::AppState>,
    request: ImportRequest,
) -> Result<FileLibraryDto, String> {
    with_library(&state, |db, profile, root| {
        let source = std::path::PathBuf::from(&request.source_path);
        boru_core::file_library::validate_file_for_library(
            root,
            &source,
            &request.display_name,
            request.description.as_deref(),
        )
        .map_err(|e| format!("validation: {e:?}"))?;
        let bytes = std::fs::read(&source).map_err(|e| e.to_string())?;
        let hash = blake3::hash(&bytes).to_hex().to_string();
        let mime = mime_for(&source);
        db.put_file_object(
            &hash,
            bytes.len() as u64,
            &mime,
            &request.display_name,
            &bytes,
        )
        .map_err(|e| e.to_string())?;
        let row = boru_core::file_library::FileLibraryRow {
            id: hash.clone(),
            display_name: request.display_name,
            description: request.description,
            content_hash: hash,
            size_bytes: bytes.len() as u64,
            mime_type: mime,
            storage_mode: boru_core::file_library::StorageMode::Import,
            source_path: None,
        };
        db.put_file_library_row(profile, &row)
            .map_err(|e| e.to_string())?;
        db.get_file_library_row(profile, &row.id)
            .map_err(|e| e.to_string())?
            .map(Into::into)
            .ok_or_else(|| "library row not found after insert".into())
    })
}
#[tauri::command]
pub fn file_library_reference(
    state: State<'_, crate::AppState>,
    request: ReferenceRequest,
) -> Result<FileLibraryDto, String> {
    // Conversation attachment is currently represented by a profile-scoped library reference.
    // The conversation id is intentionally not trusted as a filesystem path or identity.
    if request.conversation_id.trim().is_empty() {
        return Err("conversationId is required".into());
    }
    with_library(&state, |db, profile, root| {
        let source = std::path::PathBuf::from(&request.source_path);
        boru_core::file_library::validate_file_for_library(
            root,
            &source,
            &request.display_name,
            request.description.as_deref(),
        )
        .map_err(|e| format!("validation: {e:?}"))?;
        let bytes = std::fs::read(&source).map_err(|e| e.to_string())?;
        let hash = blake3::hash(&bytes).to_hex().to_string();
        let mime = mime_for(&source);
        db.put_file_object(
            &hash,
            bytes.len() as u64,
            &mime,
            &request.display_name,
            &bytes,
        )
        .map_err(|e| e.to_string())?;
        let row = boru_core::file_library::FileLibraryRow {
            id: hash.clone(),
            display_name: request.display_name,
            description: request.description,
            content_hash: hash,
            size_bytes: bytes.len() as u64,
            mime_type: mime,
            storage_mode: boru_core::file_library::StorageMode::Reference,
            source_path: Some(source.to_string_lossy().into_owned()),
        };
        db.put_file_library_row(profile, &row)
            .map_err(|e| e.to_string())?;
        db.get_file_library_row(profile, &row.id)
            .map_err(|e| e.to_string())?
            .map(Into::into)
            .ok_or_else(|| "library row not found after insert".into())
    })
}
