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

/// Shared-file permissions are unsigned local SQLite policy rows, not signed claims.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalPermissionDto {
    pub provenance: &'static str,
    pub content_hash: String,
    pub grantor_user_id: String,
    pub grantee_user_id: String,
    pub permission: String,
    pub created_at_ms: u64,
    pub expires_at_ms: Option<u64>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PermissionRequest {
    pub content_hash: String,
    pub grantee_user_id: String,
    pub permission: String,
    pub expires_at_ms: Option<u64>,
}

fn validate_permission_request(r: &PermissionRequest) -> Result<(), FileLibraryError> {
    if r.content_hash.len() != 64 || !r.content_hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(FileLibraryError::Message { message: "contentHash must be a 32-byte hex hash".into() });
    }
    if r.grantee_user_id.trim().is_empty() || r.grantee_user_id.len() > 128 {
        return Err(FileLibraryError::Message { message: "invalid grantee user id".into() });
    }
    if !matches!(r.permission.as_str(), "read" | "download" | "deny") {
        return Err(FileLibraryError::Message { message: "unsupported permission".into() });
    }
    Ok(())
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

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedOfferDto {
    pub content_hash: String,
    pub profile_user_id: String,
    pub metadata_id: String,
    pub display_filename: String,
    pub description: Option<String>,
    pub offered: bool,
    pub created_at_ms: u64,
    pub updated_at_ms: u64,
    pub version: u64,
}
impl From<boru_core::storage::SharedFileRow> for SharedOfferDto {
    fn from(r: boru_core::storage::SharedFileRow) -> Self { Self {
        content_hash: r.content_hash, profile_user_id: r.profile_user_id, metadata_id: r.metadata_id,
        display_filename: r.display_filename, description: r.description, offered: r.offered,
        created_at_ms: r.created_at_ms, updated_at_ms: r.updated_at_ms, version: r.version,
    } }
}

#[tauri::command]
pub fn file_library_shared_offers(state: State<'_, crate::AppState>) -> Result<Vec<SharedOfferDto>, String> {
    with_library(&state, |db, profile, _, _| db.list_shared_files(profile, false).map(|rows| rows.into_iter().map(Into::into).collect()).map_err(|e| e.to_string()))
}

#[tauri::command]
pub fn file_library_local_permissions(state: State<'_, crate::AppState>) -> Result<Vec<LocalPermissionDto>, String> {
    with_library(&state, |db, profile, _, _| db.list_permissions_for_grantor(profile).map(|rows| rows.into_iter().map(|p| LocalPermissionDto {
        provenance: "unsignedLocalPolicy", content_hash: p.content_hash, grantor_user_id: p.grantor_user_id,
        grantee_user_id: p.grantee_user_id, permission: p.permission, created_at_ms: p.created_at_ms,
        expires_at_ms: p.expires_at_ms,
    }).collect()).map_err(|e| e.to_string()))
}

#[tauri::command]
pub fn file_library_grant_permission(state: State<'_, crate::AppState>, request: PermissionRequest) -> Result<(), FileLibraryError> {
    validate_permission_request(&request)?;
    with_library(&state, |db, profile, _, _| {
        if db.get_shared_file(profile, &request.content_hash).map_err(|e| e.to_string())?.is_none() {
            return Err("shared file not found for current profile".into());
        }
        db.grant_permission(&request.content_hash, profile, &request.grantee_user_id, &request.permission, request.expires_at_ms).map_err(|e| e.to_string())
    }).map_err(Into::into)
}

#[tauri::command]
pub fn file_library_revoke_permission(state: State<'_, crate::AppState>, request: PermissionRequest) -> Result<bool, FileLibraryError> {
    validate_permission_request(&request)?;
    with_library(&state, |db, profile, _, _| db.revoke_permission(&request.content_hash, profile, &request.grantee_user_id, &request.permission).map_err(|e| e.to_string())).map_err(Into::into)
}

#[tauri::command]
pub fn file_library_unshare(state: State<'_, crate::AppState>, content_hash: String) -> Result<bool, FileLibraryError> {
    if content_hash.len() != 64 || !content_hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(FileLibraryError::Message { message: "contentHash must be a 32-byte hex hash".into() });
    }
    with_library(&state, |db, profile, _, _| {
        let existed = db.get_shared_file(profile, &content_hash).map_err(|e| e.to_string())?.is_some();
        if existed { db.set_shared_file_offered(&content_hash, profile, false).map_err(|e| e.to_string())?; }
        Ok(existed)
    }).map_err(Into::into)
}

#[cfg(test)]
mod contract_validation_tests {
    use super::*;
    #[test]
    fn permissions_have_explicit_local_unsigned_provenance() {
        let dto = LocalPermissionDto { provenance: "unsignedLocalPolicy", content_hash: "a".repeat(64), grantor_user_id: "owner".into(), grantee_user_id: "peer".into(), permission: "read".into(), created_at_ms: 1, expires_at_ms: None };
        let json = serde_json::to_value(dto).unwrap();
        assert_eq!(json["provenance"], "unsignedLocalPolicy");
    }
    #[test]
    fn permission_requests_reject_invalid_hash_identity_and_capability() {
        let request = |hash: &str, peer: &str, permission: &str| PermissionRequest { content_hash: hash.into(), grantee_user_id: peer.into(), permission: permission.into(), expires_at_ms: None };
        assert!(validate_permission_request(&request(&"g".repeat(64), "peer", "read")).is_err());
        assert!(validate_permission_request(&request(&"a".repeat(64), "", "read")).is_err());
        assert!(validate_permission_request(&request(&"a".repeat(64), "peer", "execute")).is_err());
        assert!(validate_permission_request(&request(&"a".repeat(64), "peer", "read")).is_ok());
    }
}
