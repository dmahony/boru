#![allow(missing_docs)]
//! Validated metadata and managed-root authorization for local library files.
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum StorageMode {
    Import,
    Reference,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FileLibraryRow {
    pub id: String,
    pub display_name: String,
    pub description: Option<String>,
    pub content_hash: String,
    pub size_bytes: u64,
    pub mime_type: String,
    pub storage_mode: StorageMode,
    pub source_path: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum FileValidationError {
    PathOutsideLibrary,
    PathTraversal,
    SymlinkEscape,
    UnsupportedMime,
    FileTooLarge,
    EmptyDisplayName,
    Io,
}

/// Confirm the path is a regular, supported file contained in `library_root`.
pub fn validate_file_for_library(
    library_root: &Path,
    source_path: &Path,
    display_name: &str,
    _description: Option<&str>,
) -> Result<(), FileValidationError> {
    if display_name.trim().is_empty() {
        return Err(FileValidationError::EmptyDisplayName);
    }
    if source_path
        .components()
        .any(|component| matches!(component, std::path::Component::ParentDir))
    {
        return Err(FileValidationError::PathTraversal);
    }
    let root = library_root
        .canonicalize()
        .map_err(|_| FileValidationError::Io)?;
    let source = source_path
        .canonicalize()
        .map_err(|_| FileValidationError::Io)?;
    if !source.starts_with(&root) {
        return Err(if path_has_symlink_between(library_root, source_path) {
            FileValidationError::SymlinkEscape
        } else {
            FileValidationError::PathOutsideLibrary
        });
    }
    let metadata = std::fs::metadata(&source).map_err(|_| FileValidationError::Io)?;
    if !metadata.is_file() {
        return Err(FileValidationError::Io);
    }
    if metadata.len() > MAX_FILE_BYTES {
        return Err(FileValidationError::FileTooLarge);
    }
    let ext = source
        .extension()
        .and_then(|x| x.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !matches!(
        ext.as_str(),
        "txt"
            | "md"
            | "pdf"
            | "png"
            | "jpg"
            | "jpeg"
            | "gif"
            | "webp"
            | "mp3"
            | "wav"
            | "ogg"
            | "mp4"
            | "webm"
            | "zip"
            | "json"
            | "csv"
            | "docx"
            | "xlsx"
            | "pptx"
    ) {
        return Err(FileValidationError::UnsupportedMime);
    }
    Ok(())
}
fn path_has_symlink_between(root: &Path, source: &Path) -> bool {
    let mut cursor = PathBuf::new();
    for component in source.components() {
        cursor.push(component);
        if cursor.starts_with(root)
            && std::fs::symlink_metadata(&cursor)
                .map(|m| m.file_type().is_symlink())
                .unwrap_or(false)
        {
            return true;
        }
    }
    false
}
#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("library");
        std::fs::create_dir(&root).unwrap();
        (dir, root)
    }
    #[test]
    fn rejects_each_validation_category() {
        let (dir, root) = fixture();
        let outside = dir.path().join("outside.txt");
        std::fs::write(&outside, b"x").unwrap();
        assert_eq!(
            validate_file_for_library(&root, &outside, "ok", None),
            Err(FileValidationError::PathOutsideLibrary)
        );
        let traversal = root.join("..").join("outside.txt");
        assert_eq!(
            validate_file_for_library(&root, &traversal, "ok", None),
            Err(FileValidationError::PathTraversal)
        );
        let unsupported = root.join("bad.exe");
        std::fs::write(&unsupported, b"x").unwrap();
        assert_eq!(
            validate_file_for_library(&root, &unsupported, "ok", None),
            Err(FileValidationError::UnsupportedMime)
        );
        let huge = root.join("huge.txt");
        std::fs::File::create(&huge)
            .unwrap()
            .set_len(MAX_FILE_BYTES + 1)
            .unwrap();
        assert_eq!(
            validate_file_for_library(&root, &huge, "ok", None),
            Err(FileValidationError::FileTooLarge)
        );
        let okay = root.join("okay.txt");
        std::fs::write(&okay, b"x").unwrap();
        assert_eq!(
            validate_file_for_library(&root, &okay, " ", None),
            Err(FileValidationError::EmptyDisplayName)
        );
    }
    #[cfg(unix)]
    #[test]
    fn rejects_symlink_escape() {
        use std::os::unix::fs::symlink;
        let (dir, root) = fixture();
        let out = dir.path().join("outside.txt");
        std::fs::write(&out, b"x").unwrap();
        let link = root.join("escape.txt");
        symlink(&out, &link).unwrap();
        assert_eq!(
            validate_file_for_library(&root, &link, "x", None),
            Err(FileValidationError::SymlinkEscape)
        );
    }

    #[test]
    fn copy_and_reference_rows_preserve_content_hash_and_storage_semantics() {
        let storage = crate::storage::Storage::memory().unwrap();
        let profile = "profile";
        let bytes = b"content addressed bytes";
        let hash = blake3::hash(bytes).to_hex().to_string();
        storage.put_file_object(&hash, bytes.len() as u64, "text/plain", "item.txt", bytes).unwrap();
        let imported = FileLibraryRow {
            id: "copy".into(), display_name: "copy".into(), description: None,
            content_hash: hash.clone(), size_bytes: bytes.len() as u64, mime_type: "text/plain".into(),
            storage_mode: StorageMode::Import, source_path: Some(hash.clone()),
        };
        let referenced_bytes = b"referenced content";
        let referenced_hash = blake3::hash(referenced_bytes).to_hex().to_string();
        storage.put_file_object(&referenced_hash, referenced_bytes.len() as u64, "text/plain", "original.txt", referenced_bytes).unwrap();
        let referenced = FileLibraryRow {
            id: "reference".into(), display_name: "reference".into(),
            content_hash: referenced_hash.clone(), size_bytes: referenced_bytes.len() as u64,
            storage_mode: StorageMode::Reference, source_path: Some("incoming/original.txt".into()),
            ..imported.clone()
        };
        storage.put_file_library_row(profile, &imported).unwrap();
        storage.put_file_library_row(profile, &referenced).unwrap();
        let rows = storage.file_library_rows(profile, None).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].content_hash, hash);
        assert_eq!(rows[0].storage_mode, StorageMode::Import);
        assert_eq!(rows[0].source_path.as_deref(), Some(rows[0].content_hash.as_str()));
        assert_eq!(rows[1].content_hash, referenced_hash);
        assert_eq!(rows[1].storage_mode, StorageMode::Reference);
        assert_eq!(rows[1].source_path.as_deref(), Some("incoming/original.txt"));
        assert_eq!(blake3::hash(referenced_bytes).to_hex().as_str(), rows[1].content_hash);
    }

    #[test]
    fn duplicate_content_import_is_idempotent_and_delete_removes_listing() {
        let storage = crate::storage::Storage::memory().unwrap();
        let profile = "profile";
        let bytes = b"same content";
        let hash = blake3::hash(bytes).to_hex().to_string();
        storage
            .put_file_object(&hash, bytes.len() as u64, "text/plain", "same.txt", bytes)
            .unwrap();
        let row = FileLibraryRow {
            id: "first-id".into(),
            display_name: "first".into(),
            description: None,
            content_hash: hash.clone(),
            size_bytes: bytes.len() as u64,
            mime_type: "text/plain".into(),
            storage_mode: StorageMode::Import,
            source_path: None,
        };
        storage.put_file_library_row(profile, &row).unwrap();
        let duplicate = FileLibraryRow {
            id: "other-id".into(),
            display_name: "second".into(),
            ..row.clone()
        };
        storage.put_file_library_row(profile, &duplicate).unwrap();
        let rows = storage.file_library_rows(profile, None).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, "first-id");
        assert!(storage
            .delete_file_library_row(profile, "first-id")
            .unwrap());
        assert!(storage.file_library_rows(profile, None).unwrap().is_empty());
    }
}
