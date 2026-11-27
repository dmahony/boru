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
    InvalidPath { reason: String },
    Message { message: String },
}
impl From<String> for FileLibraryError {
    fn from(message: String) -> Self { Self::Message { message } }
}
impl From<&str> for FileLibraryError {
    fn from(message: &str) -> Self { Self::Message { message: message.to_owned() } }
}

fn validated_relative_path(raw: &str) -> Result<std::path::PathBuf, FileLibraryError> {
    use std::path::Component;
    let path = std::path::Path::new(raw);
    if path.as_os_str().is_empty() || path.is_absolute() || path.components().any(|c| matches!(c, Component::ParentDir | Component::RootDir | Component::Prefix(_))) {
        return Err(FileLibraryError::InvalidPath { reason: "path must be a non-empty relative path without parent traversal".into() });
    }
    Ok(path.to_path_buf())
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
    pub library_id: String,
    pub conversation_id: String,
}

fn with_library<T>(
    state: &State<'_, crate::AppState>,
    f: impl FnOnce(&boru_core::storage::Storage, &str, &std::path::Path, &crate::DesktopRuntime) -> Result<T, String>,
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
    f(runtime.storage().as_ref(), &profile, &root, runtime)
}
#[cfg(test)]
mod import_path_tests {
    use super::*;

    #[test]
    fn rejects_untrusted_absolute_and_traversal_paths() {
        assert!(matches!(validated_relative_path("../outside.txt"), Err(FileLibraryError::InvalidPath { .. })));
        assert!(matches!(validated_relative_path("/tmp/outside.txt"), Err(FileLibraryError::InvalidPath { .. })));
        assert!(matches!(validated_relative_path(""), Err(FileLibraryError::InvalidPath { .. })));
        assert!(validated_relative_path("incoming/file.txt").is_ok());
    }
}

#[tauri::command]
pub fn file_library_catalogue(
    state: State<'_, crate::AppState>,
    request: ListRequest,
) -> Result<Vec<FileLibraryDto>, FileLibraryError> {
    with_library(&state, |db, profile, _, _| {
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
    with_library(&state, |db, profile, _, _| {
        db.get_file_library_row(profile, &id)
            .map(|r| r.map(Into::into))
            .map_err(|e| e.to_string())
    })
}
#[tauri::command]
pub fn file_library_import(
    state: State<'_, crate::AppState>,
    request: ImportRequest,
) -> Result<FileLibraryDto, FileLibraryError> {
    with_library(&state, |db, profile, root, _| {
        let relative = validated_relative_path(&request.source_path).map_err(|e| format!("{e:?}"))?;
        let data = state.data_dir.lock().map_err(|_| "data directory lock poisoned")?.clone().ok_or("application data directory unavailable")?;
        let source = data.join(relative);
        let source_root = source.parent().ok_or("source has no parent directory")?;
        boru_core::file_library::validate_file_for_library(source_root, &source, &request.display_name, request.description.as_deref())
            .map_err(|e| format!("validation:{}", serde_json::to_string(&e).unwrap_or_else(|_| "null".into())))?;
        let source = source.canonicalize().map_err(|e| e.to_string())?;
        let root = root.canonicalize().map_err(|e| e.to_string())?;
        let bytes = std::fs::read(&source).map_err(|e| e.to_string())?;
        let hash = blake3::hash(&bytes).to_hex().to_string();
        let mime = mime_for(&source);
        let destination = root.join(&hash);
        if let Ok(existing) = destination.canonicalize() {
            if !existing.starts_with(&root) { return Err("managed file path escapes library root".into()); }
        } else {
            let temp = root.join(format!(".{hash}.import.tmp"));
            std::fs::write(&temp, &bytes).map_err(|e| e.to_string())?;
            let actual = blake3::hash(&std::fs::read(&temp).map_err(|e| e.to_string())?).to_hex().to_string();
            if actual != hash { let _ = std::fs::remove_file(&temp); return Err("copied file hash verification failed".into()); }
            if let Err(e) = std::fs::rename(&temp, &destination) {
                let _ = std::fs::remove_file(&temp);
                if !destination.is_file() { return Err(e.to_string()); }
            }
        }
        db.put_file_object(&hash, bytes.len() as u64, &mime, &request.display_name, &bytes).map_err(|e| e.to_string())?;
        let row = boru_core::file_library::FileLibraryRow {
            id: hash.clone(), display_name: request.display_name, description: request.description,
            content_hash: hash.clone(), size_bytes: bytes.len() as u64, mime_type: mime,
            storage_mode: boru_core::file_library::StorageMode::Import, source_path: Some(hash.clone()),
        };
        db.put_file_library_row(profile, &row).map_err(|e| e.to_string())?;
        db.get_file_library_row(profile, &row.id).map_err(|e| e.to_string())?
            .map(Into::into).ok_or_else(|| "library row not found after insert".into())
    }).map_err(|e| {
        if let Some(reason) = e.strip_prefix("validation:") {
            match serde_json::from_str::<boru_core::file_library::FileValidationError>(&format!("\"{reason}\"")) {
                Ok(reason) => FileLibraryError::Validation { reason },
                Err(_) => FileLibraryError::Message { message: e },
            }
        } else { FileLibraryError::Message { message: e } }
    })
}
#[tauri::command]
pub fn file_library_reference(
    state: State<'_, crate::AppState>,
    request: ReferenceRequest,
) -> Result<FileLibraryDto, FileLibraryError> {
    let topic = request.conversation_id.parse::<boru_core::proto::TopicId>()
        .map_err(|_| FileLibraryError::Message { message: "conversationId must be a topic identifier".into() })?;
    let canonical_topic = topic.to_string();
    with_library(&state, |db, profile, _, runtime| {
        if !runtime.get_app_snapshot().rooms.iter().any(|room| room.id == canonical_topic) {
            return Err(format!("conversation not found: {canonical_topic}"));
        }
        let row = db.get_file_library_row(profile, &request.library_id).map_err(|e| e.to_string())?
            .ok_or_else(|| format!("library row not found: {}", request.library_id))?;
        if !db.attach_file_library_row(profile, &request.library_id, &canonical_topic).map_err(|e| e.to_string())? {
            return Err(format!("library row not found: {}", request.library_id));
        }
        Ok(row.into())
    }).map_err(|message| FileLibraryError::Message { message })
}
