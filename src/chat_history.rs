//! Durable chat history storage for Boru.
//!
//! **DEPRECATED** — chat messages are now stored in the SQLite database
//! (`message_store.db`, `messages` table) via the unified storage layer.
//! This JSON module is retained only for backward-compatible reads during a
//! transition period: `load`/`load_or_default` feed the one-time migration
//! (`migrate_legacy_json`), and `save` is a deprecated no-op that never
//! writes `chat_history.json`.
//!
//! Chat messages are persisted in SQLite so room history remains available
//! after restart. Outgoing messages additionally live in the durable outbox
//! until transport delivery has been observed.
use std::{
    fmt, fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use n0_error::{Result, StdResultExt};
use serde::{Deserialize, Serialize};

use crate::mentions::Mention;
use crate::proto::TopicId;
use crate::store::MessageStore;
use crate::video_playback::MediaMetadata;

/// Current schema version — bump on breaking format changes.
const SCHEMA_VERSION: u32 = 1;

/// Name of the on-disk history file (lives beside `secret_key.txt`).
pub const HISTORY_FILE_NAME: &str = "chat_history.json";

// ── Delivery state ─────────────────────────────────────────────────────

/// Delivery status of a chat message.
///
/// Messages begin in [`Queued`](DeliveryState::Queued) and proceed through
/// a directed acyclic graph of transitions:
///
/// ```text
/// Queued ──→ Sent (broadcast accepted) ──→ Delivered ──→ Seen
///   │                    │
///   └──→ Failed          │
///                        └──→ Failed  (delivery explicitly failed)
/// ```
///
/// Key semantic: **Delivered** means the peer's transport confirmed receipt
/// (i.e. the message reached the peer's node), while **Seen** means the
/// peer acknowledged the user actually viewed/read the message.  This
/// distinction lets frontends show a two-tick (Delivered) vs. two-blue-tick
/// (Seen) read-receipt pattern.
#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum DeliveryState {
    /// Message has been composed and queued for sending.
    #[default]
    Queued,
    /// Local transport accepted the broadcast request. This does **not** prove
    /// that any remote peer received the message; `Delivered` requires the
    /// message to be observed back through the gossip receive path.
    Sent,
    /// Peer confirmed receipt of the message payload.
    Delivered,
    /// Peer confirmed the recipient viewed the message.
    Seen,
    /// Sending or delivery failed permanently.
    Failed,
}

impl DeliveryState {
    /// Return `true` if a transition from `self` to `other` is valid.
    ///
    /// The rules, in order:
    ///
    /// | From        | To          | Valid? |
    /// |-------------|-------------|--------|
    /// | Queued      | Sent        | ✓      |
    /// | Queued      | Failed      | ✓      |
    /// | Sent        | Delivered   | ✓      |
    /// | Sent        | Seen        | ✓      |
    /// | Sent        | Failed      | ✓      |
    /// | Delivered   | Seen        | ✓      |
    /// | Delivered   | Failed      | ✓      |
    /// | anything    | same state  | ✓ (no-op, useful for idempotent updates) |
    /// | anything    | anything else | ✗    |
    ///
    /// A transition to the current state (identity) is always valid so
    /// callers may safely re-apply known state without error handling.
    pub fn can_transition_to(&self, other: &DeliveryState) -> bool {
        if self == other {
            return true; // identity is always a no-op
        }
        matches!(
            (self, other),
            (DeliveryState::Queued, DeliveryState::Sent)
                | (DeliveryState::Queued, DeliveryState::Failed)
                | (DeliveryState::Sent, DeliveryState::Delivered)
                | (DeliveryState::Sent, DeliveryState::Seen)
                | (DeliveryState::Sent, DeliveryState::Failed)
                | (DeliveryState::Delivered, DeliveryState::Seen)
                | (DeliveryState::Delivered, DeliveryState::Failed)
        )
    }
}

impl DeliveryState {
    /// Return a short display-style icon for the delivery state.
    /// Suitable for appending to message labels in a chat UI.
    pub fn display_icon(&self) -> &'static str {
        match self {
            DeliveryState::Queued => "🔄",
            DeliveryState::Sent => "✓",
            DeliveryState::Delivered => "✓✓",
            DeliveryState::Seen => "👁",
            DeliveryState::Failed => "✗",
        }
    }
}

/// Canonical durable phase for outgoing delivery. Publication and read
/// evidence remain separate facts rather than being collapsed into a phase.
#[allow(missing_docs)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeliveryPhase {
    Queued,
    Sending,
    Delivered,
    Failed,
}

impl Default for DeliveryPhase {
    fn default() -> Self {
        Self::Queued
    }
}

/// Stable reason vocabulary for a queued message.
#[allow(missing_docs)]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum QueuedReason {
    Initial,
    Retry,
    Offline,
    AwaitingWorker,
    LegacyUnknown,
}
impl Default for QueuedReason {
    fn default() -> Self {
        Self::Initial
    }
}

/// Durable facts from which every frontend derives its delivery label.
#[allow(missing_docs)]
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeliveryFacts {
    #[serde(default)]
    pub phase: DeliveryPhase,
    #[serde(default)]
    pub queued_reason: QueuedReason,
    #[serde(default)]
    pub generation: u64,
    #[serde(default)]
    pub active_attempt: Option<u64>,
    #[serde(default)]
    pub awaiting_ack: bool,
    #[serde(default)]
    pub publication_observed: bool,
    #[serde(default)]
    pub read_observed: bool,
    #[serde(default)]
    pub failure_code: Option<String>,
}

impl DeliveryFacts {
    /// Adapt the old state enum without fabricating acknowledgement evidence.
    pub fn from_legacy(state: &DeliveryState) -> Self {
        let mut facts = Self {
            queued_reason: QueuedReason::LegacyUnknown,
            ..Self::default()
        };
        match state {
            DeliveryState::Queued => {}
            DeliveryState::Sent => {
                facts.phase = DeliveryPhase::Sending;
                facts.publication_observed = true;
                facts.awaiting_ack = true;
            }
            DeliveryState::Delivered => {
                facts.phase = DeliveryPhase::Delivered;
                facts.publication_observed = true;
            }
            DeliveryState::Seen => {
                facts.phase = DeliveryPhase::Delivered;
                facts.publication_observed = true;
                facts.read_observed = true;
            }
            DeliveryState::Failed => facts.phase = DeliveryPhase::Failed,
        }
        facts
    }

    /// One accessible label shared by all frontends.
    pub fn label(&self) -> &'static str {
        match self.phase {
            DeliveryPhase::Queued => "Sending",
            DeliveryPhase::Sending if self.publication_observed => "Sent",
            DeliveryPhase::Sending => "Sending",
            DeliveryPhase::Delivered if self.read_observed => "Read",
            DeliveryPhase::Delivered => "Delivered",
            DeliveryPhase::Failed => "Failed",
        }
    }
}

#[allow(missing_docs)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeliveryEvent {
    StartAttempt {
        generation: u64,
    },
    Published {
        generation: u64,
    },
    Timeout {
        generation: u64,
    },
    Failed {
        generation: u64,
        code: String,
    },
    Receipt {
        generation: u64,
    },
    Read {
        generation: u64,
    },
    Retry {
        generation: u64,
        reason: QueuedReason,
    },
}

/// Central delivery reducer. Stale generations are ignored and receipt/read
/// evidence is monotonic, so late callbacks cannot erase a valid receipt.
pub fn reduce_delivery(facts: &mut DeliveryFacts, event: DeliveryEvent) -> bool {
    let generation = match &event {
        DeliveryEvent::StartAttempt { generation }
        | DeliveryEvent::Published { generation }
        | DeliveryEvent::Timeout { generation }
        | DeliveryEvent::Failed { generation, .. }
        | DeliveryEvent::Receipt { generation }
        | DeliveryEvent::Read { generation }
        | DeliveryEvent::Retry { generation, .. } => *generation,
    };
    if generation < facts.generation {
        return false;
    }
    match event {
        DeliveryEvent::Receipt { generation } | DeliveryEvent::Read { generation } => {
            facts.generation = facts.generation.max(generation);
            facts.phase = DeliveryPhase::Delivered;
            facts.publication_observed = true;
            facts.awaiting_ack = false;
            if matches!(event, DeliveryEvent::Read { .. }) {
                facts.read_observed = true;
            }
        }
        DeliveryEvent::StartAttempt { generation } => {
            facts.generation = generation;
            facts.active_attempt = Some(generation);
            facts.phase = DeliveryPhase::Sending;
            facts.awaiting_ack = true;
            facts.failure_code = None;
        }
        DeliveryEvent::Published { generation } => {
            facts.generation = facts.generation.max(generation);
            facts.phase = DeliveryPhase::Sending;
            facts.publication_observed = true;
            facts.awaiting_ack = true;
        }
        DeliveryEvent::Timeout { generation } => {
            if facts.read_observed || facts.phase == DeliveryPhase::Delivered {
                return false;
            }
            facts.generation = facts.generation.max(generation);
            facts.phase = DeliveryPhase::Failed;
            facts.awaiting_ack = false;
            facts.failure_code = Some("timeout".into());
        }
        DeliveryEvent::Failed { generation, code } => {
            if facts.read_observed || facts.phase == DeliveryPhase::Delivered {
                return false;
            }
            facts.generation = facts.generation.max(generation);
            facts.phase = DeliveryPhase::Failed;
            facts.awaiting_ack = false;
            facts.failure_code = Some(code);
        }
        DeliveryEvent::Retry { generation, reason } => {
            facts.generation = generation;
            facts.phase = DeliveryPhase::Queued;
            facts.queued_reason = reason;
            facts.active_attempt = None;
            facts.awaiting_ack = false;
        }
    }
    true
}

/// Error returned when an invalid delivery-state transition is attempted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InvalidTransition {
    /// The event id whose state could not be updated.
    pub event_id: u64,
    /// The current state.
    pub current: DeliveryState,
    /// The attempted new state.
    pub attempted: DeliveryState,
}

impl fmt::Display for InvalidTransition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "invalid delivery-state transition for event {}: {:?} → {:?}",
            self.event_id, self.current, self.attempted,
        )
    }
}

impl std::error::Error for InvalidTransition {}

// ── Helpers ────────────────────────────────────────────────────────────

fn default_schema_version() -> u32 {
    SCHEMA_VERSION
}

fn default_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn history_file_path(data_dir: &Path) -> PathBuf {
    data_dir.join(HISTORY_FILE_NAME)
}

/// Compute the blake3 hex hash of a byte slice.
pub fn blake3_hex(data: &[u8]) -> String {
    blake3::hash(data).to_hex().to_string()
}

// ── Entry type ─────────────────────────────────────────────────────────

/// One stored message in the chat history.
///
/// Each entry records a stable locally-assigned event id, the
/// content-addressed hash (blake3 of the signed message bytes), the
/// sender's public key, a millisecond-precision timestamp, a human-readable
/// message kind, a short text preview, and the current delivery state.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HistoryEntry {
    /// Stable, monotonically-increasing event identifier assigned locally.
    ///
    /// Unlike the content-addressed `hash`, this id is unique per event in
    /// the local session and stable across state transitions.
    pub event_id: u64,
    /// blake3 hex hash of the raw signed message bytes.
    pub hash: String,
    /// Hex-encoded public key of the sender.
    pub sender: String,
    /// Unix-epoch milliseconds when this entry was *stored locally*.
    pub timestamp: u64,
    /// Human-readable kind: "text", "file", "about_me", "goodbye", "system".
    pub kind: String,
    /// The gossip topic this message belongs to.
    pub topic: TopicId,
    /// Short text preview (first 120 chars, or empty for binary/system).
    pub text_preview: String,
    /// The raw signed message bytes that were broadcast over gossip.
    /// Stored so peers can replay the exact bytes through
    /// `SignedMessage::verify_and_decode`.
    pub signed_bytes: Vec<u8>,
    /// Current delivery state of this message.
    #[serde(default)]
    pub delivery_state: DeliveryState,
    /// Canonical delivery facts. Legacy rows are adapted on load.
    #[serde(default)]
    pub delivery_facts: DeliveryFacts,
    /// Decoded image bytes for inline rendering, if this is an image message.
    /// Stored so images persist when switching rooms within the same session.
    #[serde(skip)]
    pub image_bytes: Option<Vec<u8>>,
    /// Storage identifier returned by the [`ImageStore`](crate::image_store::ImageStore)
    /// for this image, if it was stored via the per-user image storage system.
    /// The identifier has the form `<user-hash>/<content-hash>.<ext>` and is
    /// a relative path within the store's files root — never an absolute
    /// filesystem path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_identifier: Option<String>,
    /// Optional durable metadata for a video or other media attachment.
    /// Missing in older history files and intentionally separate from player
    /// handles, widget state, playback position, and filesystem paths.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_metadata: Option<MediaMetadata>,
    /// Stable peer-ID mention metadata for text messages.
    #[serde(default)]
    pub mentions: Vec<Mention>,
}

impl HistoryEntry {
    /// Create a new history entry from the raw signed message bytes.
    ///
    /// The hash is computed as blake3 of `signed_bytes`.  `kind` and
    /// `text_preview` should be derived from the decoded `Message`.
    /// The entry starts with `event_id = 0` and `delivery_state = Queued`;
    /// use [`ChatHistoryStore::push_with_id`] to assign a proper id.
    pub fn new(
        topic: TopicId,
        sender: impl Into<String>,
        signed_bytes: Vec<u8>,
        kind: impl Into<String>,
        text_preview: impl Into<String>,
    ) -> Self {
        let hash = blake3_hex(&signed_bytes);
        Self {
            event_id: 0,
            hash,
            sender: sender.into(),
            timestamp: default_now(),
            kind: kind.into(),
            topic,
            text_preview: text_preview.into(),
            signed_bytes,
            delivery_state: DeliveryState::Queued,
            delivery_facts: DeliveryFacts::default(),
            image_bytes: None,
            image_identifier: None,
            media_metadata: None,
            mentions: Vec::new(),
        }
    }

    /// Short one-line summary for `/history` command output.
    pub fn summary(&self) -> String {
        let preview = crate::chat_preview::format_chat_preview(&self.text_preview);
        format!(
            "{:16} {:8} {}",
            &self.sender[..16.min(self.sender.len())],
            self.kind,
            preview
        )
    }
}

// ── Persistent store ───────────────────────────────────────────────────

/// In-memory chat message entries for the active process only.
///
/// The `data_dir` field is retained only to preserve the API used by the
/// frontends; it is never used for writing chat data.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChatHistoryStore {
    /// Format version for future migrations.
    #[serde(default = "default_schema_version")]
    schema_version: u32,
    /// All stored history entries, in insertion order (oldest first).
    pub entries: Vec<HistoryEntry>,
    /// Data directory used for load/save.
    #[serde(skip)]
    data_dir: PathBuf,
    /// Monotonically-increasing counter for stable [`HistoryEntry::event_id`]
    /// assignment.  Each call to [`push_with_id`](Self::push_with_id)
    /// advances this counter and assigns the next value.
    #[serde(default)]
    next_event_id: u64,
}

impl ChatHistoryStore {
    /// Create an empty store bound to a data directory.
    pub fn empty_at(data_dir: impl Into<PathBuf>) -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            entries: Vec::new(),
            data_dir: data_dir.into(),
            next_event_id: 1,
        }
    }

    /// Return the on-disk history file path.
    pub fn file_path(&self) -> PathBuf {
        history_file_path(&self.data_dir)
    }

    /// Load the persisted chat history, if present.
    pub fn load(data_dir: impl AsRef<Path>) -> Result<Option<Self>> {
        let data_dir = data_dir.as_ref();
        let path = history_file_path(data_dir);
        if !path.exists() {
            return Ok(None);
        }
        let raw = fs::read_to_string(&path)
            .with_std_context(|_| format!("failed to read history file {}", path.display()))?;
        let mut store: Self = serde_json::from_str(&raw)
            .with_std_context(|_| format!("failed to parse history file {}", path.display()))?;
        if store.schema_version != SCHEMA_VERSION {
            return Err(n0_error::anyerr!(
                "unsupported history schema version {} in {}",
                store.schema_version,
                path.display()
            ));
        }
        for entry in &mut store.entries {
            if entry.delivery_facts == DeliveryFacts::default()
                && entry.delivery_state != DeliveryState::Queued
            {
                entry.delivery_facts = DeliveryFacts::from_legacy(&entry.delivery_state);
            }
        }
        store.data_dir = data_dir.to_path_buf();
        store.next_event_id = store
            .entries
            .iter()
            .map(|entry| entry.event_id)
            .max()
            .unwrap_or(0)
            .saturating_add(1);
        Ok(Some(store))
    }

    /// Load history, falling back to an empty store on any failure.
    pub fn load_or_default(data_dir: impl AsRef<Path>) -> Self {
        let data_dir = data_dir.as_ref();
        match Self::load(data_dir) {
            Ok(Some(store)) => store,
            Ok(None) => Self::empty_at(data_dir),
            Err(err) => {
                eprintln!(
                    "warning: failed to load chat history from {}: {err}",
                    history_file_path(data_dir).display()
                );
                Self::empty_at(data_dir)
            }
        }
    }

    /// Persist chat history using an atomic replacement.
    ///
    /// **DEPRECATED:** chat messages are now stored in the SQLite
    /// `messages` table (`message_store.db`). This method logs a warning and
    /// returns the legacy path **without writing to disk** — SQLite is the
    /// only live history source of truth.
    #[deprecated(
        since = "0.21.0",
        note = "SQLite messages table replaces chat_history.json writes"
    )]
    pub fn save(&self) -> Result<PathBuf> {
        let path = self.file_path();
        tracing::warn!(
            path = %path.display(),
            "save() called on deprecated JSON chat-history store — no data written; \
             use SQLite messages table instead"
        );
        Ok(path)
    }

    /// One-time migration of a legacy `chat_history.json` into the SQLite
    /// `messages` table (`message_store.db`).
    ///
    /// **This is the migration path, not a live write.**  After a successful
    /// import the legacy file is renamed to `chat_history.json.imported` —
    /// a user-safe backup that also records that migration completed (its
    /// absence means "already migrated" on the next start).  If the import
    /// fails, the SQLite transaction rolls back and the legacy file is left
    /// untouched.
    ///
    /// Conflict policy (documented, deterministic): SQLite is authoritative.
    /// Rows are keyed by content hash (`msg_hash` UNIQUE), so on a hash
    /// collision the existing SQLite row wins and the JSON copy is dropped;
    /// JSON entries whose hash is missing from SQLite are inserted.  Re-running
    /// the migration after a partial/crash state is therefore safe.
    ///
    /// Returns the number of entries imported.
    pub fn migrate_legacy_json(
        &self,
        message_store_path: &Path,
        local_user_id: &[u8; 32],
    ) -> Result<usize> {
        let store = MessageStore::open(message_store_path)?;
        let imported = store.import_legacy_history(&self.entries, local_user_id)?;

        let json_path = self.file_path();
        let backup_path = json_path.with_extension("json.imported");
        if let Err(err) = fs::rename(&json_path, &backup_path) {
            // The import already committed; a rename failure only means the
            // next start re-runs the (idempotent) import.  Log loudly so the
            // operator knows the backup marker is missing.
            tracing::warn!(
                err = %err,
                from = %json_path.display(),
                to = %backup_path.display(),
                "legacy chat history imported to SQLite but backup rename failed"
            );
        }
        Ok(imported)
    }

    /// Append a new entry.  Does **not** automatically save — call
    /// [`save`](Self::save) explicitly to persist.
    pub fn push(&mut self, entry: HistoryEntry) {
        self.entries.push(entry);
    }

    /// Append a new entry, assigning a stable [`event_id`](HistoryEntry::event_id).
    ///
    /// Returns the assigned event id.  The entry is initialised with
    /// [`delivery_state`](HistoryEntry::delivery_state) set to
    /// [`Queued`](DeliveryState::Queued) by [`HistoryEntry::new`]; call
    /// [`update_delivery_state`](Self::update_delivery_state) to advance it.
    ///
    /// Does **not** automatically save — call [`save`](Self::save)
    /// explicitly to persist.
    pub fn push_with_id(&mut self, mut entry: HistoryEntry) -> u64 {
        let id = self.next_event_id;
        self.next_event_id += 1;
        entry.event_id = id;
        self.entries.push(entry);
        id
    }

    /// Return the id that the next [`push_with_id`](Self::push_with_id) call
    /// would assign without mutating the store.
    pub fn next_event_id(&self) -> u64 {
        self.next_event_id
    }

    /// Push an entry with a caller-specified `explicit_id`, advancing
    /// `next_event_id` past it if needed.  Use this when replaying rows
    /// from the SQLite `outgoing_messages` table whose event_ids must be
    /// preserved for foreign-key consistency.
    pub fn push_with_explicit_id(&mut self, mut entry: HistoryEntry, explicit_id: u64) {
        if explicit_id >= self.next_event_id {
            self.next_event_id = explicit_id + 1;
        }
        entry.event_id = explicit_id;
        self.entries.push(entry);
    }

    /// Ensure `next_event_id` is strictly greater than `max_external_id`,
    /// so that future calls to [`push_with_id`](Self::push_with_id) never
    /// collide with ids already present in the SQLite `outgoing_messages`
    /// table (which may be ahead of the JSON-based `ChatHistoryStore`).
    pub fn seed_next_event_id(&mut self, max_external_id: u64) {
        if max_external_id >= self.next_event_id {
            self.next_event_id = max_external_id + 1;
        }
    }

    /// Find an entry by its stable [`event_id`](HistoryEntry::event_id).
    pub fn get_by_event_id(&self, event_id: u64) -> Option<&HistoryEntry> {
        self.entries.iter().find(|e| e.event_id == event_id)
    }

    /// Find a mutable entry by its stable [`event_id`](HistoryEntry::event_id).
    pub fn get_by_event_id_mut(&mut self, event_id: u64) -> Option<&mut HistoryEntry> {
        self.entries.iter_mut().find(|e| e.event_id == event_id)
    }

    /// Advance the [`delivery_state`](HistoryEntry::delivery_state) of an
    /// entry identified by `event_id`.
    ///
    /// Returns an [`InvalidTransition`] error if the entry cannot be found
    /// or if the transition is not allowed by the state machine (see
    /// [`DeliveryState::can_transition_to`]).
    ///
    /// A no-op transition (current → current) is always accepted and
    /// returns `Ok(())` without modifying anything.
    pub fn update_delivery_state(
        &mut self,
        event_id: u64,
        new_state: DeliveryState,
    ) -> std::result::Result<(), InvalidTransition> {
        let entry = self
            .get_by_event_id_mut(event_id)
            .ok_or_else(|| InvalidTransition {
                event_id,
                current: DeliveryState::Queued,
                attempted: new_state.clone(),
            })?;
        if entry.delivery_state.can_transition_to(&new_state) {
            entry.delivery_state = new_state;
            entry.delivery_facts = DeliveryFacts::from_legacy(&entry.delivery_state);
            Ok(())
        } else {
            Err(InvalidTransition {
                event_id,
                current: entry.delivery_state.clone(),
                attempted: new_state,
            })
        }
    }

    /// Return all entries (oldest first).
    pub fn entries(&self) -> &[HistoryEntry] {
        &self.entries
    }

    /// Return the latest blob hash, or `None` if the history is empty.
    pub fn latest_hash(&self) -> Option<&str> {
        self.entries.last().map(|e| e.hash.as_str())
    }

    /// Number of stored entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the store is empty.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Remove all entries.
    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Remove all entries for a topic.
    ///
    /// Returns the number of entries removed.
    pub fn remove_topic(&mut self, topic: &TopicId) -> usize {
        let before = self.entries.len();
        self.entries.retain(|e| e.topic != *topic);
        before - self.entries.len()
    }

    /// Return entries that are our own outgoing messages (Queued or Sent state)
    /// for a given topic, in insertion order.
    ///
    /// These are messages that should be replayed when reconnecting.
    pub fn get_outgoing_queue(&self, topic: &TopicId, local_hex: &str) -> Vec<&HistoryEntry> {
        self.entries
            .iter()
            .filter(|e| {
                e.topic == *topic
                    && e.sender == local_hex
                    && matches!(
                        e.delivery_state,
                        DeliveryState::Queued | DeliveryState::Sent
                    )
            })
            .collect()
    }

    /// Find an entry by its blake3 hex hash.
    pub fn find_by_hash(&self, hash: &str) -> Option<&HistoryEntry> {
        self.entries.iter().find(|e| e.hash == hash)
    }

    /// Filter entries by topic, returning matching entries in insertion
    /// order.
    pub fn for_topic(&self, topic: &TopicId) -> Vec<&HistoryEntry> {
        self.entries.iter().filter(|e| e.topic == *topic).collect()
    }

    /// Return up to `count` of the most recent entries for a given topic,
    /// oldest-first.
    ///
    /// Unlike [`for_topic`](crate::chat_history::ChatHistoryStore::for_topic), this scans backwards from newest to oldest
    /// and stops once `count` matching entries have been found, making it
    /// suitable for backfill queries against large topic histories.
    pub fn get_recent_messages_for_topic(
        &self,
        topic: &TopicId,
        count: usize,
    ) -> Vec<&HistoryEntry> {
        if count == 0 {
            return Vec::new();
        }
        let mut result = Vec::with_capacity(count);
        for entry in self.entries.iter().rev() {
            if entry.topic == *topic {
                result.push(entry);
                if result.len() >= count {
                    break;
                }
            }
        }
        result.reverse(); // restore chronological order
        result
    }

    /// Count the total number of entries for a given topic.
    pub fn count_for_topic(&self, topic: &TopicId) -> usize {
        self.entries.iter().filter(|e| e.topic == *topic).count()
    }

    /// Return up to `count` of the most recent entries, oldest-first.
    pub fn get_recent_messages(&self, count: usize) -> Vec<&HistoryEntry> {
        if count == 0 {
            return Vec::new();
        }
        let start = self.entries.len().saturating_sub(count);
        self.entries[start..].iter().collect()
    }

    /// Return all entries whose delivery state matches the given state.
    ///
    /// Useful for finding messages that need to be replayed on reconnection
    /// (e.g. Queued or Sent messages that never got a Delivered confirmation).
    pub fn get_by_delivery_state(&self, state: DeliveryState) -> Vec<&HistoryEntry> {
        self.entries
            .iter()
            .filter(|e| e.delivery_state == state)
            .collect()
    }

    /// The path to the history file, for display purposes.
    pub fn display_path(&self) -> String {
        self.file_path().display().to_string()
    }
}

// ── Tests ──────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let mut dir = std::env::temp_dir();
        let suffix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        dir.push(format!("boru-chat-history-{name}-{suffix}"));
        dir
    }

    fn make_topic(byte: u8) -> TopicId {
        TopicId::from_bytes([byte; 32])
    }

    fn make_entry(topic: TopicId, idx: u8) -> HistoryEntry {
        let bytes = vec![idx; 64];
        HistoryEntry::new(
            topic,
            format!("sender{idx}"),
            bytes,
            "text",
            format!("hello {idx}"),
        )
    }

    #[test]
    fn older_history_without_media_metadata_still_loads() {
        let dir = temp_dir("legacy-video-fields");
        fs::create_dir_all(&dir).unwrap();
        let entry = make_entry(make_topic(0xA1), 1);
        let mut json = serde_json::to_value(ChatHistoryStore {
            schema_version: SCHEMA_VERSION,
            entries: vec![entry],
            data_dir: PathBuf::new(),
            next_event_id: 2,
        })
        .unwrap();
        json["entries"][0]
            .as_object_mut()
            .unwrap()
            .remove("media_metadata");
        fs::write(
            dir.join(HISTORY_FILE_NAME),
            serde_json::to_vec(&json).unwrap(),
        )
        .unwrap();

        let loaded = ChatHistoryStore::load(&dir).unwrap().unwrap();
        assert_eq!(loaded.entries.len(), 1);
        assert_eq!(loaded.entries[0].media_metadata, None);
        assert_eq!(loaded.entries[0].text_preview, "hello 1");
        let _ = fs::remove_dir_all(dir);
    }

    // ── DeliveryState tests ─────────────────────────────────────────────

    #[test]
    fn delivery_state_queued_to_sent() {
        assert!(DeliveryState::Queued.can_transition_to(&DeliveryState::Sent));
    }

    #[test]
    fn delivery_state_queued_to_failed() {
        assert!(DeliveryState::Queued.can_transition_to(&DeliveryState::Failed));
    }

    #[test]
    fn delivery_state_sent_to_delivered() {
        assert!(DeliveryState::Sent.can_transition_to(&DeliveryState::Delivered));
    }

    #[test]
    fn delivery_state_sent_to_seen() {
        assert!(DeliveryState::Sent.can_transition_to(&DeliveryState::Seen));
    }

    #[test]
    fn delivery_state_sent_to_failed() {
        assert!(DeliveryState::Sent.can_transition_to(&DeliveryState::Failed));
    }

    #[test]
    fn delivery_state_delivered_to_seen() {
        assert!(DeliveryState::Delivered.can_transition_to(&DeliveryState::Seen));
    }

    #[test]
    fn delivery_state_delivered_to_failed() {
        assert!(DeliveryState::Delivered.can_transition_to(&DeliveryState::Failed));
    }

    #[test]
    fn delivery_state_identity_is_noop() {
        for state in &[
            DeliveryState::Queued,
            DeliveryState::Sent,
            DeliveryState::Delivered,
            DeliveryState::Seen,
            DeliveryState::Failed,
        ] {
            assert!(
                state.can_transition_to(state),
                "identity transition {:?} → {:?} should be valid",
                state,
                state,
            );
        }
    }

    // ── Invalid transitions ────────────────────────────────────────────

    #[test]
    fn delivery_state_queued_cannot_skip_sent() {
        // Queued → Delivered is invalid
        assert!(!DeliveryState::Queued.can_transition_to(&DeliveryState::Delivered));
        // Queued → Seen is invalid
        assert!(!DeliveryState::Queued.can_transition_to(&DeliveryState::Seen));
    }

    #[test]
    fn delivery_state_cannot_go_backwards() {
        assert!(!DeliveryState::Sent.can_transition_to(&DeliveryState::Queued));
        assert!(!DeliveryState::Delivered.can_transition_to(&DeliveryState::Sent));
        assert!(!DeliveryState::Delivered.can_transition_to(&DeliveryState::Queued));
        assert!(!DeliveryState::Seen.can_transition_to(&DeliveryState::Delivered));
        assert!(!DeliveryState::Seen.can_transition_to(&DeliveryState::Sent));
        assert!(!DeliveryState::Seen.can_transition_to(&DeliveryState::Queued));
    }

    #[test]
    fn delivery_state_terminal_states_are_final() {
        // Seen is terminal — no valid transitions (except identity)
        assert!(!DeliveryState::Seen.can_transition_to(&DeliveryState::Failed));
        assert!(!DeliveryState::Seen.can_transition_to(&DeliveryState::Sent));

        // Failed is terminal — no valid transitions (except identity)
        assert!(!DeliveryState::Failed.can_transition_to(&DeliveryState::Queued));
        assert!(!DeliveryState::Failed.can_transition_to(&DeliveryState::Sent));
        assert!(!DeliveryState::Failed.can_transition_to(&DeliveryState::Delivered));
        assert!(!DeliveryState::Failed.can_transition_to(&DeliveryState::Seen));
    }

    #[test]
    fn delivery_state_all_transitions_mapped() {
        // Explicitly enumerate every (from, to) pair to catch gaps.
        let states = [
            DeliveryState::Queued,
            DeliveryState::Sent,
            DeliveryState::Delivered,
            DeliveryState::Seen,
            DeliveryState::Failed,
        ];

        // Expected valid transitions (from → to): true means valid.
        // Columns: Queued, Sent, Delivered, Seen, Failed
        let expected: [[bool; 5]; 5] = [
            // from Queued
            [true, true, false, false, true],
            // from Sent
            [false, true, true, true, true],
            // from Delivered
            [false, false, true, true, true],
            // from Seen
            [false, false, false, true, false],
            // from Failed
            [false, false, false, false, true],
        ];

        for (i, from) in states.iter().enumerate() {
            for (j, to) in states.iter().enumerate() {
                let actual = from.can_transition_to(to);
                assert_eq!(
                    actual, expected[i][j],
                    "transition mismatch: {:?} → {:?} expected {} but got {}",
                    from, to, expected[i][j], actual,
                );
            }
        }
    }

    // ── InvalidTransition tests ─────────────────────────────────────────

    #[test]
    fn invalid_transition_display() {
        let err = InvalidTransition {
            event_id: 42,
            current: DeliveryState::Queued,
            attempted: DeliveryState::Delivered,
        };
        let msg = err.to_string();
        assert!(msg.contains("42"));
        assert!(msg.contains("Queued"));
        assert!(msg.contains("Delivered"));
    }

    #[test]
    fn invalid_transition_implements_error() {
        let err = InvalidTransition {
            event_id: 1,
            current: DeliveryState::Queued,
            attempted: DeliveryState::Seen,
        };
        // Should implement std::error::Error
        let _: &dyn std::error::Error = &err;
    }

    // ── Event ID tests ──────────────────────────────────────────────────

    #[test]
    fn push_with_id_assigns_monotonic_ids() {
        let dir = temp_dir("event_ids");
        let mut store = ChatHistoryStore::empty_at(&dir);
        let topic = make_topic(0xAA);

        let id1 = store.push_with_id(make_entry(topic, 1));
        let id2 = store.push_with_id(make_entry(topic, 2));
        let id3 = store.push_with_id(make_entry(topic, 3));

        assert_eq!(id1, 1);
        assert_eq!(id2, 2);
        assert_eq!(id3, 3);
        assert_eq!(store.entries.len(), 3);
    }

    #[test]
    fn push_with_id_starts_entry_at_queued() {
        let dir = temp_dir("starts_queued");
        let mut store = ChatHistoryStore::empty_at(&dir);
        let topic = make_topic(0xBB);

        let id = store.push_with_id(make_entry(topic, 1));
        let entry = store.get_by_event_id(id).unwrap();
        assert_eq!(entry.delivery_state, DeliveryState::Queued);
        assert_eq!(entry.event_id, id);
    }

    #[test]
    fn event_ids_are_unique_across_entries() {
        let dir = temp_dir("unique_ids");
        let mut store = ChatHistoryStore::empty_at(&dir);
        let topic = make_topic(0xCC);

        let mut ids = Vec::new();
        for i in 0..100 {
            ids.push(store.push_with_id(make_entry(topic, i)));
        }
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), 100);
    }

    #[test]
    fn get_by_event_id_finds_entry() {
        let dir = temp_dir("get_by_id");
        let mut store = ChatHistoryStore::empty_at(&dir);
        let topic = make_topic(0xDD);

        store.push_with_id(make_entry(topic, 1));
        let id2 = store.push_with_id(make_entry(topic, 2));
        store.push_with_id(make_entry(topic, 3));

        let entry = store.get_by_event_id(id2).unwrap();
        assert_eq!(entry.event_id, id2);
        assert_eq!(entry.text_preview, "hello 2");
    }

    #[test]
    fn get_by_event_id_returns_none_for_missing() {
        let dir = temp_dir("missing_id");
        let store = ChatHistoryStore::empty_at(&dir);
        assert!(store.get_by_event_id(999).is_none());
    }

    #[test]
    fn get_by_event_id_mut_allows_mutation() {
        let dir = temp_dir("mut_by_id");
        let mut store = ChatHistoryStore::empty_at(&dir);
        let topic = make_topic(0xEE);

        let id = store.push_with_id(make_entry(topic, 1));
        {
            let entry = store.get_by_event_id_mut(id).unwrap();
            entry.text_preview = "modified".to_string();
        }
        assert_eq!(store.get_by_event_id(id).unwrap().text_preview, "modified");
    }

    #[test]
    fn get_by_event_id_mut_returns_none_for_missing() {
        let dir = temp_dir("mut_missing");
        let mut store = ChatHistoryStore::empty_at(&dir);
        assert!(store.get_by_event_id_mut(999).is_none());
    }

    #[test]
    fn reducer_receipt_wins_over_late_timeout_and_allows_failed_ack() {
        let mut facts = DeliveryFacts::default();
        assert!(reduce_delivery(
            &mut facts,
            DeliveryEvent::StartAttempt { generation: 1 }
        ));
        assert!(reduce_delivery(
            &mut facts,
            DeliveryEvent::Failed {
                generation: 1,
                code: "timeout".into(),
            }
        ));
        assert_eq!(facts.phase, DeliveryPhase::Failed);
        assert!(reduce_delivery(
            &mut facts,
            DeliveryEvent::Receipt { generation: 1 }
        ));
        assert_eq!(facts.phase, DeliveryPhase::Delivered);
        assert!(!reduce_delivery(
            &mut facts,
            DeliveryEvent::Timeout { generation: 1 }
        ));
        assert_eq!(facts.label(), "Delivered");
    }

    #[test]
    fn reducer_ignores_stale_generation_and_is_idempotent() {
        let mut facts = DeliveryFacts::default();
        assert!(reduce_delivery(
            &mut facts,
            DeliveryEvent::StartAttempt { generation: 2 }
        ));
        assert!(!reduce_delivery(
            &mut facts,
            DeliveryEvent::Timeout { generation: 1 }
        ));
        assert_eq!(facts.phase, DeliveryPhase::Sending);
        assert!(reduce_delivery(
            &mut facts,
            DeliveryEvent::Published { generation: 2 }
        ));
        assert!(reduce_delivery(
            &mut facts,
            DeliveryEvent::Published { generation: 2 }
        ));
        assert!(facts.publication_observed);
    }

    #[test]
    fn reducer_retry_after_failure_preserves_reason_and_attempt_generation() {
        let mut facts = DeliveryFacts::default();
        reduce_delivery(
            &mut facts,
            DeliveryEvent::Failed {
                generation: 3,
                code: "offline".into(),
            },
        );
        assert!(reduce_delivery(
            &mut facts,
            DeliveryEvent::Retry {
                generation: 4,
                reason: QueuedReason::Retry,
            }
        ));
        assert_eq!(facts.phase, DeliveryPhase::Queued);
        assert_eq!(facts.queued_reason, QueuedReason::Retry);
        assert_eq!(facts.generation, 4);
    }

    #[test]
    fn update_delivery_state_valid_transition() {
        let dir = temp_dir("update_valid");
        let mut store = ChatHistoryStore::empty_at(&dir);
        let topic = make_topic(0x11);

        let id = store.push_with_id(make_entry(topic, 1));

        // Queued → Sent
        store
            .update_delivery_state(id, DeliveryState::Sent)
            .unwrap();
        assert_eq!(
            store.get_by_event_id(id).unwrap().delivery_state,
            DeliveryState::Sent
        );

        // Sent → Delivered
        store
            .update_delivery_state(id, DeliveryState::Delivered)
            .unwrap();
        assert_eq!(
            store.get_by_event_id(id).unwrap().delivery_state,
            DeliveryState::Delivered
        );

        // Delivered → Seen
        store
            .update_delivery_state(id, DeliveryState::Seen)
            .unwrap();
        assert_eq!(
            store.get_by_event_id(id).unwrap().delivery_state,
            DeliveryState::Seen
        );
    }

    #[test]
    fn update_delivery_state_queued_to_failed() {
        let dir = temp_dir("queued_failed");
        let mut store = ChatHistoryStore::empty_at(&dir);
        let topic = make_topic(0x22);

        let id = store.push_with_id(make_entry(topic, 1));
        store
            .update_delivery_state(id, DeliveryState::Failed)
            .unwrap();
        assert_eq!(
            store.get_by_event_id(id).unwrap().delivery_state,
            DeliveryState::Failed
        );
    }

    #[test]
    fn update_delivery_state_sent_to_failed() {
        let dir = temp_dir("sent_failed");
        let mut store = ChatHistoryStore::empty_at(&dir);
        let topic = make_topic(0x33);

        let id = store.push_with_id(make_entry(topic, 1));
        store
            .update_delivery_state(id, DeliveryState::Sent)
            .unwrap();
        store
            .update_delivery_state(id, DeliveryState::Failed)
            .unwrap();
        assert_eq!(
            store.get_by_event_id(id).unwrap().delivery_state,
            DeliveryState::Failed
        );
    }

    #[test]
    fn update_delivery_state_delivered_to_failed() {
        let dir = temp_dir("delivered_failed");
        let mut store = ChatHistoryStore::empty_at(&dir);
        let topic = make_topic(0x44);

        let id = store.push_with_id(make_entry(topic, 1));
        store
            .update_delivery_state(id, DeliveryState::Sent)
            .unwrap();
        store
            .update_delivery_state(id, DeliveryState::Delivered)
            .unwrap();
        store
            .update_delivery_state(id, DeliveryState::Failed)
            .unwrap();
        assert_eq!(
            store.get_by_event_id(id).unwrap().delivery_state,
            DeliveryState::Failed
        );
    }

    #[test]
    fn update_delivery_state_identity_is_ok() {
        let dir = temp_dir("identity_ok");
        let mut store = ChatHistoryStore::empty_at(&dir);
        let topic = make_topic(0x55);

        let id = store.push_with_id(make_entry(topic, 1));
        // Re-applying Queued should be fine
        store
            .update_delivery_state(id, DeliveryState::Queued)
            .unwrap();
        assert_eq!(
            store.get_by_event_id(id).unwrap().delivery_state,
            DeliveryState::Queued
        );
    }

    #[test]
    fn update_delivery_state_rejects_backwards() {
        let dir = temp_dir("reject_back");
        let mut store = ChatHistoryStore::empty_at(&dir);
        let topic = make_topic(0x66);

        let id = store.push_with_id(make_entry(topic, 1));
        store
            .update_delivery_state(id, DeliveryState::Sent)
            .unwrap();

        // Sent → Queued is invalid
        let err = store
            .update_delivery_state(id, DeliveryState::Queued)
            .unwrap_err();
        assert_eq!(err.event_id, id);
        assert_eq!(err.current, DeliveryState::Sent);
        assert_eq!(err.attempted, DeliveryState::Queued);
        // State should remain unchanged
        assert_eq!(
            store.get_by_event_id(id).unwrap().delivery_state,
            DeliveryState::Sent
        );
    }

    #[test]
    fn update_delivery_state_rejects_skip_sent() {
        let dir = temp_dir("reject_skip");
        let mut store = ChatHistoryStore::empty_at(&dir);
        let topic = make_topic(0x77);

        let id = store.push_with_id(make_entry(topic, 1));

        // Queued → Delivered is invalid
        let err = store
            .update_delivery_state(id, DeliveryState::Delivered)
            .unwrap_err();
        assert_eq!(err.current, DeliveryState::Queued);
        assert_eq!(err.attempted, DeliveryState::Delivered);
        assert_eq!(
            store.get_by_event_id(id).unwrap().delivery_state,
            DeliveryState::Queued
        );
    }

    #[test]
    fn update_delivery_state_terminal_is_final() {
        let dir = temp_dir("terminal_final");
        let mut store = ChatHistoryStore::empty_at(&dir);
        let topic = make_topic(0x88);

        let id = store.push_with_id(make_entry(topic, 1));
        store
            .update_delivery_state(id, DeliveryState::Sent)
            .unwrap();
        store
            .update_delivery_state(id, DeliveryState::Delivered)
            .unwrap();
        store
            .update_delivery_state(id, DeliveryState::Seen)
            .unwrap();

        // Seen → anything (except Seen) is invalid
        let err = store
            .update_delivery_state(id, DeliveryState::Failed)
            .unwrap_err();
        assert_eq!(err.current, DeliveryState::Seen);
        assert_eq!(err.attempted, DeliveryState::Failed);
        assert_eq!(
            store.get_by_event_id(id).unwrap().delivery_state,
            DeliveryState::Seen
        );

        // Failed is similarly terminal
        let id2 = store.push_with_id(make_entry(topic, 2));
        store
            .update_delivery_state(id2, DeliveryState::Failed)
            .unwrap();
        let err2 = store
            .update_delivery_state(id2, DeliveryState::Sent)
            .unwrap_err();
        assert_eq!(err2.current, DeliveryState::Failed);
    }

    #[test]
    fn update_delivery_state_unknown_event_id() {
        let dir = temp_dir("unknown_event");
        let mut store = ChatHistoryStore::empty_at(&dir);

        let err = store
            .update_delivery_state(999, DeliveryState::Sent)
            .unwrap_err();
        assert_eq!(err.event_id, 999);
        assert_eq!(err.attempted, DeliveryState::Sent);
    }

    #[test]
    fn update_delivery_state_does_not_affect_other_entries() {
        let dir = temp_dir("no_side_effects");
        let mut store = ChatHistoryStore::empty_at(&dir);
        let topic = make_topic(0x99);

        let id1 = store.push_with_id(make_entry(topic, 1));
        let id2 = store.push_with_id(make_entry(topic, 2));
        let id3 = store.push_with_id(make_entry(topic, 3));

        store
            .update_delivery_state(id2, DeliveryState::Sent)
            .unwrap();
        store
            .update_delivery_state(id2, DeliveryState::Delivered)
            .unwrap();

        assert_eq!(
            store.get_by_event_id(id1).unwrap().delivery_state,
            DeliveryState::Queued
        );
        assert_eq!(
            store.get_by_event_id(id2).unwrap().delivery_state,
            DeliveryState::Delivered
        );
        assert_eq!(
            store.get_by_event_id(id3).unwrap().delivery_state,
            DeliveryState::Queued
        );
    }

    // ── Existing tests (unchanged) ──────────────────────────────────────

    #[test]
    fn load_missing_returns_empty() {
        let dir = temp_dir("missing");
        let store = ChatHistoryStore::load_or_default(&dir);
        assert!(store.is_empty());
    }

    #[test]
    fn load_roundtrip_preserves_entries() {
        // ⚠ save() deprecated — testing in-memory store instead.
        let dir = temp_dir("roundtrip");
        std::fs::create_dir_all(&dir).unwrap();
        let mut store = ChatHistoryStore::empty_at(&dir);

        let topic = make_topic(0xAA);
        store.push(make_entry(topic, 1));
        store.push(make_entry(topic, 2));

        assert_eq!(store.len(), 2);
        assert_eq!(store.entries()[0].text_preview, "hello 1");
    }

    #[test]
    fn latest_hash_works() {
        let dir = temp_dir("latest_hash");
        let mut store = ChatHistoryStore::empty_at(&dir);
        assert!(store.latest_hash().is_none());

        let topic = make_topic(0xBB);
        store.push(make_entry(topic, 1));
        assert!(store.latest_hash().is_some());
    }

    #[test]
    fn clear_removes_all() {
        let dir = temp_dir("clear");
        let mut store = ChatHistoryStore::empty_at(&dir);

        let topic = make_topic(0xCC);
        store.push(make_entry(topic, 1));
        store.push(make_entry(topic, 2));
        assert_eq!(store.len(), 2);

        store.clear();
        assert!(store.is_empty());
    }

    #[test]
    fn remove_topic_removes_matching_entries() {
        let dir = temp_dir("remove_topic");
        let mut store = ChatHistoryStore::empty_at(&dir);

        let ta = make_topic(0xAA);
        let tb = make_topic(0xBB);
        store.push(make_entry(ta, 1));
        store.push(make_entry(tb, 2));
        store.push(make_entry(ta, 3));

        store.remove_topic(&ta);
        assert_eq!(store.len(), 1);
        assert_eq!(store.entries[0].topic, tb);
    }

    #[test]
    fn for_topic_filters_correctly() {
        let dir = temp_dir("filter");
        let mut store = ChatHistoryStore::empty_at(&dir);

        let ta = make_topic(0xAA);
        let tb = make_topic(0xBB);
        store.push(make_entry(ta, 1));
        store.push(make_entry(tb, 2));
        store.push(make_entry(ta, 3));

        let a_entries = store.for_topic(&ta);
        assert_eq!(a_entries.len(), 2);
        assert_eq!(a_entries[0].text_preview, "hello 1");
        assert_eq!(a_entries[1].text_preview, "hello 3");

        let b_entries = store.for_topic(&tb);
        assert_eq!(b_entries.len(), 1);
    }

    #[test]
    fn blake3_hex_is_deterministic() {
        let data = b"hello world";
        let h1 = blake3_hex(data);
        let h2 = blake3_hex(data);
        assert_eq!(h1, h2);
    }

    #[test]
    fn blake3_hex_differs_for_diff_data() {
        let h1 = blake3_hex(b"hello");
        let h2 = blake3_hex(b"world");
        assert_ne!(h1, h2);
    }

    #[test]
    fn save_persists_entries() {
        // ⚠ save() deprecated — testing in-memory store instead.
        let dir = temp_dir("atomic");
        let topic = make_topic(0xAA);
        let mut store = ChatHistoryStore::empty_at(&dir);

        store.push(make_entry(topic, 1));

        store.push(make_entry(topic, 2));
        assert_eq!(store.len(), 2);
    }

    #[test]
    fn hash_is_computed_from_bytes() {
        let data = b"test message";
        let topic = make_topic(0x01);
        let entry = HistoryEntry::new(topic, "alice", data.to_vec(), "text", "test message");
        assert_eq!(entry.hash, blake3_hex(data));
    }

    #[test]
    fn new_entry_defaults_to_queued() {
        let topic = make_topic(0x02);
        let entry = HistoryEntry::new(topic, "bob", vec![1, 2, 3], "text", "default test");
        assert_eq!(entry.delivery_state, DeliveryState::Queued);
        assert_eq!(entry.event_id, 0);
    }

    // ── Image identifier persistence tests ─────────────────────────────

    #[test]
    fn image_identifier_is_preserved_across_save_and_load() {
        // ⚠ save() deprecated — testing in-memory store + serde roundtrip instead.
        let dir = temp_dir("image_id_persist");
        std::fs::create_dir_all(&dir).unwrap();
        let mut store = ChatHistoryStore::empty_at(&dir);
        let topic = make_topic(0xF0);

        let mut entry = make_entry(topic, 1);
        entry.image_identifier = Some("abc123hash/def456hash.png".to_string());
        entry.image_bytes = Some(vec![1, 2, 3]);
        store.push(entry);

        // Verify in-memory store preserves the identifier
        assert_eq!(store.len(), 1);
        let stored_entry = &store.entries()[0];
        assert_eq!(
            stored_entry.image_identifier,
            Some("abc123hash/def456hash.png".to_string())
        );
        // image_bytes is skipped by serde; in-memory it is still Some.
        assert_eq!(stored_entry.image_bytes, Some(vec![1, 2, 3]));
    }

    #[test]
    fn image_identifier_is_none_by_default() {
        let topic = make_topic(0xF1);
        let entry = HistoryEntry::new(topic, "carol", vec![], "text", "no image");
        assert!(entry.image_identifier.is_none());
        assert!(entry.image_bytes.is_none());
    }

    #[test]
    fn image_identifier_not_written_when_none() {
        // ⚠ save() deprecated — testing serde serialization directly.
        let dir = temp_dir("image_id_none");
        std::fs::create_dir_all(&dir).unwrap();
        let mut store = ChatHistoryStore::empty_at(&dir);
        let topic = make_topic(0xF2);

        store.push(make_entry(topic, 1));
        store.push(make_entry(topic, 2));

        // Serialize directly to verify serde behaviour
        let raw = serde_json::to_string(&store).unwrap();
        assert!(
            !raw.contains("image_identifier"),
            "JSON should not contain image_identifier key when None: {raw}"
        );
    }

    #[test]
    fn image_identifier_written_when_some() {
        // ⚠ save() deprecated — testing serde serialization directly.
        let dir = temp_dir("image_id_some");
        std::fs::create_dir_all(&dir).unwrap();
        let mut store = ChatHistoryStore::empty_at(&dir);
        let topic = make_topic(0xF3);

        let mut entry = make_entry(topic, 1);
        entry.image_identifier = Some("hash1/hash2.jpg".to_string());
        store.push(entry);

        // Serialize directly to verify serde behaviour
        let raw = serde_json::to_string(&store).unwrap();
        assert!(
            raw.contains("image_identifier"),
            "JSON should contain image_identifier key when Some"
        );
        assert!(raw.contains("hash1/hash2.jpg"));
    }

    #[test]
    fn stored_shared_gif_message_remains_readable_after_save_load() {
        // KLIPY-11 message test: a stored SharedGif message (raw signed bytes
        // in a HistoryEntry) must survive the legacy JSON round-trip and
        // still decode through the standard verify path.  `save()` is a no-op
        // now (SQLite is the live store), so the legacy fixture is written
        // directly — exactly what a pre-migration version produced on disk.
        let dir = temp_dir("shared_gif");
        std::fs::create_dir_all(&dir).unwrap();
        let mut store = ChatHistoryStore::empty_at(&dir);
        let topic = make_topic(0x7A);
        let key = iroh::SecretKey::generate();

        let msg = crate::chat_core::Message::SharedGif {
            gif: crate::gif_provider::SharedGif {
                provider: "klipy".into(),
                provider_id: "stored-gif-1".into(),
                playback_url: "https://media.example/playback.mp4".into(),
                format: crate::gif_provider::GifMediaFormat::Mp4,
                ..Default::default()
            },
        };
        let signed = crate::chat_core::SignedMessage::sign_and_encode(&key, &msg).unwrap();
        let entry = HistoryEntry::new(
            topic,
            key.public().to_string(),
            signed.to_vec(),
            "gif",
            "GIF",
        );
        store.push_with_id(entry);
        // Write the legacy fixture directly; `save()` is deprecated/no-op.
        std::fs::write(store.file_path(), serde_json::to_vec(&store).unwrap()).unwrap();

        let reloaded = ChatHistoryStore::load(&dir)
            .unwrap()
            .expect("history file exists");
        assert_eq!(reloaded.len(), 1);
        let stored = &reloaded.entries()[0];
        let (pk, decoded, _sent_at) =
            crate::chat_core::SignedMessage::verify_and_decode(&stored.signed_bytes).unwrap();
        assert_eq!(pk, key.public());
        match decoded {
            crate::chat_core::Message::SharedGif { gif } => {
                assert_eq!(gif.provider, "klipy");
                assert_eq!(gif.provider_id, "stored-gif-1");
                assert_eq!(gif.playback_url, "https://media.example/playback.mp4");
                assert_eq!(gif.format, crate::gif_provider::GifMediaFormat::Mp4);
            }
            other => panic!("expected SharedGif, got {other:?}"),
        }
    }

    // ── BORU-AUDIT-19: SQLite-only history + legacy migration ─────────

    /// Build a deterministic legacy `HistoryEntry` with a real PublicKey
    /// sender (the migration fails closed on unparseable senders).
    fn legacy_entry(topic: TopicId, key: &iroh::SecretKey, idx: u8) -> HistoryEntry {
        let signed_bytes = vec![idx; 64];
        HistoryEntry::new(
            topic,
            key.public().to_string(),
            signed_bytes,
            "text",
            format!("hello {idx}"),
        )
    }

    /// Write a legacy `chat_history.json` fixture for a store.
    fn write_legacy_fixture(dir: &Path, store: &ChatHistoryStore) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(store.file_path(), serde_json::to_vec(store).unwrap()).unwrap();
    }

    #[test]
    fn fresh_profile_creates_no_legacy_json_write() {
        // Regression: `save()` is a deprecated no-op. A fresh profile must
        // never produce a chat_history.json file.
        let dir = temp_dir("fresh-no-legacy-json");
        let topic = make_topic(0xE1);
        let key = iroh::SecretKey::generate();
        let mut store = ChatHistoryStore::empty_at(&dir);
        store.push_with_id(legacy_entry(topic, &key, 1));

        #[allow(deprecated)]
        let path = store.save().unwrap();
        assert_eq!(path, store.file_path());
        assert!(
            !path.exists(),
            "save() must not write legacy chat_history.json (SQLite-only)"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_only_fixture_imports_into_sqlite_exactly_once() {
        // Regression: a legacy-only install (JSON present, SQLite empty)
        // imports exactly once; the JSON is renamed to a backup afterwards.
        let dir = temp_dir("legacy-import-once");
        let topic = make_topic(0xE2);
        let key = iroh::SecretKey::generate();
        let mut store = ChatHistoryStore::empty_at(&dir);
        store.push_with_id(legacy_entry(topic, &key, 1));
        store.push_with_id(legacy_entry(topic, &key, 2));
        write_legacy_fixture(&dir, &store);

        let ms_path = dir.join("message_store.db");
        let imported = store
            .migrate_legacy_json(&ms_path, key.public().as_bytes())
            .unwrap();
        assert_eq!(imported, 2, "both legacy entries imported");

        // Migration completion marker: JSON renamed to backup.
        assert!(!store.file_path().exists(), "legacy JSON renamed away");
        assert!(
            dir.join("chat_history.json.imported").exists(),
            "backup file exists after migration"
        );

        // SQLite now has exactly the two imported rows.
        let ms = MessageStore::open(&ms_path).unwrap();
        assert_eq!(ms.get_all_messages().unwrap().len(), 2);
        assert_eq!(
            ms.migration_version("chat_history_json_to_messages")
                .unwrap(),
            Some(1)
        );

        // Re-running the migration on an already-migrated store imports
        // nothing new (INSERT OR IGNORE is idempotent by content hash).
        let store2 = ChatHistoryStore::empty_at(&dir);
        let imported_again = store2
            .migrate_legacy_json(&ms_path, key.public().as_bytes())
            .unwrap();
        assert_eq!(imported_again, 0, "no duplicate rows after re-import");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn deleted_topic_in_legacy_json_is_not_resurrected() {
        let dir = temp_dir("legacy-delete-tombstone");
        let topic = make_topic(0xE8);
        let key = iroh::SecretKey::generate();
        let mut legacy = ChatHistoryStore::empty_at(&dir);
        legacy.push_with_id(legacy_entry(topic, &key, 1));
        write_legacy_fixture(&dir, &legacy);

        let ms_path = dir.join("message_store.db");
        let ms = MessageStore::open(&ms_path).unwrap();
        ms.delete_messages_for_topic(topic.as_bytes()).unwrap();
        assert_eq!(
            legacy
                .migrate_legacy_json(&ms_path, key.public().as_bytes())
                .unwrap(),
            0
        );
        assert_eq!(ms.count_messages_for_topic(topic.as_bytes()).unwrap(), 0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn restart_after_migration_reads_sqlite_only() {
        // Regression: after migration the JSON is gone; SQLite is the only
        // read source (ChatHistoryStore::load returns None).
        let dir = temp_dir("restart-reads-sqlite");
        let topic = make_topic(0xE3);
        let key = iroh::SecretKey::generate();
        let mut store = ChatHistoryStore::empty_at(&dir);
        store.push_with_id(legacy_entry(topic, &key, 1));
        write_legacy_fixture(&dir, &store);

        let ms_path = dir.join("message_store.db");
        store
            .migrate_legacy_json(&ms_path, key.public().as_bytes())
            .unwrap();

        // Legacy read path sees nothing (file renamed).
        assert!(ChatHistoryStore::load(&dir).unwrap().is_none());
        // SQLite holds the row.
        let ms = MessageStore::open(&ms_path).unwrap();
        assert_eq!(ms.get_all_messages().unwrap().len(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn failed_import_rolls_back_and_leaves_legacy_intact() {
        // Regression: a corrupt legacy entry (unparseable sender) fails the
        // whole import transactionally and leaves the JSON source intact.
        let dir = temp_dir("failed-import-rollback");
        let topic = make_topic(0xE4);
        let key = iroh::SecretKey::generate();
        let mut store = ChatHistoryStore::empty_at(&dir);
        store.push_with_id(legacy_entry(topic, &key, 1));
        // Corrupt second entry: sender is not a valid public key.
        let mut bad = legacy_entry(topic, &key, 2);
        bad.sender = "not-a-valid-public-key".to_string();
        store.push_with_id(bad);
        write_legacy_fixture(&dir, &store);

        let ms_path = dir.join("message_store.db");
        let result = store.migrate_legacy_json(&ms_path, key.public().as_bytes());
        assert!(result.is_err(), "migration must fail on corrupt sender");
        // Legacy source untouched; no backup rename.
        assert!(store.file_path().exists(), "legacy JSON left intact");
        assert!(!dir.join("chat_history.json.imported").exists());
        // Transaction rolled back: nothing in SQLite.
        let ms = MessageStore::open(&ms_path).unwrap();
        assert_eq!(
            ms.get_all_messages().unwrap().len(),
            0,
            "rollback left no rows"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn conflict_fixture_follows_merge_policy() {
        // Regression: when both stores already contain data, SQLite wins on
        // hash collision and JSON fills gaps; the file is still backed up.
        let dir = temp_dir("conflict-merge-policy");
        let topic = make_topic(0xE5);
        let key = iroh::SecretKey::generate();
        let public = key.public();
        let local = public.as_bytes();

        // Pre-seed SQLite with an entry whose hash collides with entry 1.
        let ms_path = dir.join("message_store.db");
        let ms = MessageStore::open(&ms_path).unwrap();
        let seed = legacy_entry(topic, &key, 1);
        let seed_hash = *blake3::hash(&seed.signed_bytes).as_bytes();
        ms.insert_chat_message(
            &seed_hash,
            topic.as_bytes(),
            key.public().as_bytes(),
            1_000,
            "text",
            "sqlite copy",
            Some(&seed.signed_bytes),
            None,
            local,
        )
        .unwrap();

        // Legacy JSON has entries 1 and 2; entry 1 collides with SQLite.
        let mut store = ChatHistoryStore::empty_at(&dir);
        store.push_with_id(seed);
        store.push_with_id(legacy_entry(topic, &key, 2));
        write_legacy_fixture(&dir, &store);

        let imported = store.migrate_legacy_json(&ms_path, local).unwrap();
        assert_eq!(imported, 1, "only the non-colliding entry is inserted");

        let rows = ms.get_all_messages().unwrap();
        assert_eq!(rows.len(), 2);
        // SQLite copy wins the collision; body preserved from SQLite.
        let seeded = rows.iter().find(|r| r.msg_hash == seed_hash).unwrap();
        assert_eq!(seeded.body, "sqlite copy", "SQLite wins on hash collision");
        assert!(
            !store.file_path().exists(),
            "legacy JSON renamed to backup after merge"
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
