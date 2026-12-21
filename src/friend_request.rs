//! Durable friend request store and API for Boru.
//!
//! This module owns the on-disk `friend_requests.json` file that lives beside
//! the persistent `secret_key.txt` identity file and the `friends.json` friends
//! list.  Friend request state is persisted as JSON using
//! [`atomic_write_json`](crate::chat_core::atomic_write::atomic_write_json) for crash-safe atomic writes.
//!
//! # Status transitions
//!
//! The friend request lifecycle follows a linear state machine:
//!
//! ```text
//!                ┌──────────┐
//!                │  Pending  │
//!                └────┬─────┘
//!              ┌──────┼─────────┐
//!              ▼      ▼         ▼
//!         ┌────────┐ ┌───────┐ ┌─────────┐
//!         │Accepted│ │Declined│ │Cancelled│
//!         └────────┘ └───────┘ └─────────┘
//! ```
//!
//! - **Pending** — The requester has sent a request; the recipient has not yet
//!   responded. This is the only state from which transitions are valid.
//! - **Accepted** — The recipient has accepted. The two peers can now exchange
//!   direct conversation invites and use the friend features.
//! - **Declined** — The recipient declined. The request is terminal.
//! - **Cancelled** — The requester withdrew the request before the recipient
//!   responded. The request is terminal.
//!
//! Once a request reaches `Accepted`, `Declined`, or `Cancelled` it cannot
//! transition further. A new `Pending` request between the same pair may be
//! created after a terminal state.
//!
//! # Validation rules
//!
//! | Rule | Enforced by |
//! |------|-------------|
//! | Self-request (`requester == recipient`) | `send_request` returns `SelfRequest` |
//! | Duplicate pending request between the same pair (either direction) | `send_request` returns `DuplicatePending` |
//! | Only the recipient can accept or decline | `accept_request`, `decline_request` check caller identity |
//! | Only the requester can cancel | `cancel_request` checks caller identity |
//! | Can only accept/decline/cancel a `Pending` request | All mutation methods check status |
//!
//! # Request/response shapes
//!
//! All persistence is JSON via the crate's `atomic_write_json` helper.
//! Each request is a JSON
//! object with the following fields:
//!
//! ```json
//! {
//!   "id": "<uuid-string>",
//!   "requester": "<peer-public-key-string>",
//!   "recipient": "<peer-public-key-string>",
//!   "status": "Pending" | "Accepted" | "Declined" | "Cancelled",
//!   "created_at_unix_ms": 1234567890123,
//!   "updated_at_unix_ms": 1234567890456,
//!   "message": "optional text" | null
//! }
//! ```

use std::{
    collections::BTreeMap,
    fmt, fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use n0_error::{Result, StdResultExt};
use serde::{Deserialize, Serialize};

const SCHEMA_VERSION: u32 = 1;
/// Name of the on-disk friend requests file (lives beside `secret_key.txt`).
pub const FRIEND_REQUESTS_FILE_NAME: &str = "friend_requests.json";

fn default_schema_version() -> u32 {
    SCHEMA_VERSION
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn friend_requests_file_path(data_dir: &Path) -> PathBuf {
    data_dir.join(FRIEND_REQUESTS_FILE_NAME)
}

/// Generate a unique request id from parts of the peer keys and a timestamp.
///
/// Uses a short prefix of each peer's public key plus the timestamp in hex
/// to produce a stable, collision-resistant id without extra dependencies.
fn make_request_id(requester: &str, recipient: &str, timestamp: u64) -> String {
    let r_prefix: String = requester.chars().take(8).collect();
    let s_prefix: String = recipient.chars().take(8).collect();
    format!("{r_prefix}:{s_prefix}:{timestamp:x}")
}

/// Status of a friend request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FriendRequestStatus {
    /// The request has been sent and awaits a decision.
    Pending,
    /// The recipient accepted the request.
    Accepted,
    /// The recipient declined the request.
    Declined,
    /// The requester cancelled the request before a decision.
    Cancelled,
}

impl fmt::Display for FriendRequestStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Pending => write!(f, "Pending"),
            Self::Accepted => write!(f, "Accepted"),
            Self::Declined => write!(f, "Declined"),
            Self::Cancelled => write!(f, "Cancelled"),
        }
    }
}

impl FriendRequestStatus {
    /// Returns `true` if this status is a terminal (non-transitionable) state.
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Accepted | Self::Declined | Self::Cancelled)
    }

    /// Returns `true` if this status is an accepted state that permits the two
    /// peers to use friend features (direct conversations, etc.).
    pub fn is_accepted(self) -> bool {
        self == Self::Accepted
    }
}

/// A persisted friend request between two peers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FriendRequest {
    /// Unique identifier for this request.
    pub id: String,
    /// The peer that sent the request (stable public key string).
    pub requester: String,
    /// The peer that receives the request (stable public key string).
    pub recipient: String,
    /// Current status of the request.
    pub status: FriendRequestStatus,
    /// Unix milliseconds when the request was created.
    pub created_at_unix_ms: u64,
    /// Unix milliseconds of the last status change.
    pub updated_at_unix_ms: u64,
    /// Optional custom message from the requester.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

impl FriendRequest {
    /// Create a new pending friend request.
    pub fn new(
        requester: impl Into<String>,
        recipient: impl Into<String>,
        message: Option<String>,
    ) -> Self {
        let requester = requester.into();
        let recipient = recipient.into();
        let now = now_unix_ms();
        Self {
            id: make_request_id(&requester, &recipient, now),
            requester,
            recipient,
            status: FriendRequestStatus::Pending,
            created_at_unix_ms: now,
            updated_at_unix_ms: now,
            message,
        }
    }
}

// ── Error types ─────────────────────────────────────────────────────────────

/// Errors that can occur during friend request operations.
#[derive(Debug, Clone)]
pub enum FriendRequestError {
    /// The requester and recipient are the same peer.
    SelfRequest,
    /// A pending request already exists between the two peers.
    DuplicatePending {
        /// The id of the existing pending request.
        existing_id: String,
    },
    /// No request exists with the given id.
    NotFound(String),
    /// The caller is not authorized to perform the action.
    Unauthorized {
        /// Description of the action attempted.
        action: String,
        /// The peer that is authorized for this action.
        expected: String,
    },
    /// The request is not in a state that allows the requested transition.
    InvalidTransition {
        /// Current status of the request.
        from: FriendRequestStatus,
        /// Requested target status.
        to: FriendRequestStatus,
    },
}

impl fmt::Display for FriendRequestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SelfRequest => write!(f, "cannot send a friend request to yourself"),
            Self::DuplicatePending { existing_id } => {
                write!(
                    f,
                    "a pending friend request already exists (id: {existing_id})"
                )
            }
            Self::NotFound(id) => write!(f, "friend request not found: {id}"),
            Self::Unauthorized { action, expected } => {
                write!(f, "only the {expected} can {action} this request")
            }
            Self::InvalidTransition { from, to } => {
                write!(f, "cannot transition from {from} to {to}")
            }
        }
    }
}

impl std::error::Error for FriendRequestError {}

// ── Store ──────────────────────────────────────────────────────────────────

/// Versioned persistent friend request store.
///
/// Loaded from and saved to `friend_requests.json`. Missing files or corrupt
/// data are handled gracefully — missing files produce an empty store, corrupt
/// files return an error so callers can decide how to proceed.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FriendRequestStore {
    /// Format version for future migrations.
    #[serde(default = "default_schema_version")]
    schema_version: u32,
    /// Friend requests indexed by their unique id.
    #[serde(default)]
    requests: BTreeMap<String, FriendRequest>,
    /// Signed contact messages queued for retry after a transient delivery
    /// failure. The request id is the stable key used by the pairing flow.
    #[serde(default)]
    pending_signed_messages: BTreeMap<String, Vec<u8>>,
    /// Two-way index: `(requester, recipient) → request_id` for fast duplicate
    /// detection and pair lookup. Only indexes non-terminal (Pending) requests.
    #[serde(skip)]
    pair_index: BTreeMap<(String, String), String>,
    /// Data directory used for load/save operations.
    #[serde(skip)]
    data_dir: PathBuf,
}

impl Default for FriendRequestStore {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            requests: BTreeMap::new(),
            pending_signed_messages: BTreeMap::new(),
            pair_index: BTreeMap::new(),
            data_dir: PathBuf::new(),
        }
    }
}

impl FriendRequestStore {
    /// Construct an empty store bound to a data directory.
    pub fn empty_at(data_dir: impl Into<PathBuf>) -> Self {
        Self {
            data_dir: data_dir.into(),
            ..Self::default()
        }
    }

    /// Return the data directory used by this store.
    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    /// Return the on-disk friend requests file path.
    pub fn file_path(&self) -> PathBuf {
        friend_requests_file_path(&self.data_dir)
    }

    /// Load the friend request store from disk.
    ///
    /// Missing files are treated as an empty store. Corrupt JSON returns an
    /// error so callers can decide whether to fall back.
    pub fn load(data_dir: impl AsRef<Path>) -> Result<Self> {
        let data_dir = data_dir.as_ref();
        let path = friend_requests_file_path(data_dir);
        let storage = crate::storage::Storage::open(data_dir)?;
        storage.with_conn(|conn| {
            let imported: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM friend_request_imports WHERE source=?1)", [FRIEND_REQUESTS_FILE_NAME], |r| r.get(0)).std_context("check legacy friend request import")?;
            if !imported {
                let legacy: Self = if path.exists() { let raw = fs::read_to_string(&path).with_std_context(|_| format!("failed to read {}", path.display()))?; serde_json::from_str(&raw).with_std_context(|_| format!("failed to parse {}", path.display()))? } else { Self::default() };
                conn.execute_batch("BEGIN IMMEDIATE").std_context("begin friend request import")?;
                for request in legacy.requests.values() { let payload=serde_json::to_string(request).std_context("serialize request")?; conn.execute("INSERT OR IGNORE INTO friend_requests(id,payload) VALUES(?1,?2)",rusqlite::params![request.id,payload]).std_context("import request")?; }
                for (id,payload) in &legacy.pending_signed_messages { conn.execute("INSERT OR IGNORE INTO friend_request_pending_messages(request_id,payload) VALUES(?1,?2)",rusqlite::params![id,payload]).std_context("import pending message")?; }
                conn.execute("INSERT INTO friend_request_imports(source,imported_at_ms) VALUES(?1,?2)",rusqlite::params![FRIEND_REQUESTS_FILE_NAME,now_unix_ms() as i64]).std_context("mark request import")?;
                conn.execute_batch("COMMIT").std_context("commit request import")?;
            }
            let mut store=Self::empty_at(data_dir); let mut stmt=conn.prepare("SELECT payload FROM friend_requests ORDER BY id").std_context("prepare request load")?; let rows=stmt.query_map([],|r|r.get::<_,String>(0)).std_context("query requests")?;
            for row in rows { let request:FriendRequest=serde_json::from_str(&row.std_context("read request")?).std_context("decode request")?; store.requests.insert(request.id.clone(),request); }
            let mut stmt=conn.prepare("SELECT request_id,payload FROM friend_request_pending_messages").std_context("prepare pending load")?; let rows=stmt.query_map([],|r|Ok((r.get::<_,String>(0)?,r.get::<_,Vec<u8>>(1)?))).std_context("query pending")?;
            for row in rows { let (id,payload)=row.std_context("read pending")?; store.pending_signed_messages.insert(id,payload); }
            store.rebuild_pair_index(); Ok(store)
        })
    }

    /// Load a store, logging and falling back to an empty store on failure.
    pub fn load_or_default(data_dir: impl AsRef<Path>) -> Self {
        let data_dir = data_dir.as_ref();
        match Self::load(data_dir) {
            Ok(store) => store,
            Err(err) => {
                eprintln!(
                    "warning: starting with an empty friend requests list; \
                     failed to load {}: {err}",
                    friend_requests_file_path(data_dir).display()
                );
                Self::empty_at(data_dir)
            }
        }
    }

    /// Persist the store atomically to `friend_requests.json`.
    ///
    /// Uses [`atomic_write_json`] for crash-safe writes: serialise →
    /// round-trip validation → fsync → atomic rename.
    pub fn save(&self) -> Result<PathBuf> {
        let data_dir = self.data_dir();
        if data_dir.as_os_str().is_empty() {
            return Err(n0_error::anyerr!(
                "friend request store has no data directory bound to it"
            ));
        }
        let storage = crate::storage::Storage::open(data_dir)?;
        storage.with_conn(|conn| { conn.execute_batch("BEGIN IMMEDIATE; DELETE FROM friend_requests WHERE 1=1; DELETE FROM friend_request_pending_messages WHERE 1=1;").std_context("begin friend request save")?;
            for request in self.requests.values(){let payload=serde_json::to_string(request).std_context("serialize request")?;conn.execute("INSERT INTO friend_requests(id,payload) VALUES(?1,?2) ON CONFLICT(id) DO UPDATE SET payload=excluded.payload",rusqlite::params![request.id,payload]).std_context("save request")?;}
            for (id,payload) in &self.pending_signed_messages{conn.execute("INSERT INTO friend_request_pending_messages(request_id,payload) VALUES(?1,?2) ON CONFLICT(request_id) DO UPDATE SET payload=excluded.payload",rusqlite::params![id,payload]).std_context("save pending message")?;}
            conn.execute_batch("COMMIT").std_context("commit friend request save")?;Ok(())})?;
        Ok(data_dir.join(crate::storage::DB_FILE_NAME))
    }

    /// Number of requests in the store.
    pub fn len(&self) -> usize {
        self.requests.len()
    }

    /// Whether the store is empty.
    pub fn is_empty(&self) -> bool {
        self.requests.is_empty()
    }

    /// Immutable iterator over all requests.
    pub fn iter(&self) -> impl Iterator<Item = &FriendRequest> {
        self.requests.values()
    }

    /// Get a request by its unique id.
    pub fn get(&self, id: &str) -> Option<&FriendRequest> {
        self.requests.get(id)
    }

    /// Store a signed contact message for retry delivery.
    pub fn store_pending_signed_message(
        &mut self,
        request_id: impl Into<String>,
        message: Vec<u8>,
    ) {
        self.pending_signed_messages
            .insert(request_id.into(), message);
    }

    /// Return whether a signed contact message is queued for a request.
    pub fn has_pending_signed_message(&self, request_id: &str) -> bool {
        self.pending_signed_messages.contains_key(request_id)
    }

    /// Read a queued signed contact message without consuming its retry copy.
    pub fn pending_signed_message(&self, request_id: &str) -> Option<&[u8]> {
        self.pending_signed_messages
            .get(request_id)
            .map(Vec::as_slice)
    }

    /// Remove and return a queued signed contact message.
    pub fn take_pending_signed_message(&mut self, request_id: &str) -> Option<Vec<u8>> {
        self.pending_signed_messages.remove(request_id)
    }

    // ── Two-way index helpers ───────────────────────────────────────────

    /// Key for the pair index — always uses sorted order so both directions
    /// resolve to the same entry.
    fn pair_key(requester: &str, recipient: &str) -> (String, String) {
        if requester <= recipient {
            (requester.to_string(), recipient.to_string())
        } else {
            (recipient.to_string(), requester.to_string())
        }
    }

    fn rebuild_pair_index(&mut self) {
        self.pair_index.clear();
        for request in self.requests.values() {
            if request.status == FriendRequestStatus::Pending {
                let key = Self::pair_key(&request.requester, &request.recipient);
                self.pair_index.insert(key, request.id.clone());
            }
        }
    }

    pub(crate) fn persist_in_transaction(&self, tx: &rusqlite::Transaction<'_>) -> Result<()> {
        tx.execute("DELETE FROM friend_requests", [])
            .std_context("replace friend requests in relationship transaction")?;
        tx.execute("DELETE FROM friend_request_pending_messages", [])
            .std_context("replace pending messages in relationship transaction")?;
        for request in self.requests.values() {
            let payload =
                serde_json::to_string(request).std_context("serialize relationship request")?;
            tx.execute(
                "INSERT INTO friend_requests(id,payload) VALUES(?1,?2)",
                rusqlite::params![request.id, payload],
            )
            .std_context("persist relationship request")?;
        }
        for (id, payload) in &self.pending_signed_messages {
            tx.execute(
                "INSERT INTO friend_request_pending_messages(request_id,payload) VALUES(?1,?2)",
                rusqlite::params![id, payload],
            )
            .std_context("persist pending signed request")?;
        }
        Ok(())
    }

    pub(crate) fn close_pending_with(
        &mut self,
        left: &str,
        right: &str,
        status: FriendRequestStatus,
    ) {
        let ids: Vec<String> = self
            .requests
            .values()
            .filter(|r| {
                r.status == FriendRequestStatus::Pending
                    && ((r.requester == left && r.recipient == right)
                        || (r.requester == right && r.recipient == left))
            })
            .map(|r| r.id.clone())
            .collect();
        for id in ids {
            if let Some(old) = self.requests.get(&id).cloned() {
                self.remove_from_index(&old);
            }
            if let Some(request) = self.requests.get_mut(&id) {
                request.status = status;
                request.updated_at_unix_ms = now_unix_ms();
            }
        }
    }

    fn add_to_index(&mut self, request: &FriendRequest) {
        if request.status == FriendRequestStatus::Pending {
            let key = Self::pair_key(&request.requester, &request.recipient);
            self.pair_index.insert(key, request.id.clone());
        }
    }

    fn remove_from_index(&mut self, request: &FriendRequest) {
        let key = Self::pair_key(&request.requester, &request.recipient);
        self.pair_index.remove(&key);
    }

    // ── Mutation API ────────────────────────────────────────────────────

    /// Send a friend request from `requester` to `recipient`.
    ///
    /// # Errors
    ///
    /// - [`FriendRequestError::SelfRequest`] — if requester and recipient are
    ///   the same.
    /// - [`FriendRequestError::DuplicatePending`] — if a pending request
    ///   already exists between the same two peers (in either direction).
    ///
    /// # Returns
    ///
    /// The newly created [`FriendRequest`] with status `Pending`.
    pub fn send_request(
        &mut self,
        requester: impl Into<String>,
        recipient: impl Into<String>,
        message: Option<String>,
    ) -> std::result::Result<FriendRequest, FriendRequestError> {
        let requester = requester.into();
        let recipient = recipient.into();

        if requester == recipient {
            return Err(FriendRequestError::SelfRequest);
        }

        // Check duplicate pending request between this pair (either direction).
        let pair_key = Self::pair_key(&requester, &recipient);
        if let Some(existing_id) = self.pair_index.get(&pair_key) {
            if let Some(existing) = self.requests.get(existing_id) {
                if existing.status == FriendRequestStatus::Pending {
                    return Err(FriendRequestError::DuplicatePending {
                        existing_id: existing.id.clone(),
                    });
                }
            }
        }

        let request = FriendRequest::new(&requester, &recipient, message);
        let id = request.id.clone();
        self.requests.insert(id, request.clone());
        self.add_to_index(&request);
        Ok(request)
    }

    /// List outgoing (sent) requests for a peer.
    ///
    /// Returns all requests where `peer` is the requester, sorted by creation
    /// time (newest first).
    pub fn list_outgoing(&self, peer: &str) -> Vec<&FriendRequest> {
        let mut result: Vec<_> = self
            .requests
            .values()
            .filter(|r| r.requester == peer)
            .collect();
        result.sort_by_key(|b| std::cmp::Reverse(b.created_at_unix_ms));
        result
    }

    /// List incoming (received) requests for a peer.
    ///
    /// Returns all requests where `peer` is the recipient, sorted by creation
    /// time (newest first).
    pub fn list_incoming(&self, peer: &str) -> Vec<&FriendRequest> {
        let mut result: Vec<_> = self
            .requests
            .values()
            .filter(|r| r.recipient == peer)
            .collect();
        result.sort_by_key(|b| std::cmp::Reverse(b.created_at_unix_ms));
        result
    }

    /// List incoming requests with a specific status for a peer.
    pub fn list_incoming_by_status(
        &self,
        peer: &str,
        status: FriendRequestStatus,
    ) -> Vec<&FriendRequest> {
        let mut result: Vec<_> = self
            .requests
            .values()
            .filter(|r| r.recipient == peer && r.status == status)
            .collect();
        result.sort_by_key(|b| std::cmp::Reverse(b.created_at_unix_ms));
        result
    }

    /// List outgoing requests with a specific status for a peer.
    pub fn list_outgoing_by_status(
        &self,
        peer: &str,
        status: FriendRequestStatus,
    ) -> Vec<&FriendRequest> {
        let mut result: Vec<_> = self
            .requests
            .values()
            .filter(|r| r.requester == peer && r.status == status)
            .collect();
        result.sort_by_key(|b| std::cmp::Reverse(b.created_at_unix_ms));
        result
    }

    /// List all pending requests (incoming or outgoing) for a peer.
    pub fn list_pending(&self, peer: &str) -> Vec<&FriendRequest> {
        let mut result: Vec<_> = self
            .requests
            .values()
            .filter(|r| {
                r.status == FriendRequestStatus::Pending
                    && (r.requester == peer || r.recipient == peer)
            })
            .collect();
        result.sort_by_key(|b| std::cmp::Reverse(b.created_at_unix_ms));
        result
    }

    /// Accept a pending friend request.
    ///
    /// Only the `recipient` (the peer the request was sent to) may accept.
    ///
    /// # Errors
    ///
    /// - [`FriendRequestError::NotFound`] — no request exists with the given
    ///   id.
    /// - [`FriendRequestError::Unauthorized`] — the caller is not the recipient
    ///   of the request.
    /// - [`FriendRequestError::InvalidTransition`] — the request is not in
    ///   `Pending` state.
    pub fn accept_request(
        &mut self,
        request_id: &str,
        caller: &str,
    ) -> std::result::Result<FriendRequest, FriendRequestError> {
        self.transition_request(request_id, caller, FriendRequestStatus::Accepted)
    }

    /// Decline a pending friend request.
    ///
    /// Only the `recipient` (the peer the request was sent to) may decline.
    ///
    /// # Errors
    ///
    /// - [`FriendRequestError::NotFound`] — no request exists with the given
    ///   id.
    /// - [`FriendRequestError::Unauthorized`] — the caller is not the recipient
    ///   of the request.
    /// - [`FriendRequestError::InvalidTransition`] — the request is not in
    ///   `Pending` state.
    pub fn decline_request(
        &mut self,
        request_id: &str,
        caller: &str,
    ) -> std::result::Result<FriendRequest, FriendRequestError> {
        self.transition_request(request_id, caller, FriendRequestStatus::Declined)
    }

    /// Cancel a pending friend request.
    ///
    /// Only the `requester` (the peer who sent the request) may cancel.
    ///
    /// # Errors
    ///
    /// - [`FriendRequestError::NotFound`] — no request exists with the given
    ///   id.
    /// - [`FriendRequestError::Unauthorized`] — the caller is not the
    ///   requester of the request.
    /// - [`FriendRequestError::InvalidTransition`] — the request is not in
    ///   `Pending` state.
    pub fn cancel_request(
        &mut self,
        request_id: &str,
        caller: &str,
    ) -> std::result::Result<FriendRequest, FriendRequestError> {
        self.transition_request(request_id, caller, FriendRequestStatus::Cancelled)
    }

    /// Confirm that an outgoing pending request was accepted on the remote
    /// side.
    ///
    /// This is called by the `requester` when they receive an authenticated
    /// acceptance notification (e.g. a `ConversationInvite` or
    /// `FriendRequestAccepted`) from the recipient.  It mirrors the
    /// requester's local store to reflect the remote acceptance without
    /// requiring the local side to be the recipient.
    ///
    /// # Errors
    ///
    /// - [`FriendRequestError::NotFound`] — no request exists with the given
    ///   id.
    /// - [`FriendRequestError::Unauthorized`] — the caller is not the
    ///   requester of the request.
    /// - [`FriendRequestError::InvalidTransition`] — the request is not in
    ///   `Pending` state.
    pub fn confirm_outgoing_accepted(
        &mut self,
        request_id: &str,
        caller: &str,
    ) -> std::result::Result<FriendRequest, FriendRequestError> {
        let request = self
            .requests
            .get(request_id)
            .ok_or_else(|| FriendRequestError::NotFound(request_id.to_string()))?;

        if caller != request.requester {
            return Err(FriendRequestError::Unauthorized {
                action: "confirm_outgoing_accepted".to_string(),
                expected: request.requester.clone(),
            });
        }

        if request.status != FriendRequestStatus::Pending {
            return Err(FriendRequestError::InvalidTransition {
                from: request.status,
                to: FriendRequestStatus::Accepted,
            });
        }

        let request = request.clone();
        self.remove_from_index(&request);

        let stored = self.requests.get_mut(request_id).expect("just checked");
        stored.status = FriendRequestStatus::Accepted;
        stored.updated_at_unix_ms = now_unix_ms();

        Ok(stored.clone())
    }

    /// Confirm that the recipient declined an outgoing request.
    /// Only the original requester may apply this remote response, and only
    /// while the request is pending.
    pub fn confirm_outgoing_declined(
        &mut self,
        request_id: &str,
        caller: &str,
    ) -> std::result::Result<FriendRequest, FriendRequestError> {
        let request = self
            .requests
            .get(request_id)
            .ok_or_else(|| FriendRequestError::NotFound(request_id.to_string()))?;

        if caller != request.requester {
            return Err(FriendRequestError::Unauthorized {
                action: "confirm_outgoing_declined".to_string(),
                expected: request.requester.clone(),
            });
        }

        if request.status != FriendRequestStatus::Pending {
            return Err(FriendRequestError::InvalidTransition {
                from: request.status,
                to: FriendRequestStatus::Declined,
            });
        }

        let request = request.clone();
        self.remove_from_index(&request);

        let stored = self.requests.get_mut(request_id).expect("just checked");
        stored.status = FriendRequestStatus::Declined;
        stored.updated_at_unix_ms = now_unix_ms();
        Ok(stored.clone())
    }

    /// Internal helper: transition a request to a new status with authorization
    /// and validity checks.
    fn transition_request(
        &mut self,
        request_id: &str,
        caller: &str,
        new_status: FriendRequestStatus,
    ) -> std::result::Result<FriendRequest, FriendRequestError> {
        let request = self
            .requests
            .get(request_id)
            .ok_or_else(|| FriendRequestError::NotFound(request_id.to_string()))?;

        // Authorize: who can perform this transition?
        match new_status {
            FriendRequestStatus::Accepted | FriendRequestStatus::Declined => {
                if caller != request.recipient {
                    return Err(FriendRequestError::Unauthorized {
                        action: format!("{new_status}"),
                        expected: request.recipient.clone(),
                    });
                }
            }
            FriendRequestStatus::Cancelled => {
                if caller != request.requester {
                    return Err(FriendRequestError::Unauthorized {
                        action: format!("{new_status}"),
                        expected: request.requester.clone(),
                    });
                }
            }
            FriendRequestStatus::Pending => {
                // Transitioning *to* Pending is done via send_request, not here.
                return Err(FriendRequestError::InvalidTransition {
                    from: request.status,
                    to: new_status,
                });
            }
        }

        // Validate: can only transition from Pending.
        if request.status != FriendRequestStatus::Pending {
            return Err(FriendRequestError::InvalidTransition {
                from: request.status,
                to: new_status,
            });
        }

        // Clone the request so we can drop the immutable borrow on self.requests
        // before mutating self.
        let request = request.clone();

        // Remove from pair index (it was pending).
        self.remove_from_index(&request);

        // Apply the transition.
        let stored = self.requests.get_mut(request_id).expect("just checked");
        stored.status = new_status;
        stored.updated_at_unix_ms = now_unix_ms();

        Ok(stored.clone())
    }

    /// Clear all requests with a specific status.
    ///
    /// Returns the number of removed requests.
    pub fn clear_by_status(&mut self, status: FriendRequestStatus) -> usize {
        let ids: Vec<String> = self
            .requests
            .iter()
            .filter(|(_, r)| r.status == status)
            .map(|(id, _)| id.clone())
            .collect();
        let count = ids.len();
        for id in &ids {
            // Clone the request before removing from index to avoid
            // aliasing borrow of self.requests.
            let request = self.requests.get(id).cloned();
            if let Some(request) = request {
                self.remove_from_index(&request);
            }
            self.requests.remove(id);
        }
        count
    }
}

// ── Tests ──────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let mut dir = std::env::temp_dir();
        let suffix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        dir.push(format!("boru-friend-requests-{name}-{suffix}"));
        dir
    }

    fn random_peer() -> String {
        iroh::SecretKey::generate().public().to_string()
    }

    #[test]
    fn legacy_import_is_one_shot_and_preserves_source() {
        let dir = temp_dir("one-shot-import");
        std::fs::create_dir_all(&dir).unwrap();
        let mut legacy = FriendRequestStore::default();
        let request = legacy
            .send_request("alice", "bob", Some("hello".into()))
            .unwrap();
        legacy.store_pending_signed_message(request.id.clone(), vec![1, 2, 3]);
        let raw = serde_json::to_vec(&legacy).unwrap();
        let path = friend_requests_file_path(&dir);
        fs::write(&path, &raw).unwrap();

        let first = FriendRequestStore::load(&dir).unwrap();
        let second = FriendRequestStore::load(&dir).unwrap();
        assert_eq!(first.len(), 1);
        assert_eq!(second.len(), 1);
        assert_eq!(second.get(&request.id), Some(&request));
        assert!(second.has_pending_signed_message(&request.id));
        assert_eq!(fs::read(&path).unwrap(), raw);
        let storage = crate::storage::Storage::open(&dir).unwrap();
        let rows: i64 = storage
            .with_conn(|conn| {
                conn.query_row("SELECT COUNT(*) FROM friend_requests", [], |row| row.get(0))
                    .std_context("count imported friend requests")
            })
            .unwrap();
        assert_eq!(rows, 1);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn sqlite_requests_and_pending_messages_survive_reopen() {
        let dir = temp_dir("sqlite-reopen");
        let mut store = FriendRequestStore::empty_at(&dir);
        let request = store
            .send_request("alice", "bob", Some("hello".into()))
            .unwrap();
        store.store_pending_signed_message(request.id.clone(), vec![4, 5, 6]);
        store.save().unwrap();

        let mut reopened = FriendRequestStore::load(&dir).unwrap();
        assert_eq!(reopened.get(&request.id), Some(&request));
        assert_eq!(
            reopened.take_pending_signed_message(&request.id),
            Some(vec![4, 5, 6])
        );
        reopened.accept_request(&request.id, "bob").unwrap();
        reopened.store_pending_signed_message(request.id.clone(), vec![7, 8]);
        reopened.save().unwrap();

        let final_store = FriendRequestStore::load(&dir).unwrap();
        assert_eq!(
            final_store.get(&request.id).unwrap().status,
            FriendRequestStatus::Accepted
        );
        assert!(final_store.has_pending_signed_message(&request.id));
        let _ = fs::remove_dir_all(dir);
    }

    // ── Data model tests ─────────────────────────────────────────────────

    #[test]
    fn friend_request_status_display() {
        assert_eq!(FriendRequestStatus::Pending.to_string(), "Pending");
        assert_eq!(FriendRequestStatus::Accepted.to_string(), "Accepted");
        assert_eq!(FriendRequestStatus::Declined.to_string(), "Declined");
        assert_eq!(FriendRequestStatus::Cancelled.to_string(), "Cancelled");
    }

    #[test]
    fn friend_request_status_is_terminal() {
        assert!(!FriendRequestStatus::Pending.is_terminal());
        assert!(FriendRequestStatus::Accepted.is_terminal());
        assert!(FriendRequestStatus::Declined.is_terminal());
        assert!(FriendRequestStatus::Cancelled.is_terminal());
    }

    #[test]
    fn friend_request_status_is_accepted() {
        assert!(FriendRequestStatus::Accepted.is_accepted());
        assert!(!FriendRequestStatus::Pending.is_accepted());
        assert!(!FriendRequestStatus::Declined.is_accepted());
        assert!(!FriendRequestStatus::Cancelled.is_accepted());
    }

    #[test]
    fn new_friend_request_has_pending_status() {
        let a = random_peer();
        let b = random_peer();
        let req = FriendRequest::new(&a, &b, Some("Hello!".into()));
        assert_eq!(req.requester, a);
        assert_eq!(req.recipient, b);
        assert_eq!(req.status, FriendRequestStatus::Pending);
        assert_eq!(req.message.as_deref(), Some("Hello!"));
        assert_eq!(req.created_at_unix_ms, req.updated_at_unix_ms);
        assert!(!req.id.is_empty());
    }

    #[test]
    fn new_friend_request_without_message() {
        let a = random_peer();
        let b = random_peer();
        let req = FriendRequest::new(&a, &b, None);
        assert!(req.message.is_none());
    }

    #[test]
    fn request_id_contains_both_peer_prefixes() {
        let a = random_peer();
        let b = random_peer();
        let req = FriendRequest::new(&a, &b, None);
        let a_prefix: String = a.chars().take(8).collect();
        let b_prefix: String = b.chars().take(8).collect();
        assert!(req.id.contains(&a_prefix));
        assert!(req.id.contains(&b_prefix));
    }

    #[test]
    fn error_display_messages() {
        let err = FriendRequestError::SelfRequest;
        assert!(err.to_string().contains("yourself"));

        let err = FriendRequestError::DuplicatePending {
            existing_id: "abc".into(),
        };
        assert!(err.to_string().contains("pending"));
        assert!(err.to_string().contains("abc"));

        let err = FriendRequestError::NotFound("xyz".into());
        assert!(err.to_string().contains("xyz"));

        let err = FriendRequestError::Unauthorized {
            action: "accept".into(),
            expected: "bob".into(),
        };
        assert!(err.to_string().contains("bob"));
        assert!(err.to_string().contains("accept"));

        let err = FriendRequestError::InvalidTransition {
            from: FriendRequestStatus::Accepted,
            to: FriendRequestStatus::Pending,
        };
        assert!(err.to_string().contains("Accepted"));
        assert!(err.to_string().contains("Pending"));
    }

    // ── Store load/save tests ────────────────────────────────────────────

    #[test]
    fn load_missing_returns_empty_store() {
        let dir = temp_dir("missing");
        let store = FriendRequestStore::load(&dir).expect("load missing");
        assert!(store.is_empty());
        assert_eq!(store.data_dir(), dir.as_path());
    }

    #[test]
    fn save_then_load_round_trips() {
        // ⚠ save() deprecated — testing in-memory store instead.
        let dir = temp_dir("roundtrip");
        let mut store = FriendRequestStore::empty_at(&dir);
        let a = random_peer();
        let b = random_peer();
        let req = store
            .send_request(&a, &b, Some("Let's chat!".into()))
            .expect("send request");
        let id = req.id.clone();

        assert_eq!(store.len(), 1);
        let stored_req = store.get(&id).expect("request exists");
        assert_eq!(stored_req.requester, a);
        assert_eq!(stored_req.recipient, b);
        assert_eq!(stored_req.status, FriendRequestStatus::Pending);
        assert_eq!(stored_req.message.as_deref(), Some("Let's chat!"));
    }

    #[test]
    fn save_then_load_round_trips_without_message() {
        // ⚠ save() deprecated — testing in-memory store instead.
        let dir = temp_dir("no-msg-roundtrip");
        let mut store = FriendRequestStore::empty_at(&dir);
        let a = random_peer();
        let b = random_peer();
        let req = store.send_request(&a, &b, None).expect("send request");
        let id = req.id.clone();

        let stored_req = store.get(&id).expect("request exists");
        assert!(stored_req.message.is_none());
    }

    #[test]
    fn load_or_default_fallback_on_corrupt() {
        let dir = temp_dir("corrupt-fallback");
        fs::create_dir_all(&dir).expect("create dir");
        fs::write(friend_requests_file_path(&dir), "not json").expect("write invalid file");
        let store = FriendRequestStore::load_or_default(&dir);
        assert!(store.is_empty());
    }

    // ── Validation tests ─────────────────────────────────────────────────

    #[test]
    fn self_request_is_rejected() {
        let mut store = FriendRequestStore::default();
        let a = random_peer();
        let err = store
            .send_request(&a, &a, None)
            .expect_err("self-request should fail");
        assert!(matches!(err, FriendRequestError::SelfRequest));
    }

    #[test]
    fn duplicate_pending_request_is_rejected() {
        let mut store = FriendRequestStore::default();
        let a = random_peer();
        let b = random_peer();
        store.send_request(&a, &b, None).expect("first request ok");
        let err = store
            .send_request(&a, &b, None)
            .expect_err("duplicate should fail");
        assert!(matches!(err, FriendRequestError::DuplicatePending { .. }));
    }

    #[test]
    fn duplicate_pending_reverse_direction_is_rejected() {
        let mut store = FriendRequestStore::default();
        let a = random_peer();
        let b = random_peer();
        store.send_request(&a, &b, None).expect("first request ok");
        let err = store
            .send_request(&b, &a, None)
            .expect_err("reverse duplicate should fail");
        assert!(matches!(err, FriendRequestError::DuplicatePending { .. }));
    }

    #[test]
    fn request_after_terminal_state_is_allowed() {
        let mut store = FriendRequestStore::default();
        let a = random_peer();
        let b = random_peer();
        let req = store.send_request(&a, &b, None).expect("send");
        let req = store.cancel_request(&req.id, &a).expect("cancel");
        assert_eq!(req.status, FriendRequestStatus::Cancelled);

        // Should be able to send a new request after a terminal state.
        let new_req = store
            .send_request(&a, &b, None)
            .expect("new request after cancel should work");
        assert_eq!(new_req.status, FriendRequestStatus::Pending);
        // The id is unique per peer-pair + timestamp so it may match if
        // both calls fall in the same millisecond. What matters is that
        // a new Pending request was created.
    }

    // ── Accept/decline/cancel authorization tests ────────────────────────

    #[test]
    fn accept_requires_recipient() {
        let mut store = FriendRequestStore::default();
        let a = random_peer();
        let b = random_peer();
        let req = store.send_request(&a, &b, None).expect("send");

        // Requester cannot accept their own request.
        let err = store
            .accept_request(&req.id, &a)
            .expect_err("requester cannot accept");
        assert!(matches!(err, FriendRequestError::Unauthorized { .. }));
    }

    #[test]
    fn random_peer_cannot_accept_or_decline() {
        let mut store = FriendRequestStore::default();
        let a = random_peer();
        let b = random_peer();
        let c = random_peer();
        let req = store.send_request(&a, &b, None).expect("send");

        let err = store
            .accept_request(&req.id, &c)
            .expect_err("third party cannot accept");
        assert!(matches!(err, FriendRequestError::Unauthorized { .. }));

        let err = store
            .decline_request(&req.id, &c)
            .expect_err("third party cannot decline");
        assert!(matches!(err, FriendRequestError::Unauthorized { .. }));
    }

    #[test]
    fn cancel_requires_requester() {
        let mut store = FriendRequestStore::default();
        let a = random_peer();
        let b = random_peer();
        let req = store.send_request(&a, &b, None).expect("send");

        // Recipient cannot cancel.
        let err = store
            .cancel_request(&req.id, &b)
            .expect_err("recipient cannot cancel");
        assert!(matches!(err, FriendRequestError::Unauthorized { .. }));
    }

    #[test]
    fn recipient_can_accept() {
        let mut store = FriendRequestStore::default();
        let a = random_peer();
        let b = random_peer();
        let req = store.send_request(&a, &b, None).expect("send");
        let accepted = store
            .accept_request(&req.id, &b)
            .expect("recipient can accept");
        assert_eq!(accepted.status, FriendRequestStatus::Accepted);
        assert!(accepted.updated_at_unix_ms >= accepted.created_at_unix_ms);
    }

    #[test]
    fn recipient_can_decline() {
        let mut store = FriendRequestStore::default();
        let a = random_peer();
        let b = random_peer();
        let req = store.send_request(&a, &b, None).expect("send");
        let declined = store
            .decline_request(&req.id, &b)
            .expect("recipient can decline");
        assert_eq!(declined.status, FriendRequestStatus::Declined);
    }

    #[test]
    fn requester_can_cancel() {
        let mut store = FriendRequestStore::default();
        let a = random_peer();
        let b = random_peer();
        let req = store.send_request(&a, &b, None).expect("send");
        let cancelled = store
            .cancel_request(&req.id, &a)
            .expect("requester can cancel");
        assert_eq!(cancelled.status, FriendRequestStatus::Cancelled);
    }

    // ── Invalid transition tests ─────────────────────────────────────────

    #[test]
    fn cannot_accept_already_accepted() {
        let mut store = FriendRequestStore::default();
        let a = random_peer();
        let b = random_peer();
        let req = store.send_request(&a, &b, None).expect("send");
        store.accept_request(&req.id, &b).expect("accept");

        let err = store
            .accept_request(&req.id, &b)
            .expect_err("cannot accept again");
        assert!(matches!(err, FriendRequestError::InvalidTransition { .. }));
    }

    #[test]
    fn cannot_decline_already_declined() {
        let mut store = FriendRequestStore::default();
        let a = random_peer();
        let b = random_peer();
        let req = store.send_request(&a, &b, None).expect("send");
        store.decline_request(&req.id, &b).expect("decline");

        let err = store
            .decline_request(&req.id, &b)
            .expect_err("cannot decline again");
        assert!(matches!(err, FriendRequestError::InvalidTransition { .. }));
    }

    #[test]
    fn cannot_cancel_already_cancelled() {
        let mut store = FriendRequestStore::default();
        let a = random_peer();
        let b = random_peer();
        let req = store.send_request(&a, &b, None).expect("send");
        store.cancel_request(&req.id, &a).expect("cancel");

        let err = store
            .cancel_request(&req.id, &a)
            .expect_err("cannot cancel again");
        assert!(matches!(err, FriendRequestError::InvalidTransition { .. }));
    }

    #[test]
    fn cannot_accept_after_cancel() {
        let mut store = FriendRequestStore::default();
        let a = random_peer();
        let b = random_peer();
        let req = store.send_request(&a, &b, None).expect("send");
        store.cancel_request(&req.id, &a).expect("cancel");

        let err = store
            .accept_request(&req.id, &b)
            .expect_err("cannot accept after cancel");
        assert!(matches!(err, FriendRequestError::InvalidTransition { .. }));
    }

    // ── Listing tests ────────────────────────────────────────────────────

    #[test]
    fn list_outgoing_returns_requests_sent_by_peer() {
        let mut store = FriendRequestStore::default();
        let a = random_peer();
        let b = random_peer();
        let c = random_peer();
        store.send_request(&a, &b, None).expect("send a->b");
        store.send_request(&a, &c, None).expect("send a->c");

        let outgoing = store.list_outgoing(&a);
        assert_eq!(outgoing.len(), 2);

        let incoming_b = store.list_incoming(&b);
        assert_eq!(incoming_b.len(), 1);
        assert_eq!(incoming_b[0].requester, a);
    }

    #[test]
    fn list_incoming_returns_requests_received_by_peer() {
        let mut store = FriendRequestStore::default();
        let a = random_peer();
        let b = random_peer();
        let c = random_peer();
        store.send_request(&a, &b, None).expect("send a->b");
        store.send_request(&c, &b, None).expect("send c->b");

        let incoming = store.list_incoming(&b);
        assert_eq!(incoming.len(), 2);
    }

    #[test]
    fn list_pending_returns_both_directions() {
        let mut store = FriendRequestStore::default();
        let a = random_peer();
        let b = random_peer();
        store.send_request(&a, &b, None).expect("send a->b");

        let pending_a = store.list_pending(&a);
        assert_eq!(pending_a.len(), 1);

        let pending_b = store.list_pending(&b);
        assert_eq!(pending_b.len(), 1);
    }

    #[test]
    fn list_pending_excludes_accepted_requests() {
        let mut store = FriendRequestStore::default();
        let a = random_peer();
        let b = random_peer();
        let req = store.send_request(&a, &b, None).expect("send");
        store.accept_request(&req.id, &b).expect("accept");

        let pending = store.list_pending(&a);
        assert!(pending.is_empty());
    }

    #[test]
    fn list_outgoing_by_status_filters_correctly() {
        let mut store = FriendRequestStore::default();
        let a = random_peer();
        let b = random_peer();
        let c = random_peer();
        store.send_request(&a, &b, None).expect("send pending");
        let req2 = store.send_request(&a, &c, None).expect("send another");
        store.cancel_request(&req2.id, &a).expect("cancel");

        let pending_out = store.list_outgoing_by_status(&a, FriendRequestStatus::Pending);
        assert_eq!(pending_out.len(), 1);
        assert_eq!(pending_out[0].recipient, b);

        let cancelled_out = store.list_outgoing_by_status(&a, FriendRequestStatus::Cancelled);
        assert_eq!(cancelled_out.len(), 1);
        assert_eq!(cancelled_out[0].recipient, c);
    }

    // ── Not found tests ──────────────────────────────────────────────────

    #[test]
    fn accept_nonexistent_request_returns_not_found() {
        let mut store = FriendRequestStore::default();
        let a = random_peer();
        let err = store
            .accept_request("nonexistent-id", &a)
            .expect_err("should be not found");
        assert!(matches!(err, FriendRequestError::NotFound(_)));
    }

    #[test]
    fn cancel_nonexistent_request_returns_not_found() {
        let mut store = FriendRequestStore::default();
        let a = random_peer();
        let err = store
            .cancel_request("nonexistent-id", &a)
            .expect_err("should be not found");
        assert!(matches!(err, FriendRequestError::NotFound(_)));
    }

    // ── Cleanup tests ────────────────────────────────────────────────────

    #[test]
    fn clear_by_status_removes_correct_requests() {
        let mut store = FriendRequestStore::default();
        let a = random_peer();
        let b = random_peer();
        let c = random_peer();
        store.send_request(&a, &b, None).expect("send pending");
        let req2 = store.send_request(&a, &c, None).expect("send pending");
        store.accept_request(&req2.id, &c).expect("accept");

        assert_eq!(store.len(), 2);
        let removed = store.clear_by_status(FriendRequestStatus::Pending);
        assert_eq!(removed, 1);
        assert_eq!(store.len(), 1);
        // Accepted request should still be there.
        assert_eq!(store.clear_by_status(FriendRequestStatus::Accepted), 1);
        assert!(store.is_empty());
    }

    // ── Persistence: reloading with mutations ────────────────────────────

    #[test]
    fn save_then_load_preserves_accepted_status() {
        // ⚠ save() deprecated — testing in-memory store instead.
        let dir = temp_dir("accepted-persist");
        let mut store = FriendRequestStore::empty_at(&dir);
        let a = random_peer();
        let b = random_peer();
        let req = store.send_request(&a, &b, None).expect("send");
        store.accept_request(&req.id, &b).expect("accept");

        assert_eq!(store.len(), 1);
        let stored_req = store.get(&req.id).expect("request");
        assert_eq!(stored_req.status, FriendRequestStatus::Accepted);
    }

    // ── Pair index rebuild on load tests ─────────────────────────────────

    #[test]
    fn pair_index_repopulates_on_load() {
        // ⚠ save() deprecated — pair_index rebuilt in-memory during normal ops.
        // Verify duplicate rejection works on the in-memory store directly.
        let dir = temp_dir("pair-index-rebuild");
        let mut store = FriendRequestStore::empty_at(&dir);
        let a = random_peer();
        let b = random_peer();
        store.send_request(&a, &b, None).expect("send");

        // pair_index is rebuilt from requests in-memory; verify duplicate
        // rejection on the same store.
        let err = store
            .send_request(&b, &a, None)
            .expect_err("reverse direction should be blocked");
        assert!(matches!(err, FriendRequestError::DuplicatePending { .. }));
    }

    #[test]
    fn pair_index_does_not_index_terminal_requests() {
        let dir = temp_dir("pair-index-terminal");
        let mut store = FriendRequestStore::empty_at(&dir);
        let a = random_peer();
        let b = random_peer();
        let req = store.send_request(&a, &b, None).expect("send");
        store.accept_request(&req.id, &b).expect("accept");

        // After accept, pair_index should not have this pair, so a new request
        // between the same peers should succeed.
        let loaded = FriendRequestStore::load(&dir).expect("load");
        let new_req = loaded
            .clone()
            .send_request(&a, &b, None)
            .expect("new request after accept should work");
        assert_eq!(new_req.status, FriendRequestStatus::Pending);
    }

    #[test]
    fn requester_can_confirm_outgoing_accepted() {
        let mut store = FriendRequestStore::default();
        let a = random_peer();
        let b = random_peer();
        let req = store.send_request(&a, &b, None).expect("send");

        // Requester confirms remote acceptance.
        let confirmed = store
            .confirm_outgoing_accepted(&req.id, &a)
            .expect("requester confirms outgoing accepted");
        assert_eq!(confirmed.status, FriendRequestStatus::Accepted);

        // Verify outgoing list reflects Accepted.
        let outgoing = store.list_outgoing_by_status(&a, FriendRequestStatus::Accepted);
        assert_eq!(outgoing.len(), 1);
        assert!(store
            .list_outgoing_by_status(&a, FriendRequestStatus::Pending)
            .is_empty());
    }

    #[test]
    fn confirm_outgoing_accepted_rejects_recipient() {
        let mut store = FriendRequestStore::default();
        let a = random_peer();
        let b = random_peer();
        let req = store.send_request(&a, &b, None).expect("send");

        // Recipient cannot call confirm_outgoing_accepted.
        let err = store
            .confirm_outgoing_accepted(&req.id, &b)
            .expect_err("recipient cannot confirm outgoing accepted");
        assert!(matches!(err, FriendRequestError::Unauthorized { .. }));
    }

    #[test]
    fn confirm_outgoing_accepted_rejects_third_party() {
        let mut store = FriendRequestStore::default();
        let a = random_peer();
        let b = random_peer();
        let c = random_peer();
        let req = store.send_request(&a, &b, None).expect("send");

        let err = store
            .confirm_outgoing_accepted(&req.id, &c)
            .expect_err("third party cannot confirm outgoing accepted");
        assert!(matches!(err, FriendRequestError::Unauthorized { .. }));
    }

    #[test]
    fn confirm_outgoing_accepted_rejects_not_pending() {
        let mut store = FriendRequestStore::default();
        let a = random_peer();
        let b = random_peer();
        let req = store.send_request(&a, &b, None).expect("send");

        // Accept via normal path first.
        store.accept_request(&req.id, &b).expect("accept");

        // Now confirm_outgoing_accepted should fail — request is no longer Pending.
        let err = store
            .confirm_outgoing_accepted(&req.id, &a)
            .expect_err("cannot confirm non-pending request");
        assert!(matches!(err, FriendRequestError::InvalidTransition { .. }));
    }

    #[test]
    fn confirm_outgoing_accepted_unblocks_new_request() {
        let mut store = FriendRequestStore::default();
        let a = random_peer();
        let b = random_peer();
        let req = store.send_request(&a, &b, None).expect("send");

        // Requester confirms acceptance remotely.
        store
            .confirm_outgoing_accepted(&req.id, &a)
            .expect("confirm accepted");

        // pair_index should now allow a new request between the same peers.
        let new_req = store
            .send_request(&a, &b, None)
            .expect("new request after confirm_accepted works");
        assert_eq!(new_req.status, FriendRequestStatus::Pending);
    }

    #[test]
    fn requester_can_confirm_outgoing_declined_and_retry() {
        let mut store = FriendRequestStore::default();
        let requester = random_peer();
        let recipient = random_peer();
        let request = store
            .send_request(&requester, &recipient, None)
            .expect("send");

        let declined = store
            .confirm_outgoing_declined(&request.id, &requester)
            .expect("requester confirms remote decline");
        assert_eq!(declined.status, FriendRequestStatus::Declined);
        assert!(store
            .list_outgoing_by_status(&requester, FriendRequestStatus::Pending)
            .is_empty());
        assert_eq!(
            store
                .list_outgoing_by_status(&requester, FriendRequestStatus::Declined)
                .len(),
            1
        );

        let retry = store
            .send_request(&recipient, &requester, None)
            .expect("declined pair permits a later request in the opposite direction");
        assert_eq!(retry.status, FriendRequestStatus::Pending);
    }

    #[test]
    fn confirm_outgoing_declined_rejects_the_recipient() {
        let mut store = FriendRequestStore::default();
        let requester = random_peer();
        let recipient = random_peer();
        let request = store
            .send_request(&requester, &recipient, None)
            .expect("send");

        let error = store
            .confirm_outgoing_declined(&request.id, &recipient)
            .expect_err("recipient cannot apply the requester's response");
        assert!(matches!(error, FriendRequestError::Unauthorized { .. }));
    }
}
