//! Safe materialization and verification of signed Tauri macOS app bundles.
//!
//! Callers must obtain the bytes through `StagedUpdate::download` and pass the
//! resulting `VerifiedCandidate` here. This module never replaces an existing
//! slot; it extracts into a private sibling directory and publishes a new slot
//! only after the complete archive and bundle layout have been validated.

use flate2::read::GzDecoder;
#[cfg(unix)]
use std::fs::File;
use std::{
    collections::HashSet,
    fs::{self, OpenOptions},
    io::{self, Cursor, Write},
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
use thiserror::Error;

use crate::update_activation::VerifiedCandidate;

const MAX_ARCHIVE_ENTRIES: usize = 200_000;
const MAX_UNPACKED_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const SLOT_MARKER: &str = ".bundle-digest";
const WINDOWS_ROOT: &str = "Boru";
const WINDOWS_EXECUTABLE: &str = "boru-desktop.exe";
const MAX_WINDOWS_FILE_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Debug, Error)]
pub enum BundleError {
    #[error("invalid update bundle: {0}")]
    InvalidArchive(String),
    #[error("invalid slot identifier")]
    InvalidSlot,
    #[error("refusing to overwrite an existing update slot")]
    SlotExists,
    #[error("slot marker does not match the verified update bundle")]
    DigestMismatch,
    #[error("bundle I/O: {0}")]
    Io(#[from] io::Error),
    #[error("bundle metadata: {0}")]
    Metadata(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MaterializedBundle {
    pub slot_dir: PathBuf,
    pub app_dir: PathBuf,
    pub executable: PathBuf,
    pub bundle_digest: String,
}

#[cfg(target_os = "linux")]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MaterializedAppImage {
    pub slot_dir: PathBuf,
    pub executable: PathBuf,
    pub bundle_digest: String,
}

#[cfg(target_os = "linux")]
pub fn materialize_linux_appimage(
    candidate: &VerifiedCandidate,
    data_dir: &Path,
) -> Result<MaterializedAppImage, BundleError> {
    let bundle = candidate.bytes();
    let digest = candidate.bundle_digest();
    if blake3::hash(bundle).to_hex().as_str() != digest {
        return Err(BundleError::DigestMismatch);
    }
    let mut archive = tar::Archive::new(GzDecoder::new(Cursor::new(bundle)));
    let mut entries = archive.entries()?;
    let mut entry = entries
        .next()
        .ok_or_else(|| BundleError::InvalidArchive("missing AppImage".into()))??;
    let path = entry.path()?.into_owned();
    let name = path
        .to_str()
        .ok_or_else(|| BundleError::InvalidArchive("invalid AppImage name".into()))?;
    if path.components().count() != 1
        || !name.ends_with(".AppImage")
        || !entry.header().entry_type().is_file()
        || entry.size() == 0
        || entry.size() > MAX_UNPACKED_BYTES
    {
        return Err(BundleError::InvalidArchive(
            "expected one regular top-level .AppImage".into(),
        ));
    }
    let mut bytes = Vec::with_capacity(entry.size() as usize);
    io::copy(&mut entry, &mut bytes)?;
    if bytes.len() as u64 != entry.size() || entries.next().transpose()?.is_some() {
        return Err(BundleError::InvalidArchive(
            "archive must contain exactly one entry".into(),
        ));
    }
    if bytes.get(..4) != Some(b"\x7fELF") {
        return Err(BundleError::InvalidArchive("AppImage is not ELF".into()));
    }
    let slots = data_dir.join("slots");
    ensure_private_directory(&slots)?;
    let slot = candidate.slot();
    validate_slot(slot)?;
    let final_slot = slots.join(slot);
    if fs::symlink_metadata(&final_slot).is_ok() {
        return Err(BundleError::SlotExists);
    }
    let staging = create_staging_directory(&slots)?;
    let _guard = RemoveDirectoryOnDrop(staging.clone());
    let output = staging.join(name);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&output)?;
    file.write_all(&bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(fs::Permissions::from_mode(0o755))?;
    }
    file.sync_all()?;
    let mut marker = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(staging.join(SLOT_MARKER))?;
    marker.write_all(format!("{}\n{}", digest, blake3::hash(&bytes).to_hex()).as_bytes())?;
    marker.sync_all()?;
    sync_directory(&staging)?;
    fs::rename(&staging, &final_slot)?;
    sync_directory(&slots)?;
    Ok(MaterializedAppImage {
        slot_dir: final_slot.clone(),
        executable: final_slot.join(name),
        bundle_digest: digest.to_owned(),
    })
}

#[cfg(target_os = "linux")]
pub fn verify_materialized_appimage_slot(
    data_dir: &Path,
    slot: &str,
    expected_digest: &str,
) -> Result<MaterializedAppImage, BundleError> {
    validate_slot(slot)?;
    let slot_dir = data_dir.join("slots").join(slot);
    require_real_directory(slot_dir.parent().unwrap())?;
    require_real_directory(&slot_dir)?;
    let mut found = None;
    for entry in fs::read_dir(&slot_dir)? {
        let entry = entry?;
        if entry.file_name() == SLOT_MARKER {
            continue;
        }
        if found.is_some()
            || !entry.file_name().to_string_lossy().ends_with(".AppImage")
            || !entry.file_type()?.is_file()
        {
            return Err(BundleError::InvalidArchive("unexpected slot entry".into()));
        }
        found = Some(entry.path());
    }
    let marker = fs::read_to_string(slot_dir.join(SLOT_MARKER))?;
    let mut marker_lines = marker.lines();
    if marker_lines.next() != Some(expected_digest) {
        return Err(BundleError::DigestMismatch);
    }
    let expected_file_digest = marker_lines.next().ok_or(BundleError::DigestMismatch)?;
    if marker_lines.next().is_some() {
        return Err(BundleError::DigestMismatch);
    }
    let executable = found.ok_or_else(|| BundleError::InvalidArchive("missing AppImage".into()))?;
    let contents = fs::read(&executable)?;
    if blake3::hash(&contents).to_hex().as_str() != expected_file_digest
        || contents.get(..4) != Some(b"\x7fELF")
    {
        return Err(BundleError::DigestMismatch);
    }
    Ok(MaterializedAppImage {
        slot_dir,
        executable,
        bundle_digest: expected_digest.to_owned(),
    })
}

/// Extract a verified candidate into a new versioned slot under `data_dir`.
pub fn materialize_verified_candidate(
    candidate: &VerifiedCandidate,
    data_dir: &Path,
    app_bundle_name: &str,
) -> Result<MaterializedBundle, BundleError> {
    materialize_bundle_bytes(
        candidate.bytes(),
        candidate.slot(),
        candidate.bundle_digest(),
        data_dir,
        app_bundle_name,
    )
}

/// Revalidate the durable slot before a launcher executes it.
pub fn verify_materialized_slot(
    data_dir: &Path,
    slot: &str,
    expected_digest: &str,
    app_bundle_name: &str,
) -> Result<MaterializedBundle, BundleError> {
    validate_slot(slot)?;
    validate_app_bundle_name(app_bundle_name)?;
    let slots_dir = data_dir.join("update-slots");
    require_real_directory(&slots_dir)?;
    let slot_dir = slots_dir.join(slot);
    require_real_directory(&slot_dir)?;

    let marker_path = slot_dir.join(SLOT_MARKER);
    let marker_metadata = fs::symlink_metadata(&marker_path)?;
    if !marker_metadata.file_type().is_file() || marker_metadata.file_type().is_symlink() {
        return Err(BundleError::InvalidArchive(
            "slot marker is not a regular file".into(),
        ));
    }
    let marker = fs::read_to_string(&marker_path)?;
    if marker.trim() != expected_digest {
        return Err(BundleError::DigestMismatch);
    }

    let app_dir = slot_dir.join(app_bundle_name);
    let executable = validate_app_bundle(&app_dir)?;
    let mut entries = fs::read_dir(&slot_dir)?;
    let mut seen_app = false;
    let mut seen_marker = false;
    while let Some(entry) = entries.next() {
        let entry = entry?;
        match entry.file_name().to_str() {
            Some(name) if name == app_bundle_name => seen_app = true,
            Some(name) if name == SLOT_MARKER => seen_marker = true,
            _ => return Err(BundleError::InvalidArchive("unexpected slot entry".into())),
        }
    }
    if !seen_app || !seen_marker {
        return Err(BundleError::InvalidArchive("slot is incomplete".into()));
    }

    Ok(MaterializedBundle {
        slot_dir,
        app_dir,
        executable,
        bundle_digest: expected_digest.to_owned(),
    })
}

fn materialize_bundle_bytes(
    bundle: &[u8],
    slot: &str,
    expected_digest: &str,
    data_dir: &Path,
    app_bundle_name: &str,
) -> Result<MaterializedBundle, BundleError> {
    validate_slot(slot)?;
    validate_app_bundle_name(app_bundle_name)?;
    if blake3::hash(bundle).to_hex().as_str() != expected_digest {
        return Err(BundleError::DigestMismatch);
    }

    let slots_dir = data_dir.join("update-slots");
    ensure_private_directory(&slots_dir)?;
    let final_slot = slots_dir.join(slot);
    if fs::symlink_metadata(&final_slot).is_ok() {
        return Err(BundleError::SlotExists);
    }

    validate_archive(bundle, app_bundle_name)?;
    let staging_dir = create_staging_directory(&slots_dir)?;
    let _staging_guard = RemoveDirectoryOnDrop(staging_dir.clone());
    let decoder = GzDecoder::new(Cursor::new(bundle));
    let mut archive = tar::Archive::new(decoder);
    for entry in archive.entries()? {
        let mut entry = entry?;
        let kind = entry.header().entry_type();
        if is_archive_metadata(kind) {
            continue;
        }
        entry.set_preserve_permissions(true);
        entry.set_mask(0o6022);
        if !entry.unpack_in(&staging_dir)? {
            return Err(BundleError::InvalidArchive(
                "archive entry escaped its staging directory".into(),
            ));
        }
    }

    let app_dir = staging_dir.join(app_bundle_name);
    validate_app_bundle(&app_dir)?;
    sync_tree(&staging_dir)?;

    // create_dir is exclusive: a pre-existing slot is never replaced.
    fs::create_dir(&final_slot).map_err(|error| {
        if error.kind() == io::ErrorKind::AlreadyExists {
            BundleError::SlotExists
        } else {
            BundleError::Io(error)
        }
    })?;
    set_private_directory(&final_slot)?;
    let final_app_dir = final_slot.join(app_bundle_name);
    if fs::symlink_metadata(&final_app_dir).is_ok() {
        return Err(BundleError::SlotExists);
    }
    fs::rename(&app_dir, &final_app_dir)?;
    let executable = validate_app_bundle(&final_app_dir)?;

    let marker_path = final_slot.join(SLOT_MARKER);
    let mut marker = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&marker_path)?;
    marker.write_all(expected_digest.as_bytes())?;
    marker.sync_all()?;
    drop(marker);
    sync_tree(&final_slot)?;
    sync_directory(&slots_dir)?;

    Ok(MaterializedBundle {
        slot_dir: final_slot,
        app_dir: final_app_dir,
        executable,
        bundle_digest: expected_digest.to_owned(),
    })
}

/// Materialize the signed portable Windows ZIP layout (`Boru/boru-desktop.exe`)
/// into a fresh immutable slot. Callers must pass only `VerifiedCandidate`.
#[cfg(target_os = "windows")]
pub fn materialize_windows_candidate(
    candidate: &VerifiedCandidate,
    data_dir: &Path,
) -> Result<MaterializedBundle, BundleError> {
    let bytes = candidate.bytes();
    if blake3::hash(bytes).to_hex().as_str() != candidate.bundle_digest() {
        return Err(BundleError::DigestMismatch);
    }
    materialize_windows_zip(bytes, candidate.slot(), data_dir)
}

/// ZIP validation is platform-independent so adversarial fixtures run on CI.
pub fn materialize_windows_zip(
    bytes: &[u8],
    slot: &str,
    data_dir: &Path,
) -> Result<MaterializedBundle, BundleError> {
    validate_slot(slot)?;
    let digest = blake3::hash(bytes).to_hex().to_string();
    let slots_dir = data_dir.join("update-slots");
    ensure_private_directory(&slots_dir)?;
    let final_slot = slots_dir.join(slot);
    if fs::symlink_metadata(&final_slot).is_ok() {
        return Err(BundleError::SlotExists);
    }
    let staging_dir = create_staging_directory(&slots_dir)?;
    let _guard = RemoveDirectoryOnDrop(staging_dir.clone());
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes))
        .map_err(|error| BundleError::InvalidArchive(error.to_string()))?;
    if archive.len() > MAX_ARCHIVE_ENTRIES {
        return Err(BundleError::InvalidArchive("too many ZIP entries".into()));
    }
    let mut paths = HashSet::new();
    let mut total = 0u64;
    let mut has_exe = false;
    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .map_err(|error| BundleError::InvalidArchive(error.to_string()))?;
        let raw = entry.name();
        if raw.contains('\\') || raw.starts_with('/') || raw.contains(':') {
            return Err(BundleError::InvalidArchive("unsafe ZIP path".into()));
        }
        let path = Path::new(raw);
        let components = validate_windows_zip_path(path)?;
        let folded = components
            .iter()
            .map(|part| part.to_lowercase())
            .collect::<Vec<_>>()
            .join("/");
        if !paths.insert(folded) {
            return Err(BundleError::InvalidArchive("duplicate ZIP path".into()));
        }
        total = total
            .checked_add(entry.size())
            .ok_or_else(|| BundleError::InvalidArchive("ZIP size overflow".into()))?;
        validate_windows_sizes(entry.size(), total)?;
        let out = components
            .iter()
            .fold(staging_dir.clone(), |path, part| path.join(part));
        if entry.is_dir() {
            fs::create_dir_all(&out)?;
            continue;
        }
        if components.len() == 2 && components[1].eq_ignore_ascii_case(WINDOWS_EXECUTABLE) {
            has_exe = true;
        }
        let parent = out
            .parent()
            .ok_or_else(|| BundleError::InvalidArchive("invalid ZIP path".into()))?;
        fs::create_dir_all(parent)?;
        let mut file = OpenOptions::new().write(true).create_new(true).open(&out)?;
        io::copy(&mut entry, &mut file)?;
        file.sync_all()?;
    }
    if !has_exe {
        return Err(BundleError::InvalidArchive(
            "portable ZIP is missing Boru executable".into(),
        ));
    }
    let marker = staging_dir.join(SLOT_MARKER);
    let mut marker_file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(marker)?;
    marker_file.write_all(digest.as_bytes())?;
    marker_file.sync_all()?;
    // Close the marker handle before renaming the directory: an open handle
    // inside the tree makes MoveFileEx fail with ERROR_ACCESS_DENIED on Windows.
    drop(marker_file);
    sync_tree(&staging_dir)?;
    fs::rename(&staging_dir, &final_slot).map_err(|error| {
        if error.kind() == io::ErrorKind::AlreadyExists {
            BundleError::SlotExists
        } else {
            BundleError::Io(error)
        }
    })?;
    Ok(MaterializedBundle {
        slot_dir: final_slot.clone(),
        app_dir: final_slot.join(WINDOWS_ROOT),
        executable: final_slot.join(WINDOWS_ROOT).join(WINDOWS_EXECUTABLE),
        bundle_digest: digest,
    })
}

fn validate_windows_sizes(entry: u64, total: u64) -> Result<(), BundleError> {
    if entry > MAX_WINDOWS_FILE_BYTES || total > MAX_UNPACKED_BYTES {
        Err(BundleError::InvalidArchive("ZIP exceeds size limit".into()))
    } else {
        Ok(())
    }
}

fn validate_windows_zip_path(path: &Path) -> Result<Vec<String>, BundleError> {
    let mut parts = Vec::new();
    for component in path.components() {
        let Component::Normal(value) = component else {
            return Err(BundleError::InvalidArchive("ZIP path traversal".into()));
        };
        let value = value
            .to_str()
            .ok_or_else(|| BundleError::InvalidArchive("non-UTF-8 ZIP path".into()))?;
        if value.is_empty() || value.len() > 255 || value.ends_with('.') || value.ends_with(' ') {
            return Err(BundleError::InvalidArchive(
                "invalid Windows path component".into(),
            ));
        }
        parts.push(value.to_owned());
    }
    if parts.first().map(|p| p.as_str()) != Some(WINDOWS_ROOT)
        || parts.len() > 64
        || path.as_os_str().len() > 4096
    {
        return Err(BundleError::InvalidArchive(
            "unexpected portable ZIP root or path length".into(),
        ));
    }
    if parts.iter().any(|part| {
        let stem = part.split('.').next().unwrap_or(part).to_ascii_uppercase();
        matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            || (stem.len() == 4
                && (stem.starts_with("COM") || stem.starts_with("LPT"))
                && stem.as_bytes()[3].is_ascii_digit())
    }) {
        return Err(BundleError::InvalidArchive(
            "reserved Windows path component".into(),
        ));
    }
    Ok(parts)
}

fn validate_archive(bundle: &[u8], app_bundle_name: &str) -> Result<(), BundleError> {
    let decoder = GzDecoder::new(Cursor::new(bundle));
    let mut archive = tar::Archive::new(decoder);
    let mut paths = HashSet::new();
    let mut entry_count = 0usize;
    let mut unpacked_bytes = 0u64;
    let mut has_root_directory = false;

    for entry in archive.entries()? {
        let entry = entry?;
        let kind = entry.header().entry_type();
        if is_archive_metadata(kind) {
            continue;
        }
        entry_count = entry_count
            .checked_add(1)
            .ok_or_else(|| BundleError::InvalidArchive("too many archive entries".into()))?;
        if entry_count > MAX_ARCHIVE_ENTRIES {
            return Err(BundleError::InvalidArchive(
                "archive contains too many entries".into(),
            ));
        }
        let path = entry.path()?.into_owned();
        let components = validate_entry_path(&path, app_bundle_name)?;
        if !paths.insert(path.clone()) {
            return Err(BundleError::InvalidArchive("duplicate archive path".into()));
        }
        if components.len() == 1 {
            if !kind.is_dir() {
                return Err(BundleError::InvalidArchive(
                    "app bundle root is not a directory".into(),
                ));
            }
            has_root_directory = true;
        }

        if kind.is_symlink() {
            let target = entry
                .link_name()?
                .ok_or_else(|| BundleError::InvalidArchive("symlink has no target".into()))?;
            validate_symlink_target(&path, &target)?;
        } else if kind.is_hard_link() {
            return Err(BundleError::InvalidArchive(
                "hard links are not accepted in update bundles".into(),
            ));
        } else if !kind.is_dir() && !kind.is_file() {
            return Err(BundleError::InvalidArchive(
                "unsupported special file in update bundle".into(),
            ));
        }

        unpacked_bytes = unpacked_bytes
            .checked_add(entry.size())
            .ok_or_else(|| BundleError::InvalidArchive("archive size overflow".into()))?;
        if unpacked_bytes > MAX_UNPACKED_BYTES {
            return Err(BundleError::InvalidArchive(
                "archive exceeds the unpacked-size limit".into(),
            ));
        }
    }

    if !has_root_directory {
        return Err(BundleError::InvalidArchive(
            "archive is missing its app bundle root".into(),
        ));
    }
    Ok(())
}

fn validate_entry_path(path: &Path, app_bundle_name: &str) -> Result<Vec<String>, BundleError> {
    if path.as_os_str().is_empty() || path.as_os_str().to_string_lossy().contains('\\') {
        return Err(BundleError::InvalidArchive("invalid archive path".into()));
    }
    let mut components = Vec::new();
    for component in path.components() {
        match component {
            Component::Normal(value) => {
                let value = value
                    .to_str()
                    .ok_or_else(|| BundleError::InvalidArchive("non-UTF-8 archive path".into()))?;
                if value.is_empty() || value.len() > 255 {
                    return Err(BundleError::InvalidArchive(
                        "invalid archive path component".into(),
                    ));
                }
                components.push(value.to_owned());
            }
            _ => {
                return Err(BundleError::InvalidArchive(
                    "archive path is absolute or traverses directories".into(),
                ))
            }
        }
    }
    if components.first().map(String::as_str) != Some(app_bundle_name) {
        return Err(BundleError::InvalidArchive(
            "archive must contain exactly the expected app bundle root".into(),
        ));
    }
    if components.len() > 64 || path.as_os_str().len() > 4096 {
        return Err(BundleError::InvalidArchive(
            "archive path is too long".into(),
        ));
    }
    Ok(components)
}

fn validate_symlink_target(link_path: &Path, target: &Path) -> Result<(), BundleError> {
    if target.as_os_str().is_empty()
        || target.is_absolute()
        || target.as_os_str().to_string_lossy().contains('\\')
    {
        return Err(BundleError::InvalidArchive(
            "symlink target is absolute or empty".into(),
        ));
    }
    let mut depth = link_path
        .parent()
        .ok_or_else(|| BundleError::InvalidArchive("symlink has no parent directory".into()))?
        .components()
        .count();
    for component in target.components() {
        match component {
            Component::Normal(_) => depth += 1,
            Component::CurDir => {}
            Component::ParentDir if depth > 1 => depth -= 1,
            Component::ParentDir => {
                return Err(BundleError::InvalidArchive(
                    "symlink target escapes the app bundle".into(),
                ))
            }
            Component::RootDir | Component::Prefix(_) => {
                return Err(BundleError::InvalidArchive(
                    "symlink target is absolute".into(),
                ))
            }
        }
    }
    Ok(())
}

fn is_archive_metadata(kind: tar::EntryType) -> bool {
    kind.is_pax_global_extensions()
        || kind.is_pax_local_extensions()
        || kind.is_gnu_longname()
        || kind.is_gnu_longlink()
}

fn validate_app_bundle_name(name: &str) -> Result<(), BundleError> {
    let mut components = Path::new(name).components();
    match (components.next(), components.next()) {
        (Some(Component::Normal(component)), None)
            if component == name && name.ends_with(".app") && !name.contains('\\') =>
        {
            Ok(())
        }
        _ => Err(BundleError::InvalidArchive(
            "invalid app bundle name".into(),
        )),
    }
}

fn validate_slot(slot: &str) -> Result<(), BundleError> {
    let valid = !slot.is_empty()
        && slot != "."
        && slot != ".."
        && !slot.ends_with('.')
        && slot
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b'+'));
    if valid {
        Ok(())
    } else {
        Err(BundleError::InvalidSlot)
    }
}

fn validate_app_bundle(app_dir: &Path) -> Result<PathBuf, BundleError> {
    let app_metadata = fs::symlink_metadata(app_dir)?;
    if !app_metadata.file_type().is_dir() || app_metadata.file_type().is_symlink() {
        return Err(BundleError::InvalidArchive(
            "app bundle root is not a real directory".into(),
        ));
    }
    let contents_dir = app_dir.join("Contents");
    require_real_directory(&contents_dir)?;
    let macos_dir = contents_dir.join("MacOS");
    require_real_directory(&macos_dir)?;
    let info_path = contents_dir.join("Info.plist");
    let info_metadata = fs::symlink_metadata(&info_path)?;
    if !info_metadata.file_type().is_file() || info_metadata.file_type().is_symlink() {
        return Err(BundleError::InvalidArchive(
            "Info.plist is not a regular file".into(),
        ));
    }
    let info = plist::Value::from_file(&info_path)
        .map_err(|error| BundleError::Metadata(error.to_string()))?;
    let executable_name = info
        .as_dictionary()
        .and_then(|dictionary| dictionary.get("CFBundleExecutable"))
        .and_then(plist::Value::as_string)
        .ok_or_else(|| {
            BundleError::InvalidArchive("Info.plist has no CFBundleExecutable".into())
        })?;
    let mut executable_components = Path::new(executable_name).components();
    if !matches!(
        (executable_components.next(), executable_components.next()),
        (Some(Component::Normal(component)), None) if component == executable_name
    ) {
        return Err(BundleError::InvalidArchive(
            "invalid CFBundleExecutable path".into(),
        ));
    }
    let executable = macos_dir.join(executable_name);
    let executable_metadata = fs::symlink_metadata(&executable)?;
    if !executable_metadata.file_type().is_file() || executable_metadata.file_type().is_symlink() {
        return Err(BundleError::InvalidArchive(
            "bundle executable is not a regular file".into(),
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if executable_metadata.permissions().mode() & 0o111 == 0 {
            return Err(BundleError::InvalidArchive(
                "bundle executable is not executable".into(),
            ));
        }
    }
    let canonical_app = fs::canonicalize(app_dir)?;
    let canonical_executable = fs::canonicalize(&executable)?;
    if !canonical_executable.starts_with(&canonical_app) {
        return Err(BundleError::InvalidArchive(
            "bundle executable escaped the app bundle".into(),
        ));
    }
    Ok(executable)
}

fn create_staging_directory(slots_dir: &Path) -> Result<PathBuf, BundleError> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    for _ in 0..32 {
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = slots_dir.join(format!(".staging-{}-{sequence}", std::process::id()));
        match fs::create_dir(&path) {
            Ok(()) => {
                set_private_directory(&path)?;
                return Ok(path);
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.into()),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "could not allocate a private staging directory",
    )
    .into())
}

fn require_real_directory(path: &Path) -> Result<(), BundleError> {
    let metadata = fs::symlink_metadata(path)?;
    if metadata.file_type().is_dir() && !metadata.file_type().is_symlink() {
        Ok(())
    } else {
        Err(BundleError::InvalidArchive(
            "expected a non-symlink directory".into(),
        ))
    }
}

fn ensure_private_directory(path: &Path) -> Result<(), BundleError> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_dir() && !metadata.file_type().is_symlink() => {
            set_private_directory(path)
        }
        Ok(_) => Err(BundleError::InvalidArchive(
            "expected a non-symlink directory".into(),
        )),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            fs::create_dir(path)?;
            set_private_directory(path)
        }
        Err(error) => Err(error.into()),
    }
}

fn set_private_directory(path: &Path) -> Result<(), BundleError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

fn sync_tree(path: &Path) -> Result<(), BundleError> {
    let metadata = fs::symlink_metadata(path)?;
    if metadata.file_type().is_symlink() {
        return Ok(());
    }
    if metadata.file_type().is_dir() {
        for entry in fs::read_dir(path)? {
            sync_tree(&entry?.path())?;
        }
        sync_directory(path)?;
    } else if metadata.file_type().is_file() {
        // FlushFileBuffers (sync_all) needs write access on Windows, so a
        // read-only handle fails with ERROR_ACCESS_DENIED. Open for writing.
        OpenOptions::new().write(true).open(path)?.sync_all()?;
    } else {
        return Err(BundleError::InvalidArchive(
            "unsupported file type in materialized bundle".into(),
        ));
    }
    Ok(())
}

#[cfg(unix)]
fn sync_directory(path: &Path) -> Result<(), BundleError> {
    File::open(path)?.sync_all()?;
    Ok(())
}

#[cfg(not(unix))]
fn sync_directory(_path: &Path) -> Result<(), BundleError> {
    Ok(())
}

struct RemoveDirectoryOnDrop(PathBuf);

impl Drop for RemoveDirectoryOnDrop {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use flate2::{write::GzEncoder, Compression};
    use tar::{Builder, EntryType, Header};

    fn windows_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        use zip::write::SimpleFileOptions;
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut writer = zip::ZipWriter::new(&mut cursor);
            for (name, bytes) in entries {
                writer
                    .start_file(*name, SimpleFileOptions::default())
                    .unwrap();
                writer.write_all(bytes).unwrap();
            }
            writer.finish().unwrap();
        }
        cursor.into_inner()
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn appimage_archive(entries: &[(&str, EntryType, &[u8])]) -> Vec<u8> {
        let mut archive = Builder::new(GzEncoder::new(Vec::new(), Compression::default()));
        for (name, kind, bytes) in entries {
            let mut header = Header::new_gnu();
            header.set_entry_type(*kind);
            header.set_size(bytes.len() as u64);
            header.set_mode(0o755);
            if *kind == EntryType::Symlink {
                header.set_size(0);
                header.set_link_name("../../escape").unwrap();
            }
            header.set_cksum();
            archive.append_data(&mut header, *name, *bytes).unwrap();
        }
        archive.into_inner().unwrap().finish().unwrap()
    }

    #[cfg(target_os = "linux")]
    fn appimage_traversal_archive() -> Vec<u8> {
        let mut archive = Builder::new(GzEncoder::new(Vec::new(), Compression::default()));
        let mut header = Header::new_gnu();
        header.set_entry_type(EntryType::Regular);
        header.set_size(4);
        header.set_mode(0o755);
        let path = b"../escape.AppImage";
        header.as_mut_bytes()[..100].fill(0);
        header.as_mut_bytes()[..path.len()].copy_from_slice(path);
        header.set_cksum();
        archive.append(&header, b"\x7fELF".as_slice()).unwrap();
        archive.into_inner().unwrap().finish().unwrap()
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_appimage_archive_materializes_and_verifies_exact_slot_digest() {
        let temp = tempfile::tempdir().unwrap();
        let bytes = appimage_archive(&[(
            "Boru_1.0_amd64.AppImage",
            EntryType::Regular,
            b"\x7fELFimage",
        )]);
        let candidate =
            crate::update_activation::VerifiedCandidate::test_candidate("linux-test", bytes);
        let digest = candidate.bundle_digest().to_owned();
        let staged = materialize_linux_appimage(&candidate, temp.path()).unwrap();
        let verified =
            verify_materialized_appimage_slot(temp.path(), "linux-test", &digest).unwrap();
        assert_eq!(staged, verified);
        assert!(verify_materialized_appimage_slot(
            temp.path(),
            "linux-test",
            "f".repeat(64).as_str()
        )
        .is_err());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_appimage_archive_rejects_traversal_links_extras_and_duplicates() {
        let temp = tempfile::tempdir().unwrap();
        let cases = [
            appimage_traversal_archive(),
            appimage_archive(&[("escape.AppImage", EntryType::Symlink, b"")]),
            appimage_archive(&[
                ("one.AppImage", EntryType::Regular, b"\x7fELF"),
                ("extra", EntryType::Regular, b"x"),
            ]),
            appimage_archive(&[
                ("same.AppImage", EntryType::Regular, b"\x7fELF"),
                ("same.AppImage", EntryType::Regular, b"\x7fELF"),
            ]),
        ];
        for (index, bytes) in cases.into_iter().enumerate() {
            let slot = format!("linux-reject-{index}");
            let candidate =
                crate::update_activation::VerifiedCandidate::test_candidate(&slot, bytes);
            assert!(materialize_linux_appimage(&candidate, temp.path()).is_err());
            assert!(!temp.path().join("slots").join(slot).exists());
        }
    }

    #[test]
    fn windows_zip_materializes_fresh_slot_and_refuses_overwrite() {
        let temp = tempfile::tempdir().unwrap();
        let zip = windows_zip(&[
            ("Boru/boru-desktop.exe", b"exe"),
            ("Boru/resources.dat", b"r"),
        ]);
        let bundle = materialize_windows_zip(&zip, "win-slot-a", temp.path()).unwrap();
        assert_eq!(fs::read(bundle.executable).unwrap(), b"exe");
        assert!(matches!(
            materialize_windows_zip(&zip, "win-slot-a", temp.path()),
            Err(BundleError::SlotExists)
        ));
    }

    #[test]
    fn windows_zip_rejects_wrong_root_traversal_and_duplicate_entries() {
        let temp = tempfile::tempdir().unwrap();
        for (name, slot) in [
            ("Other/app.exe", "wrong-root"),
            ("Boru/../escape", "traversal"),
        ] {
            let zip = windows_zip(&[(name, b"x")]);
            assert!(materialize_windows_zip(&zip, slot, temp.path()).is_err());
        }
        let duplicate = windows_zip(&[
            ("Boru/boru-desktop.exe", b"one"),
            ("Boru/BORU-DESKTOP.EXE", b"two"),
        ]);
        assert!(materialize_windows_zip(&duplicate, "duplicate", temp.path()).is_err());
    }

    #[test]
    fn windows_zip_rejects_declared_oversized_entry() {
        assert!(validate_windows_sizes(MAX_WINDOWS_FILE_BYTES + 1, 1).is_err());
        assert!(validate_windows_sizes(1, MAX_UNPACKED_BYTES + 1).is_err());
    }

    fn append_directory(archive: &mut Builder<GzEncoder<Vec<u8>>>, path: &str) {
        let mut header = Header::new_gnu();
        header.set_entry_type(EntryType::Directory);
        header.set_size(0);
        header.set_mode(0o755);
        header.set_cksum();
        archive.append_data(&mut header, path, io::empty()).unwrap();
    }

    fn append_file(archive: &mut Builder<GzEncoder<Vec<u8>>>, path: &str, bytes: &[u8], mode: u32) {
        let mut header = Header::new_gnu();
        header.set_entry_type(EntryType::Regular);
        header.set_size(bytes.len() as u64);
        header.set_mode(mode);
        header.set_cksum();
        archive.append_data(&mut header, path, bytes).unwrap();
    }

    fn valid_archive() -> Vec<u8> {
        let encoder = GzEncoder::new(Vec::new(), Compression::default());
        let mut archive = Builder::new(encoder);
        append_directory(&mut archive, "Boru.app");
        append_directory(&mut archive, "Boru.app/Contents");
        append_directory(&mut archive, "Boru.app/Contents/MacOS");
        append_file(
            &mut archive,
            "Boru.app/Contents/Info.plist",
            br#"<?xml version="1.0" encoding="UTF-8"?><!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd"><plist version="1.0"><dict><key>CFBundleExecutable</key><string>boru-desktop</string></dict></plist>"#,
            0o644,
        );
        append_file(
            &mut archive,
            "Boru.app/Contents/MacOS/boru-desktop",
            b"candidate",
            0o755,
        );
        archive.into_inner().unwrap().finish().unwrap()
    }

    fn traversal_archive() -> Vec<u8> {
        let encoder = GzEncoder::new(Vec::new(), Compression::default());
        let mut archive = Builder::new(encoder);
        append_directory(&mut archive, "Boru.app");
        let mut header = Header::new_gnu();
        header.set_entry_type(EntryType::Regular);
        header.set_size(7);
        header.set_mode(0o644);
        let path = b"Boru.app/Contents/../../outside";
        let raw = header.as_mut_bytes();
        raw[..100].fill(0);
        raw[..path.len()].copy_from_slice(path);
        header.set_cksum();
        archive.append(&header, b"payload".as_slice()).unwrap();
        archive.into_inner().unwrap().finish().unwrap()
    }

    fn archive_with_path(path: &str) -> Vec<u8> {
        let encoder = GzEncoder::new(Vec::new(), Compression::default());
        let mut archive = Builder::new(encoder);
        append_directory(&mut archive, "Boru.app");
        append_file(&mut archive, path, b"payload", 0o644);
        archive.into_inner().unwrap().finish().unwrap()
    }

    #[test]
    fn materializes_a_complete_bundle_and_reopens_it_without_overwriting() {
        let temp = tempfile::tempdir().unwrap();
        let bytes = valid_archive();
        let digest = blake3::hash(&bytes).to_hex().to_string();
        let materialized =
            materialize_bundle_bytes(&bytes, "slot-a1b2", &digest, temp.path(), "Boru.app")
                .unwrap();
        assert!(materialized.executable.is_file());
        assert_eq!(materialized.bundle_digest, digest);
        let reopened =
            verify_materialized_slot(temp.path(), "slot-a1b2", &digest, "Boru.app").unwrap();
        assert_eq!(reopened.executable, materialized.executable);
        assert!(matches!(
            materialize_bundle_bytes(&bytes, "slot-a1b2", &digest, temp.path(), "Boru.app"),
            Err(BundleError::SlotExists)
        ));
        assert!(
            verify_materialized_slot(temp.path(), "slot-a1b2", &"0".repeat(64), "Boru.app")
                .is_err()
        );
    }

    #[test]
    fn rejects_traversal_and_unexpected_roots_before_creating_a_slot() {
        let temp = tempfile::tempdir().unwrap();
        let traversal = traversal_archive();
        let traversal_digest = blake3::hash(&traversal).to_hex().to_string();
        assert!(materialize_bundle_bytes(
            &traversal,
            "slot-traversal",
            &traversal_digest,
            temp.path(),
            "Boru.app"
        )
        .is_err());
        let unexpected = archive_with_path("Other.app/Contents/MacOS/other");
        let unexpected_digest = blake3::hash(&unexpected).to_hex().to_string();
        assert!(materialize_bundle_bytes(
            &unexpected,
            "slot-unexpected",
            &unexpected_digest,
            temp.path(),
            "Boru.app"
        )
        .is_err());
        assert!(!temp.path().join("update-slots/slot-traversal").exists());
        assert!(!temp.path().join("update-slots/slot-unexpected").exists());
    }

    #[test]
    fn rejects_unsafe_links_and_special_entries() {
        let encoder = GzEncoder::new(Vec::new(), Compression::default());
        let mut archive = Builder::new(encoder);
        append_directory(&mut archive, "Boru.app");
        let mut link = Header::new_gnu();
        link.set_entry_type(EntryType::Symlink);
        link.set_size(0);
        link.set_mode(0o777);
        link.set_link_name("../../../outside").unwrap();
        link.set_cksum();
        archive
            .append_data(
                &mut link,
                "Boru.app/Contents/Frameworks/Escape",
                io::empty(),
            )
            .unwrap();
        let bytes = archive.into_inner().unwrap().finish().unwrap();
        let digest = blake3::hash(&bytes).to_hex().to_string();
        let temp = tempfile::tempdir().unwrap();
        assert!(
            materialize_bundle_bytes(&bytes, "slot-link", &digest, temp.path(), "Boru.app")
                .is_err()
        );
        assert!(!temp.path().join("update-slots/slot-link").exists());
    }

    #[test]
    fn refuses_an_existing_slot_without_changing_its_contents() {
        let temp = tempfile::tempdir().unwrap();
        let existing = temp.path().join("update-slots/slot-existing");
        fs::create_dir_all(&existing).unwrap();
        fs::write(existing.join("keep"), b"known-good").unwrap();
        let bytes = valid_archive();
        let digest = blake3::hash(&bytes).to_hex().to_string();
        assert!(matches!(
            materialize_bundle_bytes(&bytes, "slot-existing", &digest, temp.path(), "Boru.app"),
            Err(BundleError::SlotExists)
        ));
        assert_eq!(fs::read(existing.join("keep")).unwrap(), b"known-good");
    }
}
