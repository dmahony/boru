#![allow(missing_docs)]
//! Validated metadata and managed-root authorization for local library files.
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum StorageMode { Import, Reference }
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FileLibraryRow {
    pub id: String, pub display_name: String, pub description: Option<String>,
    pub content_hash: String, pub size_bytes: u64, pub mime_type: String,
    pub storage_mode: StorageMode, pub source_path: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum FileValidationError { PathOutsideLibrary, PathTraversal, SymlinkEscape, UnsupportedMime, FileTooLarge, EmptyDisplayName, Io }

/// Confirm the path is a regular, supported file contained in `library_root`.
pub fn validate_file_for_library(library_root: &Path, source_path: &Path, display_name: &str, _description: Option<&str>) -> Result<(), FileValidationError> {
    if display_name.trim().is_empty() { return Err(FileValidationError::EmptyDisplayName); }
    if source_path.components().any(|component| matches!(component, std::path::Component::ParentDir)) { return Err(FileValidationError::PathTraversal); }
    let root = library_root.canonicalize().map_err(|_| FileValidationError::Io)?;
    let source = source_path.canonicalize().map_err(|_| FileValidationError::Io)?;
    if !source.starts_with(&root) { return Err(if path_has_symlink_between(library_root, source_path) { FileValidationError::SymlinkEscape } else { FileValidationError::PathOutsideLibrary }); }
    let metadata = std::fs::metadata(&source).map_err(|_| FileValidationError::Io)?;
    if !metadata.is_file() { return Err(FileValidationError::Io); }
    if metadata.len() > MAX_FILE_BYTES { return Err(FileValidationError::FileTooLarge); }
    let ext = source.extension().and_then(|x| x.to_str()).unwrap_or("").to_ascii_lowercase();
    if !matches!(ext.as_str(), "txt"|"md"|"pdf"|"png"|"jpg"|"jpeg"|"gif"|"webp"|"mp3"|"wav"|"ogg"|"mp4"|"webm"|"zip"|"json"|"csv"|"docx"|"xlsx"|"pptx") { return Err(FileValidationError::UnsupportedMime); }
    Ok(())
}
fn path_has_symlink_between(root: &Path, source: &Path) -> bool {
    let mut cursor = PathBuf::new();
    for component in source.components() { cursor.push(component); if cursor.starts_with(root) && std::fs::symlink_metadata(&cursor).map(|m| m.file_type().is_symlink()).unwrap_or(false) { return true; } }
    false
}
#[cfg(test)] mod tests {
    use super::*;
    #[test] fn rejects_outside_and_empty_name() {
        let d=tempfile::tempdir().unwrap(); let root=d.path().join("library"); std::fs::create_dir(&root).unwrap();
        let out=d.path().join("outside.txt"); std::fs::write(&out,b"x").unwrap();
        assert_eq!(validate_file_for_library(&root,&out,"x",None),Err(FileValidationError::PathOutsideLibrary));
        let inside=root.join("a.txt"); std::fs::write(&inside,b"x").unwrap();
        assert_eq!(validate_file_for_library(&root,&inside," ",None),Err(FileValidationError::EmptyDisplayName));
    }
    #[cfg(unix)] #[test] fn rejects_symlink_escape() {
        use std::os::unix::fs::symlink; let d=tempfile::tempdir().unwrap(); let root=d.path().join("library"); std::fs::create_dir(&root).unwrap();
        let out=d.path().join("outside.txt"); std::fs::write(&out,b"x").unwrap(); let link=root.join("escape.txt"); symlink(&out,&link).unwrap();
        assert_eq!(validate_file_for_library(&root,&link,"x",None),Err(FileValidationError::SymlinkEscape));
    }
}
