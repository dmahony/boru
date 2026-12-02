//! Durable friends list storage for Boru.
//!
//! SQLite is the single source of truth: the store is persisted as a JSON
//! blob under the `friends` key of the storage `kv_store` via
//! [`FriendsStore::save_to_sqlite`] / [`FriendsStore::load_from_sqlite`].
//!
//! The legacy `friends.json` file beside `secret_key.txt` is retained ONLY as
//! a one-time read fallback for installs upgrading from before the SQLite
//! migration — it is never written by this module.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    str::FromStr,
    time::{SystemTime, UNIX_EPOCH},
};

use crate::chat_core::Ticket;
use crate::mailbox::MailboxPublicKey;
use crate::proto::TopicId;
use crate::storage::Storage;
use iroh::{EndpointAddr, PublicKey};
use n0_error::{Result, StdResultExt};
use serde::{Deserialize, Serialize};
use tracing::{debug, info};

/// Current schema version.
///
/// v4 (current): `OutgoingPending`/`IncomingPending` relationship variants
/// are deprecated.  Friend request lifecycle is tracked exclusively through
/// [`FriendRequestStore`](crate::friend_request::FriendRequestStore).  On
/// load, any friend record carrying a deprecated relationship is reset to
/// `NotFriend`.
const SCHEMA_VERSION: u32 = 4;
const MAX_KNOWN_ADDRS: usize = 5;
/// Name of the on-disk friends list file (lives beside `secret_key.txt`).
pub const FRIENDS_FILE_NAME: &str = "friends.json";

fn default_schema_version() -> u32 {
    SCHEMA_VERSION
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn friends_file_path(data_dir: &Path) -> PathBuf {
    data_dir.join(FRIENDS_FILE_NAME)
}

/// Stable identifier for a friend record.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct FriendId(String);

impl FriendId {
    /// Construct an id from a parsed iroh public key.
    pub fn from_public_key(public_key: PublicKey) -> Self {
        Self(public_key.to_string())
    }

    /// Construct an id from a raw string.
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// Return the underlying string form.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Parse the id back into a public key.
    pub fn parse_public_key(&self) -> Result<PublicKey> {
        PublicKey::from_str(&self.0).std_context("parse friend public key")
    }
}

/// Persisted presence status for a friend.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FriendStatus {
    /// Whether the peer was last observed online.
    #[serde(default)]
    pub online: bool,
    /// Last time we observed the peer online, stored as unix milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seen_at_unix_ms: Option<u64>,
    /// Last time we observed the peer offline, stored as unix milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_offline_at_unix_ms: Option<u64>,
}

/// State of the relationship between two peers.
///
/// This tracks the full lifecycle from not being friends through
/// request-pending states to established friendship (or blocked).
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FriendRelationship {
    /// No friendship relationship exists.
    #[serde(rename = "not_friend")]
    #[default]
    NotFriend,
    /// We sent a friend request that hasn't been answered yet.
    ///
    /// **Deprecated** — friend request lifecycle is tracked exclusively
    /// through [`FriendRequestStore`](crate::friend_request::FriendRequestStore).
    /// This variant is kept only for backward-compatible deserialisation of
    /// old `friends.json` files; on load it is reset to `NotFriend`.
    #[deprecated(
        since = "4.0.0",
        note = "use FriendRequestStore for request lifecycle instead"
    )]
    #[serde(rename = "outgoing_pending")]
    OutgoingPending,
    /// We received a friend request that we haven't answered yet.
    ///
    /// **Deprecated** — friend request lifecycle is tracked exclusively
    /// through [`FriendRequestStore`](crate::friend_request::FriendRequestStore).
    /// This variant is kept only for backward-compatible deserialisation of
    /// old `friends.json` files; on load it is reset to `NotFriend`.
    #[deprecated(
        since = "4.0.0",
        note = "use FriendRequestStore for request lifecycle instead"
    )]
    #[serde(rename = "incoming_pending")]
    IncomingPending,
    /// Mutual friendship — both sides have accepted.
    #[serde(rename = "friends")]
    Friends,
    /// Peer is blocked.
    #[serde(rename = "blocked")]
    Blocked,
}

impl FriendRelationship {
    /// Returns `true` if the relationship allows direct-message exchanges.
    pub fn can_message(self) -> bool {
        matches!(self, Self::Friends)
    }
}

/// State of the designated one-to-one conversation with a friend.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DirectConversationState {
    /// A conversation topic is known locally but negotiation is not complete.
    #[default]
    Pending,
    /// Both peers have accepted the conversation and may use its topic.
    Active,
    /// The conversation is retained for history but should not be used for new messages.
    Archived,
}

/// Durable identity and state for a friend's one-to-one conversation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectConversation {
    /// The designated gossip topic for this friend-to-friend conversation.
    pub topic: TopicId,
    /// Whether the conversation is still being negotiated or is usable.
    #[serde(default)]
    pub state: DirectConversationState,
}

/// Persisted friend metadata.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FriendRecord {
    /// User-chosen display label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Most recently announced self-name from the peer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_announced_name: Option<String>,
    /// Most recently announced profile image ticket from the peer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_announced_profile_image_ticket: Option<String>,
    /// Durably stored online/offline observations.
    #[serde(default)]
    pub status: FriendStatus,
    /// Recently observed endpoint addresses, newest first.
    #[serde(default)]
    pub known_addrs: Vec<EndpointAddr>,
    /// Last time the durable address list changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub addrs_updated_at_unix_ms: Option<u64>,
    /// Current relationship state with this peer.
    #[serde(default)]
    pub relationship: FriendRelationship,
    /// Rooms for which we have exchanged a ticket with this friend.
    #[serde(default, with = "topic_ticket_map")]
    pub rooms: BTreeMap<TopicId, Ticket>,
    /// The explicit one-to-one conversation for this stable friend identity.
    ///
    /// This is intentionally separate from `rooms`: room tickets are retained
    /// for backwards-compatible manual joins and shared rooms, while this
    /// field identifies the contact's direct conversation unambiguously.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direct_conversation: Option<DirectConversation>,
    /// Mailbox key authenticated from the friend's signed control message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mailbox_public_key: Option<MailboxPublicKey>,
}

mod topic_ticket_map {
    use super::*;

    pub fn serialize<S>(
        map: &BTreeMap<TopicId, Ticket>,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        map.iter().collect::<Vec<_>>().serialize(serializer)
    }

    pub fn deserialize<'de, D>(
        deserializer: D,
    ) -> std::result::Result<BTreeMap<TopicId, Ticket>, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let entries = Vec::<(TopicId, Ticket)>::deserialize(deserializer)?;
        Ok(entries.into_iter().collect())
    }
}

impl FriendRecord {
    /// Merge observed endpoint addresses, keeping newest entries first and bounded.
    pub fn record_addrs(&mut self, addrs: impl IntoIterator<Item = EndpointAddr>) {
        let mut merged = Vec::new();
        for addr in addrs {
            if !merged
                .iter()
                .any(|existing: &EndpointAddr| existing == &addr)
            {
                merged.push(addr);
            }
        }
        for addr in self.known_addrs.drain(..) {
            if !merged.iter().any(|existing| existing == &addr) {
                merged.push(addr);
            }
        }
        merged.truncate(MAX_KNOWN_ADDRS);
        if merged != self.known_addrs {
            self.known_addrs = merged;
            self.addrs_updated_at_unix_ms = Some(now_unix_ms());
        }
    }

    /// Record a room ticket exchanged with this friend.
    pub fn record_room(&mut self, topic: TopicId, ticket: Ticket) {
        self.rooms.insert(topic, ticket);
    }

    /// Set or replace the designated one-to-one conversation.
    pub fn set_direct_conversation(
        &mut self,
        topic: TopicId,
        state: DirectConversationState,
    ) -> &mut DirectConversation {
        self.direct_conversation = Some(DirectConversation { topic, state });
        self.direct_conversation
            .as_mut()
            .expect("direct conversation was just inserted")
    }

    /// Return the designated one-to-one conversation, if negotiated or known.
    pub fn direct_conversation(&self) -> Option<&DirectConversation> {
        self.direct_conversation.as_ref()
    }

    /// Record a mailbox key received in a signed control message.
    pub fn set_mailbox_public_key(&mut self, mailbox: MailboxPublicKey) {
        self.mailbox_public_key = Some(mailbox);
    }

    /// Remove all room references associated with a topic.
    ///
    /// Returns `true` if any room metadata was removed.
    pub fn remove_room(&mut self, topic: &TopicId) -> bool {
        let mut changed = self.rooms.remove(topic).is_some();
        if self
            .direct_conversation
            .as_ref()
            .is_some_and(|conversation| conversation.topic == *topic)
        {
            // Mark as Archived rather than clearing entirely so the
            // net event handler can distinguish "deleted by user"
            // from "never had a conversation" and won't auto-recreate
            // the sidebar entry on the next incoming message.
            self.direct_conversation = Some(DirectConversation {
                topic: *topic,
                state: DirectConversationState::Archived,
            });
            changed = true;
        }
        changed
    }

    /// Human-friendly label for display.
    pub fn display_label(&self, _id: &FriendId, peer: &PublicKey) -> String {
        crate::peer_names::resolve_peer_name(
            peer,
            self.label.as_deref(),
            None, // profile display name not available in library context
            self.last_announced_name.as_deref(),
            None, // session name not available here
        )
    }
}

/// Versioned persistent friends list.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FriendsStore {
    /// Format version for future migrations.
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    /// Friends indexed by their stable public key string.
    #[serde(default)]
    pub friends: BTreeMap<FriendId, FriendRecord>,
    /// Data directory used for load/save operations.
    #[serde(skip)]
    data_dir: PathBuf,
}

impl Default for FriendsStore {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            friends: BTreeMap::new(),
            data_dir: PathBuf::new(),
        }
    }
}

impl FriendsStore {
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

    /// Return the on-disk friends file path.
    pub fn file_path(&self) -> PathBuf {
        friends_file_path(&self.data_dir)
    }

    /// Load the friends store from disk.
    ///
    /// Missing files are treated as an empty store. Corrupt JSON or invalid
    /// friend ids return an error so callers can decide whether to fall back.
    pub fn load(data_dir: impl AsRef<Path>) -> Result<Self> {
        let data_dir = data_dir.as_ref();
        let path = friends_file_path(data_dir);
        if !path.exists() {
            debug!(path = %path.display(), "friends file not found, returning empty store");
            return Ok(Self::empty_at(data_dir));
        }

        let raw = fs::read_to_string(&path)
            .with_std_context(|_| format!("failed to read friends file {}", path.display()))?;
        let mut store: Self = serde_json::from_str(&raw)
            .with_std_context(|_| format!("failed to parse friends file {}", path.display()))?;

        if !(1..=SCHEMA_VERSION).contains(&store.schema_version) {
            return Err(n0_error::anyerr!(
                "unsupported friends schema version {} in {}",
                store.schema_version,
                path.display()
            ));
        }
        // Version 1 had no durable addressing or room fields. They are
        // serde-defaulted above; normalise the version on the next save.
        store.schema_version = SCHEMA_VERSION;

        // Migrate deprecated relationship variants (v3 → v4):
        // OutgoingPending/IncomingPending are now tracked exclusively via
        // FriendRequestStore.  Reset them to NotFriend so the friend record
        // is not in a stale pending state after migration.  The actual request
        // records live in friend_requests.json and are unaffected.
        for record in store.friends.values_mut() {
            #[allow(deprecated)]
            match record.relationship {
                FriendRelationship::OutgoingPending | FriendRelationship::IncomingPending => {
                    record.relationship = FriendRelationship::NotFriend;
                }
                _ => {}
            }
        }

        for id in store.friends.keys() {
            id.parse_public_key().with_std_context(|_| {
                format!("invalid friend id in {}: {}", path.display(), id.as_str())
            })?;
        }

        store.data_dir = data_dir.to_path_buf();
        info!(
            path = %path.display(),
            count = store.friends.len(),
            "friends store loaded"
        );
        Ok(store)
    }

    /// Load a store, logging and falling back to an empty store on failure.
    pub fn load_or_default(data_dir: impl AsRef<Path>) -> Self {
        let data_dir = data_dir.as_ref();
        match Self::load(data_dir) {
            Ok(store) => {
                // NOTE: no relationship migration here.  A peer record may hold
                // an active direct conversation while remaining NotFriend —
                // opening a chat no longer implies friendship.  Peers stay in
                // Discover until a friend request is explicitly accepted, so
                // records with direct_conversation must NOT be upgraded to
                // Friends on load.
                store
            }
            Err(err) => {
                eprintln!(
                    "warning: starting with an empty friends list; failed to load {}: {err}",
                    friends_file_path(data_dir).display()
                );
                Self::empty_at(data_dir)
            }
        }
    }

    /// Save the friends store to SQLite as a JSON blob.
    pub fn save_to_sqlite(&self, storage: &Storage) -> Result<()> {
        let value = serde_json::to_string(self)
            .with_std_context(|_| "serialise friends store for SQLite")?;
        storage.kv_set("friends", &value)
    }

    pub(crate) fn persist_in_transaction(&self, tx: &rusqlite::Transaction<'_>) -> Result<()> {
        let value = serde_json::to_string(self)
            .with_std_context(|_| "serialise friends store for SQLite")?;
        tx.execute_batch("CREATE TABLE IF NOT EXISTS kv_store (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at_ms INTEGER NOT NULL);")
            .std_context("ensure friends kv table in relationship transaction")?;
        let updated_at_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64;
        tx.execute("INSERT INTO kv_store(key,value,updated_at_ms) VALUES('friends',?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value, updated_at_ms=excluded.updated_at_ms", rusqlite::params![value, updated_at_ms])
            .std_context("persist friends in relationship transaction")?;
        Ok(())
    }

    /// Load the friends store from SQLite, falling back to empty if not found.
    pub fn load_from_sqlite(storage: &Storage, data_dir: impl Into<PathBuf>) -> Self {
        let data_dir = data_dir.into();
        match storage.kv_get("friends") {
            Ok(Some(value)) => match serde_json::from_str::<Self>(&value) {
                Ok(mut store) => {
                    // The serialised form has `data_dir` skipped, so the
                    // deserialised store arrives unbound — rebind it or the
                    // JSON fallback save reports "no data directory bound"
                    // forever after the first SQLite write.
                    store.data_dir = data_dir;
                    store
                }
                Err(err) => {
                    tracing::warn!(
                        "failed to parse friends store from SQLite: {err}; \
                             falling back to empty store"
                    );
                    Self::empty_at(data_dir)
                }
            },
            Ok(None) => {
                tracing::debug!("no friends store in SQLite, starting empty");
                Self::empty_at(data_dir)
            }
            Err(err) => {
                tracing::warn!(
                    "failed to read friends store from SQLite: {err}; \
                     falling back to empty store"
                );
                Self::empty_at(data_dir)
            }
        }
    }

    /// Number of friends in the store.
    pub fn len(&self) -> usize {
        self.friends.len()
    }

    /// Whether the store is empty.
    pub fn is_empty(&self) -> bool {
        self.friends.is_empty()
    }

    /// Immutable iterator over all friends.
    pub fn iter(&self) -> impl Iterator<Item = (&FriendId, &FriendRecord)> {
        self.friends.iter()
    }

    /// Insert or update a friend record.
    pub fn upsert(&mut self, id: FriendId, record: FriendRecord) {
        let is_new = !self.friends.contains_key(&id);
        self.friends.insert(id.clone(), record);
        debug!(friend = %id.as_str(), is_new, "friend upserted");
    }

    /// Remove a friend by id.
    pub fn remove(&mut self, id: &FriendId) -> Option<FriendRecord> {
        let removed = self.friends.remove(id);
        if removed.is_some() {
            info!(friend = %id.as_str(), "friend removed");
        }
        removed
    }

    /// Remove all room references associated with a topic.
    ///
    /// Returns the number of friend records that were modified.
    pub fn remove_room(&mut self, topic: &TopicId) -> usize {
        let mut changed = 0;
        for record in self.friends.values_mut() {
            if record.remove_room(topic) {
                changed += 1;
            }
        }
        if changed > 0 {
            debug!(?topic, count = changed, "friend rooms removed");
        }
        changed
    }

    /// Get a friend record by id.
    pub fn get(&self, id: &FriendId) -> Option<&FriendRecord> {
        self.friends.get(id)
    }

    /// Get a mutable friend record by id.
    pub fn get_mut(&mut self, id: &FriendId) -> Option<&mut FriendRecord> {
        self.friends.get_mut(id)
    }

    /// Ensure a friend exists and return a mutable record reference.
    pub fn ensure_friend(&mut self, id: FriendId) -> &mut FriendRecord {
        self.friends.entry(id).or_default()
    }

    /// Mark a peer online and update its last-seen timestamp.
    pub fn mark_online(&mut self, id: FriendId) -> &mut FriendRecord {
        let record = self.ensure_friend(id.clone());
        record.status.online = true;
        record.status.last_seen_at_unix_ms = Some(now_unix_ms());
        debug!(friend = %id.as_str(), "friend marked online");
        record
    }

    /// Mark a peer offline and update its last-offline timestamp.
    pub fn mark_offline(&mut self, id: FriendId) -> &mut FriendRecord {
        let record = self.ensure_friend(id.clone());
        record.status.online = false;
        record.status.last_offline_at_unix_ms = Some(now_unix_ms());
        debug!(friend = %id.as_str(), "friend marked offline");
        record
    }

    /// Update the user-facing label for a peer.
    pub fn set_label(&mut self, id: FriendId, label: impl Into<String>) -> &mut FriendRecord {
        let record = self.ensure_friend(id.clone());
        record.label = Some(label.into());
        debug!(friend = %id.as_str(), "friend label set");
        record
    }

    /// Update the last announced name from a peer.
    pub fn set_last_announced_name(
        &mut self,
        id: FriendId,
        name: impl Into<String>,
    ) -> &mut FriendRecord {
        let record = self.ensure_friend(id.clone());
        record.last_announced_name = Some(name.into());
        debug!(friend = %id.as_str(), "friend last announced name updated");
        record
    }

    /// Set the relationship state for a friend record.
    pub fn set_relationship(
        &mut self,
        id: FriendId,
        relationship: FriendRelationship,
    ) -> &mut FriendRecord {
        let record = self.ensure_friend(id.clone());
        let old = record.relationship;
        record.relationship = relationship;
        if old != relationship {
            info!(friend = %id.as_str(), ?old, new = ?relationship, "friend relationship changed");
        }
        record
    }

    /// Update the last announced profile image ticket from a peer.
    pub fn set_last_announced_profile_image_ticket(
        &mut self,
        id: FriendId,
        ticket: impl Into<String>,
    ) -> &mut FriendRecord {
        let record = self.ensure_friend(id);
        record.last_announced_profile_image_ticket = Some(ticket.into());
        record
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(name: &str) -> PathBuf {
        let mut dir = std::env::temp_dir();
        let suffix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        dir.push(format!("boru-friends-{name}-{suffix}"));
        dir
    }

    #[test]
    fn load_missing_returns_empty_store() {
        let dir = temp_dir("missing");
        let store = FriendsStore::load(&dir).expect("load missing");
        assert!(store.is_empty());
        assert_eq!(store.data_dir(), dir.as_path());
    }

    #[test]
    fn save_then_load_round_trips() {
        let dir = temp_dir("roundtrip");
        let storage = Storage::open(&dir).expect("open storage");
        let mut store = FriendsStore::empty_at(&dir);
        let pk = iroh::SecretKey::generate().public();
        let id = FriendId::from_public_key(pk);
        store.set_label(id.clone(), "Bob");
        store.mark_online(id.clone());
        store.save_to_sqlite(&storage).expect("save to sqlite");

        let reloaded = FriendsStore::load_from_sqlite(&storage, &dir);
        assert_eq!(reloaded.len(), 1);
        let record = reloaded.get(&id).expect("friend exists");
        assert_eq!(record.label.as_deref(), Some("Bob"));
        assert!(record.status.online);
        assert!(record.status.last_seen_at_unix_ms.is_some());
    }

    #[test]
    fn known_addrs_are_deduplicated_and_capped() {
        let mut record = FriendRecord::default();
        let addrs: Vec<_> = (0..7)
            .map(|_| EndpointAddr::new(iroh::SecretKey::generate().public()))
            .collect();
        record.record_addrs(addrs[..5].iter().cloned());
        record.record_addrs(addrs[4..].iter().cloned());
        assert_eq!(record.known_addrs.len(), 5);
        assert_eq!(record.known_addrs[0], addrs[4]);
        assert!(record.addrs_updated_at_unix_ms.is_some());
    }

    #[test]
    fn old_schema_without_new_fields_loads() {
        let dir = temp_dir("migration");
        fs::create_dir_all(&dir).expect("create test dir");
        let pk = iroh::SecretKey::generate().public();
        let raw = serde_json::json!({
            "schema_version": 1,
            "friends": { pk.to_string(): { "label": "Old" } }
        });
        fs::write(friends_file_path(&dir), raw.to_string()).expect("write old file");
        let store = FriendsStore::load(&dir).expect("load old friends file");
        let record = store
            .get(&FriendId::from_public_key(pk))
            .expect("friend exists");
        assert!(record.known_addrs.is_empty());
        assert!(record.rooms.is_empty());
        assert_eq!(store.schema_version, SCHEMA_VERSION);
    }

    #[test]
    fn save_then_load_preserves_address_and_room_data() {
        let dir = temp_dir("rich-roundtrip");
        let storage = Storage::open(&dir).expect("open storage");
        let mut store = FriendsStore::empty_at(&dir);
        let pk = iroh::SecretKey::generate().public();
        let id = FriendId::from_public_key(pk);
        let topic = TopicId::from_bytes([7; 32]);
        let ticket = Ticket {
            topic,
            peers: vec![EndpointAddr::new(pk)],
            discovery_secret: None,
        };
        store
            .ensure_friend(id.clone())
            .record_addrs(ticket.peers.clone());
        store
            .ensure_friend(id.clone())
            .record_room(topic, ticket.clone());
        store.save_to_sqlite(&storage).expect("save to sqlite");

        let reloaded = FriendsStore::load_from_sqlite(&storage, &dir);
        let record = reloaded.get(&id).expect("friend");
        assert_eq!(record.known_addrs, ticket.peers);
        assert_eq!(record.rooms.get(&topic), Some(&ticket));
    }

    #[test]
    fn save_then_load_preserves_direct_conversation() {
        let dir = temp_dir("direct-conversation-roundtrip");
        let storage = Storage::open(&dir).expect("open storage");
        let mut store = FriendsStore::empty_at(&dir);
        let pk = iroh::SecretKey::generate().public();
        let id = FriendId::from_public_key(pk);
        let topic = TopicId::from_bytes([9; 32]);
        store
            .ensure_friend(id.clone())
            .set_direct_conversation(topic, DirectConversationState::Active);
        store.save_to_sqlite(&storage).expect("save to sqlite");

        let reloaded = FriendsStore::load_from_sqlite(&storage, &dir);
        let conversation = reloaded
            .get(&id)
            .and_then(FriendRecord::direct_conversation)
            .expect("direct conversation");
        assert_eq!(conversation.topic, topic);
        assert_eq!(conversation.state, DirectConversationState::Active);
    }

    #[test]
    fn schema_v2_without_direct_conversation_still_loads() {
        let dir = temp_dir("direct-conversation-migration");
        fs::create_dir_all(&dir).expect("create test dir");
        let pk = iroh::SecretKey::generate().public();
        let raw = serde_json::json!({
            "schema_version": 2,
            "friends": { pk.to_string(): { "label": "Legacy" } }
        });
        fs::write(friends_file_path(&dir), raw.to_string()).expect("write old file");

        let store = FriendsStore::load(&dir).expect("load legacy friends file");
        let record = store
            .get(&FriendId::from_public_key(pk))
            .expect("friend exists");
        assert!(record.direct_conversation().is_none());
        assert_eq!(store.schema_version, SCHEMA_VERSION);
    }

    #[test]
    fn invalid_json_is_rejected() {
        let dir = temp_dir("invalid");
        fs::create_dir_all(&dir).expect("create test dir");
        fs::write(friends_file_path(&dir), "not json").expect("write invalid file");
        let err = FriendsStore::load(&dir).expect_err("invalid friends file should fail");
        assert!(err.to_string().contains("failed to parse friends file"));
    }
}
