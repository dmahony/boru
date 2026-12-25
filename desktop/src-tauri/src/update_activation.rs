//! Durable, platform-neutral activation journal for versioned application slots.
//!
//! Launchers should call `begin` only after `StagedUpdate::download` has
//! completed its signature and integrity checks. The candidate must acknowledge
//! health with `confirm_health` after startup. Until then every recovery path
//! selects the prior slot; installer success is not an acknowledgement.
use serde::{Deserialize, Serialize};
#[cfg(windows)]
use std::os::windows::ffi::OsStrExt;
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
use thiserror::Error;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivationState {
    pub known_good: String,
    /// Bundle digest independently recorded by the durable activation journal.
    /// `None` is valid only for the bootstrap `installed` slot.
    #[serde(default)]
    pub known_good_bundle_digest: Option<String>,
    #[serde(default)]
    pub previous_known_good: Option<String>,
    #[serde(default)]
    pub previous_known_good_bundle_digest: Option<String>,
    pub candidate: Option<HealthChallenge>,
    pub phase: Phase,
    pub generation: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Confirmed,
    PendingHealth,
    RolledBack,
}

/// Opaque identity that a launcher passes to the started candidate and requires
/// back in its health acknowledgement. The generation prevents stale replies
/// from an earlier activation from confirming a later candidate in the same
/// slot; the digest and version bind the reply to the verified update bundle.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HealthChallenge {
    slot: String,
    version: String,
    bundle_digest: String,
    generation: u64,
}

impl HealthChallenge {
    pub fn slot(&self) -> &str {
        &self.slot
    }

    pub fn version(&self) -> &str {
        &self.version
    }

    pub fn bundle_digest(&self) -> &str {
        &self.bundle_digest
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }
}

#[derive(Debug, Error)]
pub enum ActivationError {
    #[error("invalid slot identifier")]
    InvalidSlot,
    #[error("a candidate is already awaiting health confirmation")]
    Pending,
    #[error("no candidate is awaiting health confirmation")]
    NoPending,
    #[error("candidate does not match pending activation")]
    CandidateMismatch,
    #[error("activation generation is exhausted")]
    GenerationExhausted,
    #[error("activation journal state is inconsistent or invalid")]
    InvalidState,
    #[error("activation state I/O: {0}")]
    Io(#[from] io::Error),
    #[error("activation state format: {0}")]
    Json(#[from] serde_json::Error),
}

/// A journal backed by an atomically replaced JSON file. The file is launcher
/// state only; it does not alter application or user-data formats.
/// Proof-bearing handoff from the staging verifier. The constructor consumes
/// `StagedUpdate`, whose fields are private and whose creation verifies bytes.
pub struct VerifiedCandidate {
    slot: String,
    version: String,
    bundle_digest: String,
    bytes: Vec<u8>,
}
impl VerifiedCandidate {
    #[cfg(test)]
    pub(crate) fn test_candidate(slot: &str, bytes: Vec<u8>) -> Self {
        Self {
            slot: slot.to_owned(),
            version: "test".to_owned(),
            bundle_digest: blake3::hash(&bytes).to_hex().to_string(),
            bytes,
        }
    }

    pub fn slot(&self) -> &str {
        &self.slot
    }
    pub fn version(&self) -> &str {
        &self.version
    }
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
    pub fn bundle_digest(&self) -> &str {
        &self.bundle_digest
    }
    pub fn from_staged(
        slot: impl Into<String>,
        staged: crate::update_stage::StagedUpdate,
    ) -> Result<Self, ActivationError> {
        let slot = slot.into();
        validate_slot(&slot)?;
        let (update, bytes) = staged.into_parts();
        if bytes.is_empty() {
            return Err(ActivationError::InvalidSlot);
        }
        let bundle_digest = blake3::hash(&bytes).to_hex().to_string();
        Ok(Self {
            slot,
            version: update.version,
            bundle_digest,
            bytes,
        })
    }
}

pub struct ActivationJournal {
    path: PathBuf,
    state: ActivationState,
}

impl ActivationJournal {
    pub fn open(
        path: impl Into<PathBuf>,
        initial_known_good: impl Into<String>,
    ) -> Result<Self, ActivationError> {
        let path = path.into();
        let state = match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let slot = initial_known_good.into();
                validate_slot(&slot)?;
                let state = ActivationState {
                    known_good: slot,
                    known_good_bundle_digest: None,
                    previous_known_good: None,
                    previous_known_good_bundle_digest: None,
                    candidate: None,
                    phase: Phase::Confirmed,
                    generation: 0,
                };
                persist(&path, &state)?;
                state
            }
            Err(e) => return Err(e.into()),
        };
        validate_state(&state)?;
        let mut journal = Self { path, state };
        // A process restart while an activation is pending is a missing health
        // acknowledgement. Roll back durably before exposing state to a
        // launcher, so callers cannot accidentally select the candidate.
        journal.recover()?;
        Ok(journal)
    }
    /// Refresh the in-memory view after a supervised child exits.
    ///
    /// Unlike `open`, this deliberately does not recover `PendingHealth`: the
    /// same live supervisor must inspect the child's activation request and
    /// either launch the candidate or roll it back. A new supervisor process
    /// still uses `open`, which rolls back any interrupted pending activation.
    pub fn reload(&mut self) -> Result<&ActivationState, ActivationError> {
        let bytes = fs::read(&self.path)?;
        let state: ActivationState = serde_json::from_slice(&bytes)?;
        validate_state(&state)?;
        self.state = state;
        Ok(&self.state)
    }
    pub fn state(&self) -> &ActivationState {
        &self.state
    }
    /// Persist intent before switching the launcher's active slot.
    pub fn begin(
        &mut self,
        candidate: &VerifiedCandidate,
    ) -> Result<HealthChallenge, ActivationError> {
        validate_slot(candidate.slot())?;
        if self.state.phase == Phase::PendingHealth {
            return Err(ActivationError::Pending);
        }
        if candidate.slot() == self.state.known_good {
            return Err(ActivationError::InvalidSlot);
        }
        let generation = self.next_generation()?;
        let challenge = HealthChallenge {
            slot: candidate.slot().to_owned(),
            version: candidate.version().to_owned(),
            bundle_digest: candidate.bundle_digest().to_owned(),
            generation,
        };
        let next = ActivationState {
            known_good: self.state.known_good.clone(),
            known_good_bundle_digest: self.state.known_good_bundle_digest.clone(),
            previous_known_good: self.state.previous_known_good.clone(),
            previous_known_good_bundle_digest: self.state.previous_known_good_bundle_digest.clone(),
            candidate: Some(challenge.clone()),
            phase: Phase::PendingHealth,
            generation,
        };
        self.commit(next)?;
        Ok(challenge)
    }
    /// Durable positive acknowledgement from the running candidate. Only the
    /// exact challenge returned by `begin` may confirm the pending candidate.
    /// The launcher must receive that echo from the process it started; this
    /// journal validates identity and freshness.
    pub fn confirm_health(&mut self, challenge: &HealthChallenge) -> Result<(), ActivationError> {
        if self.state.phase != Phase::PendingHealth {
            return Err(ActivationError::NoPending);
        }
        if self.state.candidate.as_ref() != Some(challenge) {
            return Err(ActivationError::CandidateMismatch);
        }
        let mut next = self.state.clone();
        next.previous_known_good = Some(self.state.known_good.clone());
        next.previous_known_good_bundle_digest = self.state.known_good_bundle_digest.clone();
        next.known_good = challenge.slot.clone();
        next.known_good_bundle_digest = Some(challenge.bundle_digest.clone());
        next.candidate = None;
        next.phase = Phase::Confirmed;
        next.generation = self.next_generation()?;
        self.commit(next)
    }
    /// Restore the last confirmed slot after the current known-good process
    /// fails to launch or crashes. The prior slot remains durable until this
    /// explicit rollback or a later successful confirmation replaces it.
    pub fn rollback_known_good(&mut self) -> Result<Option<String>, ActivationError> {
        if self.state.phase == Phase::PendingHealth {
            return Err(ActivationError::Pending);
        }
        let Some(previous) = self.state.previous_known_good.clone() else {
            return Ok(None);
        };
        validate_slot(&previous)?;
        if previous == self.state.known_good {
            return Err(ActivationError::InvalidState);
        }
        let mut next = self.state.clone();
        next.known_good = previous.clone();
        next.known_good_bundle_digest = self.state.previous_known_good_bundle_digest.clone();
        next.previous_known_good = None;
        next.previous_known_good_bundle_digest = None;
        next.candidate = None;
        next.phase = Phase::RolledBack;
        next.generation = self.next_generation()?;
        self.commit(next)?;
        Ok(Some(previous))
    }
    /// Recover after a failed launch, crash, timeout, interruption or absent
    /// health acknowledgement. A pending candidate is never promoted.
    pub fn recover(&mut self) -> Result<&str, ActivationError> {
        if self.state.phase == Phase::PendingHealth {
            let mut next = self.state.clone();
            next.candidate = None;
            next.phase = Phase::RolledBack;
            next.generation = self.next_generation()?;
            self.commit(next)?;
        }
        Ok(&self.state.known_good)
    }
    fn next_generation(&self) -> Result<u64, ActivationError> {
        self.state
            .generation
            .checked_add(1)
            .ok_or(ActivationError::GenerationExhausted)
    }
    fn commit(&mut self, next: ActivationState) -> Result<(), ActivationError> {
        // Do not publish an in-memory transition unless its durable write
        // succeeds. Otherwise a caller could observe a confirmation that will
        // disappear after restart.
        validate_state(&next)?;
        persist(&self.path, &next)?;
        self.state = next;
        Ok(())
    }
}
fn validate_slot(slot: &str) -> Result<(), ActivationError> {
    let valid_characters = slot
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b'+'));
    let windows_device_name = slot
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    let reserved_windows_name = matches!(
        windows_device_name.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    );
    if slot.is_empty()
        || slot == "."
        || slot == ".."
        || slot.ends_with('.')
        || !valid_characters
        || reserved_windows_name
    {
        Err(ActivationError::InvalidSlot)
    } else {
        Ok(())
    }
}

fn valid_digest(digest: &str) -> bool {
    digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn validate_state(state: &ActivationState) -> Result<(), ActivationError> {
    validate_slot(&state.known_good)?;
    if state.known_good_bundle_digest.as_deref().is_some_and(|digest| !valid_digest(digest)) {
        return Err(ActivationError::InvalidState);
    }
    match (&state.previous_known_good, &state.previous_known_good_bundle_digest) {
        (Some(slot), digest) => {
            validate_slot(slot)?;
            if slot == &state.known_good
                || digest.as_deref().is_some_and(|value| !valid_digest(value))
            {
                return Err(ActivationError::InvalidState);
            }
        }
        (None, Some(_)) => return Err(ActivationError::InvalidState),
        (None, None) => {}
    }
    match (&state.phase, &state.candidate) {
        (Phase::Confirmed | Phase::RolledBack, None) => Ok(()),
        (Phase::PendingHealth, Some(candidate)) => {
            validate_slot(&candidate.slot)?;
            if candidate.slot == state.known_good
                || candidate.version.is_empty()
                || candidate.generation == 0
                || candidate.generation != state.generation
                || candidate.bundle_digest.len() != 64
                || !candidate
                    .bundle_digest
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit())
            {
                return Err(ActivationError::InvalidState);
            }
            Ok(())
        }
        _ => Err(ActivationError::InvalidState),
    }
}

fn persist(path: &Path, state: &ActivationState) -> Result<(), ActivationError> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let bytes = serde_json::to_vec(state)?;
    static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let mut temporary = None;
    for _ in 0..32 {
        let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let mut name = path
            .file_name()
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "activation journal has no filename",
                )
            })?
            .to_os_string();
        name.push(format!(".{}.{}.tmp", std::process::id(), sequence));
        let candidate = parent.join(name);
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => {
                temporary = Some((candidate, file));
                break;
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.into()),
        }
    }
    let (tmp, mut file) = temporary.ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::AlreadyExists,
            "could not create activation journal temp file",
        )
    })?;
    if let Err(error) = file.write_all(&bytes).and_then(|()| file.sync_all()) {
        drop(file);
        let _ = fs::remove_file(&tmp);
        return Err(error.into());
    }
    drop(file);
    if let Err(error) = replace_file_durably(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(error.into());
    }
    // Windows uses MoveFileExW's write-through flag; Unix syncs the parent
    // directory after replacement.
    #[cfg(unix)]
    fs::File::open(parent)?.sync_all()?;
    Ok(())
}

#[cfg(windows)]
fn replace_file_durably(source: &Path, target: &Path) -> io::Result<()> {
    use windows_sys::Win32::Storage::FileSystem::{
        MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    };

    let source: Vec<u16> = source
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let target: Vec<u16> = target
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    if unsafe {
        MoveFileExW(
            source.as_ptr(),
            target.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    } == 0
    {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(not(windows))]
fn replace_file_durably(source: &Path, target: &Path) -> io::Result<()> {
    fs::rename(source, target)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(slot: &str, version: &str, bytes: &[u8]) -> VerifiedCandidate {
        VerifiedCandidate {
            slot: slot.to_owned(),
            version: version.to_owned(),
            bundle_digest: blake3::hash(bytes).to_hex().to_string(),
            bytes: bytes.to_vec(),
        }
    }

    #[test]
    fn missing_health_ack_rolls_back_durably_on_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("activation.json");
        let mut journal = ActivationJournal::open(&path, "v1").unwrap();
        let challenge = journal
            .begin(&candidate("v2", "2.0", b"bundle-v2"))
            .unwrap();
        assert_eq!(journal.state().known_good, "v1");
        drop(journal);
        let mut recovered = ActivationJournal::open(&path, "ignored").unwrap();
        assert_eq!(recovered.recover().unwrap(), "v1");
        assert_eq!(recovered.state().phase, Phase::RolledBack);
        assert!(recovered.state().candidate.is_none());
        assert!(matches!(
            recovered.confirm_health(&challenge),
            Err(ActivationError::NoPending)
        ));
    }

    #[test]
    fn live_supervisor_reloads_pending_activation_without_recovering_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("activation.json");
        let mut supervisor = ActivationJournal::open(&path, "v1").unwrap();
        let mut stager = ActivationJournal::open(&path, "ignored").unwrap();
        let challenge = stager.begin(&candidate("v2", "2.0", b"bundle-v2")).unwrap();

        assert_eq!(supervisor.state().phase, Phase::Confirmed);
        assert_eq!(supervisor.reload().unwrap().phase, Phase::PendingHealth);
        assert_eq!(supervisor.state().candidate.as_ref(), Some(&challenge));
        supervisor.confirm_health(&challenge).unwrap();

        let reopened = ActivationJournal::open(&path, "ignored").unwrap();
        assert_eq!(reopened.state().known_good, "v2");
        assert_eq!(reopened.state().phase, Phase::Confirmed);
    }

    #[test]
    fn only_the_matching_fresh_health_challenge_promotes_candidate() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("activation.json");
        let mut journal = ActivationJournal::open(&path, "v1").unwrap();
        let challenge = journal
            .begin(&candidate("v2", "2.0", b"bundle-v2"))
            .unwrap();
        let mut mismatch = challenge.clone();
        mismatch.version = "3.0".to_owned();
        assert!(matches!(
            journal.confirm_health(&mismatch),
            Err(ActivationError::CandidateMismatch)
        ));
        let echoed: HealthChallenge =
            serde_json::from_slice(&serde_json::to_vec(&challenge).unwrap()).unwrap();
        journal.confirm_health(&echoed).unwrap();
        assert_eq!(journal.state().known_good, "v2");
        assert_eq!(journal.state().phase, Phase::Confirmed);
        drop(journal);
        let reopened = ActivationJournal::open(&path, "ignored").unwrap();
        assert_eq!(reopened.state().known_good, "v2");
    }

    #[test]
    fn confirmed_update_can_roll_back_after_a_later_launch_failure() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("activation.json");
        let mut journal = ActivationJournal::open(&path, "v1").unwrap();
        let challenge = journal
            .begin(&candidate("v2", "2.0", b"bundle-v2"))
            .unwrap();
        journal.confirm_health(&challenge).unwrap();
        assert_eq!(journal.state().previous_known_good.as_deref(), Some("v1"));

        assert_eq!(
            journal.rollback_known_good().unwrap().as_deref(),
            Some("v1")
        );
        assert_eq!(journal.state().known_good, "v1");
        assert_eq!(journal.state().previous_known_good, None);
        assert_eq!(journal.state().phase, Phase::RolledBack);

        drop(journal);
        let reopened = ActivationJournal::open(&path, "ignored").unwrap();
        assert_eq!(reopened.state().known_good, "v1");
        assert_eq!(reopened.state().phase, Phase::RolledBack);
    }

    #[test]
    fn update_failure_and_success_leave_user_data_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("activation.json");
        let user_data = dir.path().join("user-data.sqlite");
        let original_data = b"persisted user data fixture";
        fs::write(&user_data, original_data).unwrap();

        // A failed candidate (missing health acknowledgement) is rolled back
        // on restart without touching the independently stored user data.
        let mut journal = ActivationJournal::open(&path, "v1").unwrap();
        journal
            .begin(&candidate("v2", "2.0", b"bundle-v2"))
            .unwrap();
        drop(journal);
        let mut recovered = ActivationJournal::open(&path, "ignored").unwrap();
        assert_eq!(recovered.state().known_good, "v1");
        assert_eq!(fs::read(&user_data).unwrap(), original_data);

        // A healthy activation promotes the slot, also without mutating data.
        let challenge = recovered
            .begin(&candidate("v3", "3.0", b"bundle-v3"))
            .unwrap();
        recovered.confirm_health(&challenge).unwrap();
        assert_eq!(recovered.state().known_good, "v3");
        assert_eq!(fs::read(&user_data).unwrap(), original_data);
    }

    #[test]
    fn rejects_overlapping_or_unsafe_activation() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("activation.json");
        let mut journal = ActivationJournal::open(&path, "v1").unwrap();
        assert!(matches!(
            journal.begin(&candidate("../escape", "2.0", b"bundle-v2")),
            Err(ActivationError::InvalidSlot)
        ));
        assert!(matches!(
            journal.begin(&candidate("CON.txt", "2.0", b"bundle-v2")),
            Err(ActivationError::InvalidSlot)
        ));
        assert!(matches!(
            journal.begin(&candidate("v1", "1.0", b"same-slot")),
            Err(ActivationError::InvalidSlot)
        ));
        journal
            .begin(&candidate("v2", "2.0", b"bundle-v2"))
            .unwrap();
        assert!(matches!(
            journal.begin(&candidate("v3", "3.0", b"bundle-v3")),
            Err(ActivationError::Pending)
        ));
    }

    #[test]
    fn stale_challenge_cannot_confirm_a_later_activation_in_the_same_slot() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("activation.json");
        let mut journal = ActivationJournal::open(&path, "v1").unwrap();
        let stale = journal
            .begin(&candidate("v2", "2.0", b"bundle-v2"))
            .unwrap();
        journal.recover().unwrap();
        let current = journal
            .begin(&candidate("v2", "2.0", b"bundle-v2"))
            .unwrap();
        assert_ne!(stale, current);
        assert!(matches!(
            journal.confirm_health(&stale),
            Err(ActivationError::CandidateMismatch)
        ));
        journal.confirm_health(&current).unwrap();
        assert_eq!(journal.state().known_good, "v2");
    }

    #[test]
    fn failed_persistence_does_not_publish_transition_in_memory() {
        let dir = tempfile::tempdir().unwrap();
        let journal_dir = dir.path().join("state");
        let path = journal_dir.join("activation.json");
        let mut journal = ActivationJournal::open(&path, "v1").unwrap();
        let challenge = journal
            .begin(&candidate("v2", "2.0", b"bundle-v2"))
            .unwrap();
        let moved_dir = dir.path().join("moved-state");
        fs::rename(&journal_dir, &moved_dir).unwrap();
        fs::write(&journal_dir, b"not a directory").unwrap();

        assert!(journal.confirm_health(&challenge).is_err());
        assert_eq!(journal.state().known_good, "v1");
        assert_eq!(journal.state().candidate.as_ref(), Some(&challenge));
        assert_eq!(journal.state().phase, Phase::PendingHealth);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn confirmed_slot_tampering_is_rejected_against_durable_digest() {
        let dir = tempfile::tempdir().unwrap();
        let bytes = crate::update_bundle::tests::appimage_archive(&[(
            "Boru_2.0_amd64.AppImage",
            tar::EntryType::Regular,
            b"\x7fELForiginal",
        )]);
        let candidate = VerifiedCandidate::test_candidate("slot-v2", bytes);
        let digest = candidate.bundle_digest().to_owned();
        crate::update_bundle::materialize_linux_appimage(&candidate, dir.path()).unwrap();
        let path = dir.path().join("activation.json");
        let mut journal = ActivationJournal::open(&path, "installed").unwrap();
        let challenge = journal.begin(&candidate).unwrap();
        journal.confirm_health(&challenge).unwrap();
        assert_eq!(journal.state().known_good_bundle_digest.as_deref(), Some(digest.as_str()));

        let slot_dir = dir.path().join("slots/slot-v2");
        let appimage = fs::read_dir(&slot_dir).unwrap().find_map(|entry| {
            let entry = entry.unwrap();
            entry.path().extension().is_some_and(|ext| ext == "AppImage").then_some(entry.path())
        }).unwrap();
        fs::write(&appimage, b"\x7fELFtampered").unwrap();
        fs::write(slot_dir.join(".bundle-digest"), blake3::hash(b"replacement").to_hex().as_str()).unwrap();

        assert!(crate::update_bundle::verify_materialized_appimage_slot(
            dir.path(),
            "slot-v2",
            journal.state().known_good_bundle_digest.as_deref().unwrap(),
        ).is_err());
    }

    #[test]
    fn rejects_unsafe_slot_in_persisted_state() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("activation.json");
        let state = ActivationState {
            known_good: "C:outside".to_owned(),
            known_good_bundle_digest: None,
            previous_known_good: None,
            previous_known_good_bundle_digest: None,
            candidate: None,
            phase: Phase::Confirmed,
            generation: 0,
        };
        fs::write(&path, serde_json::to_vec(&state).unwrap()).unwrap();

        assert!(ActivationJournal::open(&path, "v1").is_err());
    }

    #[test]
    fn rejects_inconsistent_persisted_phase_and_candidate() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("activation.json");
        let state = ActivationState {
            known_good: "v1".to_owned(),
            known_good_bundle_digest: None,
            previous_known_good: None,
            previous_known_good_bundle_digest: None,
            candidate: None,
            phase: Phase::PendingHealth,
            generation: 1,
        };
        fs::write(&path, serde_json::to_vec(&state).unwrap()).unwrap();

        assert!(ActivationJournal::open(&path, "v1").is_err());
    }
}
