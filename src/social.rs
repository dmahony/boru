//! Local profile timeline and friends-only home feed operations.
//!
//! This service is deliberately transport-agnostic. It reads and writes the
//! shared SQLite database and applies the explicit friends roster at read time;
//! network adapters can reuse the same projection without creating a second
//! identity, cache, or retry worker.

use std::{
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

use iroh::{PublicKey, SecretKey};
use n0_error::{Result, StdResultExt};

use crate::{
    friends::{FriendId, FriendRelationship, FriendsStore},
    social_protocol::{SignedSocialEvent, SocialEvent},
    storage::{SocialPostRow, Storage},
};

/// Maximum text size for a first-release social post.
pub const MAX_SOCIAL_POST_BYTES: usize = crate::social_types::MAX_SOCIAL_POST_BYTES;
/// Maximum number of posts returned by one page.
pub const MAX_SOCIAL_PAGE_SIZE: usize = crate::social_types::MAX_SOCIAL_PAGE_SIZE;

/// A stable keyset cursor for chronological feed pagination.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SocialFeedCursor {
    /// Signed creation timestamp of the last returned post.
    pub created_at_ms: u64,
    /// Post id of the last returned post, used as a tie-breaker.
    pub post_id: [u8; 32],
    /// Immutable upper bound captured on the first page.
    pub snapshot_max_seq: u64,
}

/// First page snapshot upper bound; pass it to every subsequent page.
pub type SocialFeedSnapshot = u64;

/// Safe post data exposed to profile and home screens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SocialPostRead {
    /// Unified durable insertion sequence for snapshot pagination.
    pub projection_seq: u64,
    /// Immutable snapshot boundary used for every page in this traversal.
    pub snapshot_max_seq: u64,
    /// Stable post identifier.
    pub post_id: [u8; 32],
    /// Author's stable public identity.
    pub author_id: [u8; 32],
    /// Monotonic sequence allocated by the author.
    pub author_seq: u64,
    /// Signed creation time in UTC milliseconds.
    pub created_at_ms: u64,
    /// User-authored text.
    pub body: String,
    /// Signed audience policy.
    pub audience: crate::social_types::Audience,
    /// Signed attachment manifest.
    pub attachments: Vec<crate::social_types::AttachmentManifest>,
}

/// Result of creating a post.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreatedSocialPost {
    /// Stable post identifier.
    pub post_id: [u8; 32],
    /// Author sequence allocated for this post.
    pub author_seq: u64,
    /// Canonical event identifier from the domain-separated event model.
    pub event_id: [u8; 32],
    /// Whether this call inserted a new row rather than replaying a request.
    pub inserted: bool,
}
/// Durable result of applying a verified remote event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteSocialEventOutcome {
    /// A newly verified event was durably reduced.
    Applied,
    /// The exact signed event was already durably reduced.
    Duplicate,
    /// The author's sequence is quarantined and needs reconciliation.
    RecoveryRequired,
    /// Signature, identity, or accepted-friend authorization failed.
    Unauthorized,
}

/// Application service for local social timelines and the home newsfeed.
#[derive(Debug, Clone)]
pub struct SocialService {
    storage: Storage,
    local_identity: PublicKey,
    publish_authority: Option<SocialPublishAuthority>,
}

/// App-owned publishing capability bound to the live authorized friends store.
#[derive(Clone, Debug)]
pub struct SocialPublishAuthority {
    signing_key: SecretKey,
    friends: Arc<Mutex<FriendsStore>>,
}

impl SocialPublishAuthority {
    /// Bind the runtime-owned signing key to the application's shared friends store.
    pub fn new(signing_key: SecretKey, friends: Arc<Mutex<FriendsStore>>) -> Self {
        Self {
            signing_key,
            friends,
        }
    }

    /// Identity corresponding to the retained signing capability.
    pub fn local_identity(&self) -> PublicKey {
        self.signing_key.public()
    }

    /// Snapshot accepted friends for recipient planning. Treat this as advisory;
    /// permission must be checked again immediately before each send.
    pub fn authorization_snapshot(&self) -> Vec<PublicKey> {
        self.friends
            .lock()
            .map(|friends| {
                friends
                    .iter()
                    .filter_map(|(id, record)| {
                        if record.relationship == FriendRelationship::Friends {
                            id.parse_public_key().ok()
                        } else {
                            None
                        }
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Recheck send permission against the current friends store.
    pub fn authorize_send(&self, peer: PublicKey) -> bool {
        self.friends
            .lock()
            .is_ok_and(|friends| is_friend(&friends, peer))
    }

    /// Sign an event with the retained runtime-owned key.
    pub fn sign_event(&self, event: SocialEvent) -> postcard::Result<SignedSocialEvent> {
        SignedSocialEvent::sign(&self.signing_key, event)
    }
}

impl SocialService {
    /// Create a service over the existing Boru storage and identity.
    pub fn new(storage: Storage, local_identity: PublicKey) -> Self {
        Self {
            storage,
            local_identity,
            publish_authority: None,
        }
    }

    /// Create a publishing service using the runtime-owned signing capability.
    pub fn with_publish_authority(storage: Storage, authority: SocialPublishAuthority) -> Self {
        let local_identity = authority.local_identity();
        Self {
            storage,
            local_identity,
            publish_authority: Some(authority),
        }
    }

    /// Persist the current local-author draft. Call from a storage worker, not
    /// from an Iced update/view callback; SQLite access is blocking.
    pub fn save_draft(
        &self,
        draft: &crate::storage::SocialDraftRow,
    ) -> std::result::Result<(), crate::social_types::SocialServiceError> {
        self.validate_draft(draft)?;
        self.storage
            .save_social_draft(self.local_identity.as_bytes(), draft)
            .map_err(|error| crate::social_types::SocialServiceError::Storage(error.to_string()))
    }

    /// Reload a local-author draft after navigation or process restart.
    pub fn get_draft(
        &self,
        draft_id: &str,
    ) -> std::result::Result<
        Option<crate::storage::SocialDraftRow>,
        crate::social_types::SocialServiceError,
    > {
        self.storage
            .get_social_draft(self.local_identity.as_bytes(), draft_id)
            .map_err(|error| crate::social_types::SocialServiceError::Storage(error.to_string()))
    }

    /// Remove a draft only after its caller has successfully consumed it.
    pub fn delete_draft(
        &self,
        draft_id: &str,
    ) -> std::result::Result<bool, crate::social_types::SocialServiceError> {
        self.storage
            .delete_social_draft(self.local_identity.as_bytes(), draft_id)
            .map_err(|error| crate::social_types::SocialServiceError::Storage(error.to_string()))
    }

    fn validate_draft(
        &self,
        draft: &crate::storage::SocialDraftRow,
    ) -> std::result::Result<(), crate::social_types::SocialServiceError> {
        use crate::social_types::SocialServiceError;
        if draft.draft_id.is_empty()
            || draft.draft_id.len() > 128
            || draft.request_id.is_empty()
            || draft.request_id.len() > 128
        {
            return Err(SocialServiceError::InvalidInput);
        }
        crate::social_types::validate_social_content(&draft.body, &draft.attachments)
            .map_err(|_| SocialServiceError::InvalidInput)?;
        if draft.created_at_ms > crate::social_types::MAX_SOCIAL_INTEGER
            || draft.updated_at_ms > crate::social_types::MAX_SOCIAL_INTEGER
        {
            return Err(SocialServiceError::IntegerOutOfRange);
        }
        Ok(())
    }

    /// Persist a local post idempotently under a durable request id.
    pub fn create_post(
        &self,
        request_id: &str,
        body: &str,
        created_at_ms: Option<u64>,
    ) -> Result<CreatedSocialPost> {
        self.create_post_with_metadata(
            request_id,
            body,
            crate::social_types::Audience::Friends,
            &[],
            created_at_ms,
        )
    }

    /// Persist a local post and its signed audience/attachment metadata.
    pub fn create_post_with_metadata(
        &self,
        request_id: &str,
        body: &str,
        audience: crate::social_types::Audience,
        attachments: &[crate::social_types::AttachmentManifest],
        created_at_ms: Option<u64>,
    ) -> Result<CreatedSocialPost> {
        let body = body.trim();
        if body.is_empty() {
            return Err(n0_error::anyerr!("social post must not be empty"));
        }
        crate::social_types::validate_social_content(body, attachments)
            .map_err(|error| n0_error::anyerr!(error))?;
        if request_id.trim().is_empty() || request_id.len() > 128 {
            return Err(n0_error::anyerr!("social request id must not be empty"));
        }
        let created_at_ms = created_at_ms.unwrap_or_else(now_ms);
        if created_at_ms > crate::social_types::MAX_SOCIAL_INTEGER {
            return Err(n0_error::anyerr!("social post timestamp is out of range"));
        }
        let mut post_id = [0u8; 32];
        getrandom::fill(&mut post_id).std_context("generate social post id")?;
        let request_bytes =
            if audience == crate::social_types::Audience::Friends && attachments.is_empty() {
                let mut bytes = Vec::with_capacity(body.len() + 8);
                bytes.extend_from_slice(body.as_bytes());
                bytes.extend_from_slice(&created_at_ms.to_be_bytes());
                bytes
            } else {
                postcard::to_stdvec(&(body, audience, attachments, created_at_ms))
                    .map_err(|error| n0_error::anyerr!("encode social create request: {error}"))?
            };
        let request_hash = *blake3::hash(&request_bytes).as_bytes();
        let authority = self.publish_authority.as_ref().ok_or_else(|| {
            n0_error::anyerr!("local social publishing requires runtime publish authority")
        })?;
        let row = self.storage.create_social_post(
            self.local_identity.as_bytes(),
            request_id,
            &request_hash,
            &post_id,
            body,
            audience,
            attachments,
            created_at_ms,
            |author_seq| {
                authority
                    .sign_event(SocialEvent::Create {
                        post_id,
                        author_seq,
                        created_at_ms,
                        audience,
                        body: body.to_owned(),
                        attachments: attachments.to_vec(),
                    })
                    .map_err(|error| anyhow::anyhow!("sign social create: {error}"))
            },
            None,
        )?;
        let post_id: [u8; 32] = row
            .post_id
            .try_into()
            .map_err(|_| n0_error::anyerr!("stored social post id has invalid length"))?;
        Ok(CreatedSocialPost {
            post_id,
            author_seq: row.author_seq,
            event_id: row.event_id,
            inserted: row.inserted,
        })
    }

    /// Return the exact signed Create envelope persisted when the post was created.
    pub fn get_create_proof(&self, post_id: [u8; 32]) -> Result<SignedSocialEvent> {
        let (event_id, encoded) = self
            .storage
            .get_local_social_create_proof(self.local_identity.as_bytes(), &post_id)?
            .ok_or_else(|| n0_error::anyerr!("signed social Create proof not found"))?;
        let signed: SignedSocialEvent = postcard::from_bytes(&encoded)
            .map_err(|error| n0_error::anyerr!("decode stored social Create proof: {error}"))?;
        if signed.author != self.local_identity || !signed.verify() {
            return Err(n0_error::anyerr!("stored social Create proof is invalid"));
        }
        let model = crate::social_protocol::model_event(signed.author, &signed.event)
            .map_err(|error| n0_error::anyerr!("stored social Create model: {error}"))?;
        let actual = match model {
            crate::social_types::SocialEventModel::Create { event_id, .. } => event_id.0,
            _ => return Err(n0_error::anyerr!("stored social proof is not a Create")),
        };
        if actual != event_id {
            return Err(n0_error::anyerr!("stored social Create event id mismatch"));
        }
        Ok(signed)
    }

    /// Permanently tombstone one of the local author's posts.
    pub fn delete_post(
        &self,
        request_id: &str,
        post_id: [u8; 32],
        deleted_at_ms: Option<u64>,
    ) -> Result<bool> {
        if request_id.trim().is_empty() {
            return Err(n0_error::anyerr!("social request id must not be empty"));
        }
        let request_hash = *blake3::hash(&post_id).as_bytes();
        let deleted_at_ms = deleted_at_ms.unwrap_or_else(now_ms);
        let authority = self.publish_authority.as_ref().ok_or_else(|| {
            n0_error::anyerr!("local social publishing requires runtime publish authority")
        })?;
        let create_proof = self.get_create_proof(post_id)?;
        let (create_author_seq, create_event_id) = match &create_proof.event {
            SocialEvent::Create { author_seq, .. } => {
                let model =
                    crate::social_protocol::model_event(create_proof.author, &create_proof.event)
                        .map_err(|error| n0_error::anyerr!("model Create proof: {error}"))?;
                let event_id = match model {
                    crate::social_types::SocialEventModel::Create { event_id, .. } => event_id.0,
                    _ => return Err(n0_error::anyerr!("stored proof is not Create")),
                };
                (*author_seq, event_id)
            }
            _ => return Err(n0_error::anyerr!("stored proof is not Create")),
        };
        self.storage.delete_social_post(
            self.local_identity.as_bytes(),
            request_id,
            &request_hash,
            &post_id,
            create_author_seq,
            create_event_id,
            deleted_at_ms,
            |author_seq| {
                authority
                    .sign_event(SocialEvent::DeleteV2 {
                        post_id,
                        author_seq,
                        deleted_at_ms,
                        create_author_seq,
                        create_event_id,
                    })
                    .map_err(|error| anyhow::anyhow!("sign social delete: {error}"))
            },
            None,
        )
    }

    /// Apply a signed event only when its author is an accepted friend.
    /// Signature verification happens before touching SQLite, and duplicate or
    /// stale events are harmless no-ops for reconnect/history replay.
    pub fn apply_remote_event(
        &self,
        friends: &FriendsStore,
        signed: &SignedSocialEvent,
    ) -> Result<RemoteSocialEventOutcome> {
        if !signed.verify()
            || signed.author == self.local_identity
            || !is_friend(friends, signed.author)
        {
            return Ok(RemoteSocialEventOutcome::Unauthorized);
        }
        if let SocialEvent::Create {
            body, attachments, ..
        } = &signed.event
        {
            crate::social_types::validate_social_content(body, attachments)
                .map_err(|error| n0_error::anyerr!(error))?;
        }
        if let SocialEvent::DeleteV2 {
            post_id,
            create_author_seq,
            create_event_id,
            ..
        } = &signed.event
        {
            let author_id = *signed.author.as_bytes();
            if !self.storage.verify_create_reference(
                &author_id,
                post_id,
                *create_author_seq,
                create_event_id,
            )? {
                return Ok(RemoteSocialEventOutcome::Unauthorized);
            }
        }
        let author_id = *signed.author.as_bytes();
        let model = crate::social_protocol::model_event(signed.author, &signed.event)
            .map_err(|e| n0_error::anyerr!("canonical social event: {e}"))?;
        let event_id = match &model {
            crate::social_types::SocialEventModel::Create { event_id, .. }
            | crate::social_types::SocialEventModel::Delete { event_id, .. }
            | crate::social_types::SocialEventModel::DeleteV2 { event_id, .. } => event_id.0,
        };
        let signed_bytes = crate::social_protocol::encode(signed)
            .map_err(|e| n0_error::anyerr!("encode signed social envelope: {e}"))?;
        match &signed.event {
            SocialEvent::Create {
                post_id,
                author_seq,
                created_at_ms,
                audience,
                body,
                attachments,
                ..
            } => self
                .storage
                .apply_remote_social_event_with_cursor(
                    self.local_identity.as_bytes(),
                    signed.author.as_bytes(),
                    &author_id,
                    post_id,
                    *author_seq,
                    *created_at_ms,
                    Some(body),
                    *audience,
                    attachments,
                    None,
                    &event_id,
                    &signed_bytes,
                    now_ms(),
                    None,
                )
                .map(map_remote_event_outcome),
            SocialEvent::Delete {
                post_id,
                author_seq,
                deleted_at_ms,
            }
            | SocialEvent::DeleteV2 {
                post_id,
                author_seq,
                deleted_at_ms,
                ..
            } => self
                .storage
                .apply_remote_social_event_with_cursor(
                    self.local_identity.as_bytes(),
                    signed.author.as_bytes(),
                    &author_id,
                    post_id,
                    *author_seq,
                    0,
                    None,
                    crate::social_types::Audience::Friends,
                    &[],
                    Some(*deleted_at_ms),
                    &event_id,
                    &signed_bytes,
                    now_ms(),
                    None,
                )
                .map(map_remote_event_outcome),
        }
    }

    /// Queue one already-signed event for an accepted friend. The event is
    /// persisted before a network worker is allowed to acknowledge enqueue.
    pub fn queue_event_for_friend(
        &self,
        friends: &FriendsStore,
        peer: PublicKey,
        signed: &SignedSocialEvent,
        next_attempt_at_ms: u64,
    ) -> Result<bool> {
        if !signed.verify() || signed.author != self.local_identity || !is_friend(friends, peer) {
            return Ok(false);
        }
        let (post_id, author_seq) = match &signed.event {
            SocialEvent::Create {
                post_id,
                author_seq,
                ..
            }
            | SocialEvent::Delete {
                post_id,
                author_seq,
                ..
            }
            | SocialEvent::DeleteV2 {
                post_id,
                author_seq,
                ..
            } => (*post_id, *author_seq),
        };
        let event =
            crate::social_protocol::encode(signed).map_err(|error| n0_error::anyerr!(error))?;
        self.storage.enqueue_social_sync(
            peer.as_bytes(),
            self.local_identity.as_bytes(),
            &post_id,
            author_seq,
            &event,
            next_attempt_at_ms,
        )?;
        Ok(true)
    }

    /// Return durable sync work for a transport worker.
    pub fn due_sync_events(
        &self,
        now_ms: u64,
        limit: usize,
    ) -> Result<Vec<crate::storage::SocialSyncOutboxRow>> {
        self.storage.list_due_social_sync(now_ms, limit)
    }

    /// Return durable peer-independent intents awaiting fanout.
    pub(crate) fn due_dispatch_intents(
        &self,
        limit: usize,
    ) -> Result<Vec<crate::storage::SocialDispatchIntent>> {
        self.storage.list_social_dispatch_intents(limit)
    }

    /// Materialize peer delivery rows and complete one intent atomically.
    pub(crate) fn complete_dispatch_intent(
        &self,
        intent: &crate::storage::SocialDispatchIntent,
        peers: &[([u8; 32], u64)],
    ) -> Result<()> {
        self.storage.complete_social_dispatch_intent(intent, peers)
    }

    /// Rebuild a queued event from authoritative local post/tombstone data.
    /// The encoded outbox envelope is only decoded to cross-check its content;
    /// its signature is never trusted for peer transmission.
    pub fn reconstruct_sync_event(
        &self,
        row: &crate::storage::SocialSyncOutboxRow,
        secret: &iroh::SecretKey,
    ) -> Result<SignedSocialEvent> {
        let author: [u8; 32] = row
            .author_id
            .as_slice()
            .try_into()
            .map_err(|_| n0_error::anyerr!("social outbox author id has invalid length"))?;
        if author != *self.local_identity.as_bytes() || author != *secret.public().as_bytes() {
            return Err(n0_error::anyerr!(
                "social outbox author does not match local identity"
            ));
        }
        let post_id: [u8; 32] = row
            .post_id
            .as_slice()
            .try_into()
            .map_err(|_| n0_error::anyerr!("social outbox post id has invalid length"))?;
        // The outbox payload may use an older wire shape. Its row is retained
        // for delivery bookkeeping, while the authoritative post/tombstone is
        // the sole source used to reconstruct and re-sign the current event.
        let authoritative = self
            .storage
            .list_social_events_after(&author, row.author_seq.saturating_sub(1), 2)?
            .into_iter()
            .find(|event| {
                event.author_seq == row.author_seq && event.post_id.as_slice() == post_id
            });
        let Some(authoritative) = authoritative else {
            let signed: SignedSocialEvent = postcard::from_bytes(&row.event)
                .map_err(|e| n0_error::anyerr!("decode queued social event: {e}"))?;
            if signed.author != self.local_identity || !signed.verify() {
                return Err(n0_error::anyerr!(
                    "queued social event is not locally authentic"
                ));
            }
            return Ok(signed);
        };
        if authoritative.author_id.as_slice() != author
            || authoritative.author_seq != row.author_seq
            || authoritative.post_id.as_slice() != post_id
        {
            return Err(n0_error::anyerr!(
                "social outbox row does not match authoritative event"
            ));
        }
        let event = match (authoritative.body, authoritative.deleted_at_ms) {
            (Some(body), None) => SocialEvent::Create {
                post_id,
                author_seq: authoritative.author_seq,
                created_at_ms: authoritative.created_at_ms,
                audience: authoritative.audience,
                body,
                attachments: authoritative.attachments,
            },
            (None, Some(deleted_at_ms)) => match (
                authoritative.delete_create_author_seq,
                authoritative.delete_create_event_id,
            ) {
                (Some(create_author_seq), Some(create_event_id)) => SocialEvent::DeleteV2 {
                    post_id,
                    author_seq: authoritative.author_seq,
                    deleted_at_ms,
                    create_author_seq,
                    create_event_id,
                },
                _ => SocialEvent::Delete {
                    post_id,
                    author_seq: authoritative.author_seq,
                    deleted_at_ms,
                },
            },
            _ => {
                return Err(n0_error::anyerr!(
                    "authoritative social event row is inconsistent"
                ))
            }
        };
        let signed = SignedSocialEvent::sign(secret, event)
            .map_err(|error| n0_error::anyerr!("re-sign authoritative social event: {error}"))?;
        if !signed.verify() {
            return Err(n0_error::anyerr!(
                "canonical social event verification failed"
            ));
        }
        Ok(signed)
    }

    /// Return signed author history after a sequence, retaining delete tombstones.
    pub fn list_author_events_after(
        &self,
        author: PublicKey,
        friends: &FriendsStore,
        after_seq: u64,
        limit: usize,
        secret: &iroh::SecretKey,
    ) -> Result<Vec<SignedSocialEvent>> {
        if author != self.local_identity && !is_friend(friends, author) {
            return Ok(Vec::new());
        }
        self.storage
            .list_social_events_after(author.as_bytes(), after_seq, limit)?
            .into_iter()
            .map(|row| {
                let post_id = row
                    .post_id
                    .try_into()
                    .map_err(|_| n0_error::anyerr!("invalid social post id"))?;
                let event = match (row.body, row.deleted_at_ms) {
                    (_, Some(deleted_at_ms)) => {
                        match (row.delete_create_author_seq, row.delete_create_event_id) {
                            (Some(create_author_seq), Some(create_event_id)) => {
                                SocialEvent::DeleteV2 {
                                    post_id,
                                    author_seq: row.author_seq,
                                    deleted_at_ms,
                                    create_author_seq,
                                    create_event_id,
                                }
                            }
                            _ => SocialEvent::Delete {
                                post_id,
                                author_seq: row.author_seq,
                                deleted_at_ms,
                            },
                        }
                    }
                    (Some(body), None) => SocialEvent::Create {
                        post_id,
                        author_seq: row.author_seq,
                        created_at_ms: row.created_at_ms,
                        audience: row.audience,
                        body,
                        attachments: row.attachments,
                    },
                    _ => return Err(n0_error::anyerr!("invalid social event row")),
                };
                SignedSocialEvent::sign(secret, event)
                    .map_err(|e| n0_error::anyerr!("sign social event: {e}"))
            })
            .collect()
    }

    /// Record the transport result. Only `success=true` is a stored ACK.
    pub fn finish_sync_event(&self, id: i64, success: bool, next_attempt_at_ms: u64) -> Result<()> {
        self.storage
            .finish_social_sync_attempt(id, success, next_attempt_at_ms)
    }

    /// Complete a queued event from a protocol acknowledgement keyed by its
    /// peer, author, post id, and author sequence.
    pub fn acknowledge_sync_event(
        &self,
        peer: PublicKey,
        post_id: [u8; 32],
        author_seq: u64,
        acked_at_ms: u64,
    ) -> Result<bool> {
        self.storage.finish_social_sync_by_key(
            peer.as_bytes(),
            self.local_identity.as_bytes(),
            &post_id,
            author_seq,
            acked_at_ms,
        )
    }

    /// Return a keyset page of the local profile timeline.
    pub fn list_author_posts(
        &self,
        author: PublicKey,
        friends: &FriendsStore,
        cursor: Option<SocialFeedCursor>,
        limit: usize,
    ) -> Result<Vec<SocialPostRead>> {
        if author != self.local_identity && !is_friend(friends, author) {
            return Ok(Vec::new());
        }
        self.list_for_authors(&[author], cursor, limit)
    }

    /// Return own posts and posts from accepted, feed-visible friends.
    pub fn list_feed(
        &self,
        friends: &FriendsStore,
        cursor: Option<SocialFeedCursor>,
        limit: usize,
    ) -> Result<Vec<SocialPostRead>> {
        let mut authors = vec![self.local_identity];
        for (friend_id, record) in friends.iter() {
            if record.relationship != FriendRelationship::Friends {
                continue;
            }
            let author = friend_id.parse_public_key()?;
            if self
                .storage
                .social_preference(self.local_identity.as_bytes(), author.as_bytes())?
                == Some(false)
            {
                continue;
            }
            authors.push(author);
        }
        self.list_for_authors(&authors, cursor, limit)
    }

    /// Persist a local feed visibility choice without changing friendship.
    pub fn set_feed_visibility(&self, author: PublicKey, visible: bool) -> Result<()> {
        self.storage.set_social_preference(
            self.local_identity.as_bytes(),
            author.as_bytes(),
            visible,
        )
    }

    /// Build the keyset cursor for the next page from the final row returned
    /// by a feed or author query.  Keeping this helper in the service avoids
    /// UI code reconstructing pagination keys from presentation data.
    pub fn next_cursor(posts: &[SocialPostRead]) -> Option<SocialFeedCursor> {
        posts.last().map(|post| SocialFeedCursor {
            created_at_ms: post.created_at_ms,
            post_id: post.post_id,
            snapshot_max_seq: post.snapshot_max_seq,
        })
    }

    fn list_for_authors(
        &self,
        authors: &[PublicKey],
        cursor: Option<SocialFeedCursor>,
        limit: usize,
    ) -> Result<Vec<SocialPostRead>> {
        let author_bytes = authors
            .iter()
            .map(|author| author.as_bytes().to_vec())
            .collect::<Vec<_>>();
        let snapshot = cursor.as_ref().map(|c| c.snapshot_max_seq);
        let after = cursor.map(|cursor| (cursor.created_at_ms, cursor.post_id.to_vec()));
        let snapshot = match snapshot {
            Some(value) => value,
            None => self.storage.social_projection_max_seq()?,
        };
        self.storage
            .list_social_posts_snapshot(
                &author_bytes,
                after,
                Some(snapshot),
                limit.min(MAX_SOCIAL_PAGE_SIZE),
            )?
            .into_iter()
            .map(read_post)
            .collect()
    }
}

fn is_friend(friends: &FriendsStore, author: PublicKey) -> bool {
    friends
        .get(&FriendId::from_public_key(author))
        .is_some_and(|record| record.relationship == FriendRelationship::Friends)
}

fn read_post(row: SocialPostRow) -> Result<SocialPostRead> {
    Ok(SocialPostRead {
        projection_seq: row.projection_seq,
        snapshot_max_seq: row.snapshot_max_seq,
        post_id: row
            .post_id
            .try_into()
            .map_err(|_| n0_error::anyerr!("stored social post id has invalid length"))?,
        author_id: row
            .author_id
            .try_into()
            .map_err(|_| n0_error::anyerr!("stored social author id has invalid length"))?,
        author_seq: row.author_seq,
        created_at_ms: row.created_at_ms,
        body: row.body,
        audience: row.audience,
        attachments: row.attachments,
    })
}

fn map_remote_event_outcome(
    outcome: crate::storage::VerifiedSocialEventOutcome,
) -> RemoteSocialEventOutcome {
    match outcome {
        crate::storage::VerifiedSocialEventOutcome::Applied => RemoteSocialEventOutcome::Applied,
        crate::storage::VerifiedSocialEventOutcome::Duplicate => {
            RemoteSocialEventOutcome::Duplicate
        }
        crate::storage::VerifiedSocialEventOutcome::RecoveryRequired => {
            RemoteSocialEventOutcome::RecoveryRequired
        }
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::friends::{FriendRecord, FriendRelationship};
    use iroh::SecretKey;

    #[derive(serde::Serialize)]
    enum LegacySocialEvent {
        Create {
            post_id: [u8; 32],
            author_seq: u64,
            created_at_ms: u64,
            body: String,
        },
    }

    #[derive(serde::Serialize)]
    struct LegacySignedSocialEvent {
        version: u16,
        author: iroh::PublicKey,
        event: LegacySocialEvent,
        signature: Vec<u8>,
    }

    fn key(byte: u8) -> SecretKey {
        SecretKey::from_bytes(&[byte; 32])
    }

    fn publishing_service(storage: Storage, secret: &SecretKey) -> SocialService {
        let friends = Arc::new(Mutex::new(FriendsStore::default()));
        SocialService::with_publish_authority(
            storage,
            SocialPublishAuthority::new(secret.clone(), friends),
        )
    }

    #[test]
    fn publish_authority_snapshots_and_rechecks_live_friend_permissions() {
        let local = key(70);
        let peer = key(71);
        let friends = Arc::new(Mutex::new(FriendsStore::default()));
        let authority = SocialPublishAuthority::new(local.clone(), friends.clone());
        assert_eq!(authority.local_identity(), local.public());
        assert!(authority.authorization_snapshot().is_empty());
        assert!(!authority.authorize_send(peer.public()));

        friends.lock().unwrap().upsert(
            FriendId::from_public_key(peer.public()),
            FriendRecord {
                relationship: FriendRelationship::Friends,
                ..Default::default()
            },
        );
        assert_eq!(authority.authorization_snapshot(), vec![peer.public()]);
        assert!(authority.authorize_send(peer.public()));

        friends
            .lock()
            .unwrap()
            .remove(&FriendId::from_public_key(peer.public()));
        assert!(!authority.authorize_send(peer.public()));
    }

    #[test]
    fn duplicate_create_retries_reuse_post_and_dispatch_intent() {
        let storage = Storage::memory().unwrap();
        let local = key(72);
        let service = publishing_service(storage.clone(), &local);

        let first = service
            .create_post("retry-1", "same post", Some(100))
            .unwrap();
        let retry = service
            .create_post("retry-1", "same post", Some(100))
            .unwrap();
        assert_eq!(retry.post_id, first.post_id);
        assert_eq!(retry.author_seq, first.author_seq);
        assert!(!retry.inserted);
        assert_eq!(
            storage
                .list_social_posts(&[local.public().as_bytes().to_vec()], None, 10)
                .unwrap()
                .len(),
            1
        );
        storage
            .with_conn(|conn| {
                for table in ["social_requests", "social_dispatch_intents"] {
                    let count: i64 = conn
                        .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                            row.get(0)
                        })
                        .map_err(|error| anyhow::anyhow!(error))?;
                    assert_eq!(count, 1, "expected exactly one row in {table}");
                }
                Ok(())
            })
            .unwrap();
    }

    #[test]
    fn pending_post_dispatch_intent_survives_reopen_for_dispatcher_recovery() {
        let dir = tempfile::tempdir().unwrap();
        let local = key(73);
        let post_id;
        {
            let storage = Storage::open(dir.path()).unwrap();
            let service = publishing_service(storage, &local);
            post_id = service
                .create_post("restart-1", "recover me", Some(101))
                .unwrap()
                .post_id;
        }

        let service = SocialService::new(Storage::open(dir.path()).unwrap(), local.public());
        let pending = service.due_dispatch_intents(10).unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].post_id, post_id);
        let decoded: SocialEvent = postcard::from_bytes(&pending[0].event).unwrap();
        assert!(matches!(decoded, SocialEvent::Create { .. }));
    }

    #[test]
    fn quota_rejections_happen_before_local_or_remote_persistence() {
        let storage = Storage::memory().unwrap();
        let local = key(61);
        let friend = key(62);
        let service = SocialService::new(storage.clone(), local.public());
        let oversized = "x".repeat(crate::social_types::MAX_SOCIAL_POST_BYTES + 1);
        assert!(service
            .create_post("too-large", &oversized, Some(1))
            .is_err());
        assert!(storage
            .list_social_posts(&[local.public().as_bytes().to_vec()], None, 10)
            .unwrap()
            .is_empty());

        let mut friends = FriendsStore::default();
        friends.upsert(
            FriendId::from_public_key(friend.public()),
            FriendRecord {
                relationship: FriendRelationship::Friends,
                ..Default::default()
            },
        );
        let signed = SignedSocialEvent::sign(
            &friend,
            SocialEvent::Create {
                post_id: [63; 32],
                author_seq: 1,
                created_at_ms: 1,
                audience: crate::social_types::Audience::Friends,
                body: oversized,
                attachments: Vec::new(),
            },
        )
        .unwrap();
        assert!(service.apply_remote_event(&friends, &signed).is_err());
        assert!(storage
            .list_social_posts(&[friend.public().as_bytes().to_vec()], None, 10)
            .unwrap()
            .is_empty());
        assert_eq!(
            storage
                .social_sync_cursor(
                    local.public().as_bytes(),
                    friend.public().as_bytes(),
                    friend.public().as_bytes()
                )
                .unwrap(),
            0
        );
    }

    #[test]
    fn feed_contains_only_self_and_accepted_visible_friends() {
        let storage = Storage::memory().unwrap();
        let local = key(1);
        let friend = key(2);
        let stranger = key(3);
        let service = publishing_service(storage, &local);
        service.create_post("local", "local", Some(1)).unwrap();
        let friend_service = publishing_service(service.storage.clone(), &friend);
        friend_service
            .create_post("friend", "friend", Some(2))
            .unwrap();
        let stranger_service = publishing_service(service.storage.clone(), &stranger);
        stranger_service
            .create_post("stranger", "stranger", Some(3))
            .unwrap();

        let mut friends = FriendsStore::default();
        friends.upsert(
            FriendId::from_public_key(friend.public()),
            FriendRecord {
                relationship: FriendRelationship::Friends,
                ..Default::default()
            },
        );
        friends.upsert(
            FriendId::from_public_key(stranger.public()),
            FriendRecord {
                relationship: FriendRelationship::NotFriend,
                ..Default::default()
            },
        );
        let feed = service.list_feed(&friends, None, 20).unwrap();
        assert_eq!(feed.len(), 2);
        assert!(feed
            .iter()
            .all(|post| post.author_id != *stranger.public().as_bytes()));
    }

    #[test]
    fn social_service_draft_survives_restart_and_keeps_stable_ids_and_staging_ref() {
        let dir = tempfile::tempdir().unwrap();
        let secret = key(60);
        let draft = crate::storage::SocialDraftRow {
            draft_id: "compose-1".into(),
            request_id: "publish-request-1".into(),
            body: "unfinished post".into(),
            audience: crate::social_types::Audience::Friends,
            attachments: Vec::new(),
            media_staging_ref: Some("social-staging/compose-1/image".into()),
            created_at_ms: 1,
            updated_at_ms: 2,
        };
        {
            let service = SocialService::new(Storage::open(dir.path()).unwrap(), secret.public());
            service.save_draft(&draft).unwrap();
            assert_eq!(service.get_draft("compose-1").unwrap(), Some(draft.clone()));
        }
        let service = SocialService::new(Storage::open(dir.path()).unwrap(), secret.public());
        assert_eq!(service.get_draft("compose-1").unwrap(), Some(draft));
        assert!(service.delete_draft("compose-1").unwrap());
        assert_eq!(service.get_draft("compose-1").unwrap(), None);
    }

    #[test]
    fn deletion_is_terminal_and_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let local = key(4);
        let service = publishing_service(Storage::open(dir.path()).unwrap(), &local);
        let first = service.create_post("same", "hello", Some(10)).unwrap();
        let create_proof = service.get_create_proof(first.post_id).unwrap();
        let create_proof_bytes = crate::social_protocol::encode(&create_proof).unwrap();
        assert!(service
            .delete_post("delete", first.post_id, Some(12))
            .unwrap());
        assert_eq!(
            crate::social_protocol::encode(&service.get_create_proof(first.post_id).unwrap())
                .unwrap(),
            create_proof_bytes,
            "deleting a post must retain its original Create proof"
        );
        assert!(!service
            .delete_post("delete", first.post_id, Some(13))
            .unwrap());
        let intents = service.due_dispatch_intents(10).unwrap();
        assert_eq!(intents.len(), 1, "stale Create intent must be superseded");
        let deleted: SocialEvent = postcard::from_bytes(&intents[0].event).unwrap();
        assert!(matches!(
            deleted,
            SocialEvent::DeleteV2 {
                create_author_seq: 1,
                create_event_id,
                ..
            } if create_event_id == first.event_id
        ));
        let reopened = publishing_service(Storage::open(dir.path()).unwrap(), &local);
        assert!(reopened
            .list_author_posts(local.public(), &FriendsStore::default(), None, 10)
            .unwrap()
            .is_empty());
        let history = reopened
            .list_author_events_after(local.public(), &FriendsStore::default(), 1, 10, &local)
            .unwrap();
        assert!(
            matches!(history.first().map(|event| &event.event), Some(SocialEvent::DeleteV2 { create_author_seq: 1, create_event_id, .. }) if *create_event_id == first.event_id)
        );
    }

    #[test]
    fn only_the_local_author_can_delete_a_post() {
        let storage = Storage::memory().unwrap();
        let author = key(41);
        let stranger = key(42);
        let owner_service = publishing_service(storage.clone(), &author);
        let stranger_service = publishing_service(storage, &stranger);
        let post = owner_service
            .create_post("owned", "private", Some(1))
            .unwrap();
        assert!(stranger_service
            .delete_post("forged-delete", post.post_id, Some(2))
            .is_err());
        assert_eq!(
            owner_service
                .list_author_posts(author.public(), &FriendsStore::default(), None, 10)
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn deleting_post_releases_only_its_shared_attachment_reference() {
        let storage = Storage::memory().unwrap();
        let local = key(43);
        let service = publishing_service(storage.clone(), &local);
        let bytes = b"shared-image";
        let hash = *blake3::hash(bytes).as_bytes();
        storage
            .put_file_object(
                &hex::encode(hash),
                bytes.len() as u64,
                "image/png",
                "shared.png",
                bytes,
            )
            .unwrap();
        let attachment = crate::social_types::AttachmentManifest {
            content_hash: hash,
            size_bytes: bytes.len() as u64,
            file_name: "shared.png".into(),
            media_type: "image/png".into(),
        };
        let deleted = service
            .create_post_with_metadata(
                "with-attachment-a",
                "first post",
                crate::social_types::Audience::Friends,
                std::slice::from_ref(&attachment),
                Some(1),
            )
            .unwrap();
        let retained = service
            .create_post_with_metadata(
                "with-attachment-b",
                "second post",
                crate::social_types::Audience::Friends,
                &[attachment],
                Some(2),
            )
            .unwrap();
        assert!(service
            .delete_post("delete-a", deleted.post_id, Some(3))
            .unwrap());
        let (owners, owner) = storage
            .with_conn(|conn| {
                let owners: i64 = conn
                    .query_row(
                        "SELECT COUNT(*) FROM social_post_attachments WHERE content_hash=?1",
                        rusqlite::params![hex::encode(hash)],
                        |row| row.get(0),
                    )
                    .map_err(anyhow::Error::from)?;
                let owner: Vec<u8> = conn
                    .query_row(
                        "SELECT post_id FROM social_post_attachments WHERE content_hash=?1",
                        rusqlite::params![hex::encode(hash)],
                        |row| row.get(0),
                    )
                    .map_err(anyhow::Error::from)?;
                Ok((owners, owner))
            })
            .unwrap();
        assert_eq!(owners, 1);
        assert_eq!(owner, retained.post_id);
        assert!(storage.file_object_exists(&hex::encode(hash)).unwrap());
    }

    #[test]
    fn concurrent_creates_allocate_unique_sequences_and_requests_are_idempotent() {
        let storage = Storage::memory().unwrap();
        let local = key(15);
        let service = publishing_service(storage, &local);
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(3));
        let mut workers = Vec::new();
        for request in ["concurrent-a", "concurrent-b"] {
            let service = service.clone();
            let barrier = barrier.clone();
            workers.push(std::thread::spawn(move || {
                barrier.wait();
                service.create_post(request, request, Some(100)).unwrap()
            }));
        }
        barrier.wait();
        let mut results = workers
            .into_iter()
            .map(|worker| worker.join().unwrap())
            .collect::<Vec<_>>();
        results.sort_by_key(|result| result.author_seq);
        assert_eq!(
            results.iter().map(|r| r.author_seq).collect::<Vec<_>>(),
            [1, 2]
        );

        let first = service
            .create_post("replay", "same command", Some(101))
            .unwrap();
        let replay = service
            .create_post("replay", "same command", Some(101))
            .unwrap();
        assert_eq!(first.post_id, replay.post_id);
        assert_eq!(first.author_seq, replay.author_seq);
        assert!(!replay.inserted);
        assert!(service
            .create_post("replay", "different command", Some(101))
            .is_err());
    }

    #[test]
    fn signed_remote_events_require_friend_and_are_idempotent() {
        let storage = Storage::memory().unwrap();
        let local = key(8);
        let friend = key(9);
        let service = SocialService::new(storage, local.public());
        let mut friends = FriendsStore::default();
        friends.upsert(
            FriendId::from_public_key(friend.public()),
            FriendRecord {
                relationship: FriendRelationship::Friends,
                ..Default::default()
            },
        );
        let event = SignedSocialEvent::sign(
            &friend,
            SocialEvent::Create {
                post_id: [4; 32],
                author_seq: 1,
                created_at_ms: 20,
                body: "from friend".into(),
                audience: crate::social_types::Audience::Friends,
                attachments: vec![crate::social_types::AttachmentManifest {
                    content_hash: [7; 32],
                    size_bytes: 900,
                    file_name: "friend.png".into(),
                    media_type: "image/png".into(),
                }],
            },
        )
        .unwrap();
        assert_eq!(
            service.apply_remote_event(&friends, &event).unwrap(),
            RemoteSocialEventOutcome::Applied
        );
        assert_eq!(
            service.apply_remote_event(&friends, &event).unwrap(),
            RemoteSocialEventOutcome::Duplicate
        );
        let feed = service.list_feed(&friends, None, 10).unwrap();
        assert_eq!(
            feed[0].attachments[0].file_name, "friend.png",
            "remote manifests persist through the production storage path"
        );
        assert_eq!(
            feed.iter()
                .map(|post| post.body.as_str())
                .collect::<Vec<_>>(),
            vec!["from friend"]
        );

        let stranger = key(10);
        let denied = SignedSocialEvent::sign(
            &stranger,
            SocialEvent::Create {
                post_id: [5; 32],
                author_seq: 1,
                created_at_ms: 21,
                body: "not allowed".into(),
                audience: crate::social_types::Audience::Friends,
                attachments: Vec::new(),
            },
        )
        .unwrap();
        assert_eq!(
            service.apply_remote_event(&friends, &denied).unwrap(),
            RemoteSocialEventOutcome::Unauthorized
        );
    }

    #[test]
    fn remote_delete_before_create_remains_terminal_on_create_replay() {
        let storage = Storage::memory().unwrap();
        let local = key(31);
        let author = key(32);
        let service = SocialService::new(storage, local.public());
        let mut friends = FriendsStore::default();
        friends.upsert(
            FriendId::from_public_key(author.public()),
            FriendRecord {
                relationship: FriendRelationship::Friends,
                ..Default::default()
            },
        );
        let deleted = SignedSocialEvent::sign(
            &author,
            SocialEvent::Delete {
                post_id: [33; 32],
                author_seq: 2,
                deleted_at_ms: 30,
            },
        )
        .unwrap();
        assert_eq!(
            service.apply_remote_event(&friends, &deleted).unwrap(),
            RemoteSocialEventOutcome::Applied
        );
        let create = SignedSocialEvent::sign(
            &author,
            SocialEvent::Create {
                post_id: [33; 32],
                author_seq: 1,
                created_at_ms: 20,
                audience: crate::social_types::Audience::Friends,
                body: "replayed".into(),
                attachments: Vec::new(),
            },
        )
        .unwrap();
        assert_eq!(
            service.apply_remote_event(&friends, &create).unwrap(),
            RemoteSocialEventOutcome::Applied
        );
        assert_eq!(
            service.apply_remote_event(&friends, &create).unwrap(),
            RemoteSocialEventOutcome::Duplicate
        );
        assert!(service.list_feed(&friends, None, 10).unwrap().is_empty());
    }

    #[test]
    fn conflicting_valid_events_quarantine_sequence_without_arrival_order_winner() {
        fn run(first_body: &str, second_body: &str) -> Vec<SocialPostRead> {
            let storage = Storage::memory().unwrap();
            let local = key(34);
            let author = key(35);
            let service = SocialService::new(storage, local.public());
            let mut friends = FriendsStore::default();
            friends.upsert(
                FriendId::from_public_key(author.public()),
                FriendRecord {
                    relationship: FriendRelationship::Friends,
                    ..Default::default()
                },
            );
            for (index, body) in [first_body, second_body].into_iter().enumerate() {
                let event = SignedSocialEvent::sign(
                    &author,
                    SocialEvent::Create {
                        post_id: [36; 32],
                        author_seq: 1,
                        created_at_ms: 10,
                        audience: crate::social_types::Audience::Friends,
                        body: body.into(),
                        attachments: Vec::new(),
                    },
                )
                .unwrap();
                let outcome = service.apply_remote_event(&friends, &event).unwrap();
                assert_eq!(
                    outcome,
                    if index == 0 {
                        RemoteSocialEventOutcome::Applied
                    } else {
                        RemoteSocialEventOutcome::RecoveryRequired
                    }
                );
            }
            service.list_feed(&friends, None, 10).unwrap()
        }
        assert!(run("first", "second").is_empty());
        assert!(run("second", "first").is_empty());
    }

    #[test]
    fn signed_body_is_preserved_separately_from_display_projection() {
        let storage = Storage::memory().unwrap();
        let local = key(37);
        let author = key(38);
        let service = SocialService::new(storage, local.public());
        let mut friends = FriendsStore::default();
        friends.upsert(
            FriendId::from_public_key(author.public()),
            FriendRecord {
                relationship: FriendRelationship::Friends,
                ..Default::default()
            },
        );
        let original = "  hello\u{0007}  ".to_owned();
        let signed = SignedSocialEvent::sign(
            &author,
            SocialEvent::Create {
                post_id: [39; 32],
                author_seq: 1,
                created_at_ms: 1,
                audience: crate::social_types::Audience::Friends,
                body: original.clone(),
                attachments: Vec::new(),
            },
        )
        .unwrap();
        let envelope = crate::social_protocol::encode(&signed).unwrap();
        assert_eq!(
            service.apply_remote_event(&friends, &signed).unwrap(),
            RemoteSocialEventOutcome::Applied
        );
        assert_eq!(crate::social_protocol::encode(&signed).unwrap(), envelope);
        let replayed = service
            .list_author_events_after(author.public(), &friends, 0, 10, &author)
            .unwrap();
        assert_eq!(replayed, vec![signed]);
        assert_eq!(
            replayed[0].event,
            match &replayed[0].event {
                SocialEvent::Create { .. } => SocialEvent::Create {
                    post_id: [39; 32],
                    author_seq: 1,
                    created_at_ms: 1,
                    audience: crate::social_types::Audience::Friends,
                    body: original,
                    attachments: Vec::new(),
                },
                _ => unreachable!(),
            }
        );
        let projection = service.list_feed(&friends, None, 1).unwrap();
        assert_eq!(projection[0].body, "  hello\u{0007}  ");
    }

    #[test]
    fn outbox_reconstruction_cross_checks_authoritative_row_and_resigns() {
        let storage = Storage::memory().unwrap();
        let local = key(21);
        let friend = key(22);
        let service = publishing_service(storage, &local);
        let mut friends = FriendsStore::default();
        friends.upsert(
            FriendId::from_public_key(friend.public()),
            FriendRecord {
                relationship: FriendRelationship::Friends,
                ..Default::default()
            },
        );
        let attachment = crate::social_types::AttachmentManifest {
            content_hash: [3; 32],
            size_bytes: 4096,
            file_name: "proof.png".into(),
            media_type: "image/png".into(),
        };
        let post = service
            .create_post_with_metadata(
                "outbox",
                "authoritative",
                crate::social_types::Audience::Friends,
                std::slice::from_ref(&attachment),
                Some(123),
            )
            .unwrap();
        let queued = SignedSocialEvent::sign(
            &local,
            SocialEvent::Create {
                post_id: post.post_id,
                author_seq: post.author_seq,
                created_at_ms: 123,
                body: "authoritative".into(),
                audience: crate::social_types::Audience::Friends,
                attachments: vec![attachment],
            },
        )
        .unwrap();
        service
            .queue_event_for_friend(&friends, friend.public(), &queued, 1)
            .unwrap();
        let row = service.due_sync_events(1, 1).unwrap().remove(0);
        let legacy = LegacySignedSocialEvent {
            version: 1,
            author: local.public(),
            event: LegacySocialEvent::Create {
                post_id: post.post_id,
                author_seq: post.author_seq,
                created_at_ms: 123,
                body: "old-wire-body".into(),
            },
            signature: vec![0; 64],
        };
        let old_wire_bytes = postcard::to_stdvec(&legacy).unwrap();
        let old_wire_row = crate::storage::SocialSyncOutboxRow {
            event: old_wire_bytes,
            ..row
        };
        let rebuilt = service
            .reconstruct_sync_event(&old_wire_row, &local)
            .unwrap();
        assert!(rebuilt.verify());
        assert_eq!(rebuilt.event, queued.event);
        if let SocialEvent::Create { attachments, .. } = rebuilt.event {
            assert_eq!(attachments[0].file_name, "proof.png");
        } else {
            panic!("expected reconstructed create event");
        }
    }

    #[test]
    fn social_outbox_is_durable_until_acknowledged() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage::open(dir.path()).unwrap();
        let local = key(11);
        let friend = key(12);
        let service = SocialService::new(storage.clone(), local.public());
        let mut friends = FriendsStore::default();
        friends.upsert(
            FriendId::from_public_key(friend.public()),
            FriendRecord {
                relationship: FriendRelationship::Friends,
                ..Default::default()
            },
        );
        let event = SignedSocialEvent::sign(
            &local,
            SocialEvent::Create {
                post_id: [6; 32],
                author_seq: 1,
                created_at_ms: 30,
                body: "queued".into(),
                audience: crate::social_types::Audience::Friends,
                attachments: Vec::new(),
            },
        )
        .unwrap();
        assert!(service
            .queue_event_for_friend(&friends, friend.public(), &event, 10)
            .unwrap());
        assert!(service
            .queue_event_for_friend(&friends, friend.public(), &event, 10)
            .unwrap());
        let rows = service.due_sync_events(10, 10).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].attempts, 0);
        service.finish_sync_event(rows[0].id, false, 20).unwrap();
        assert!(service.due_sync_events(10, 10).unwrap().is_empty());
        let retry = service.due_sync_events(20, 10).unwrap();
        assert_eq!(retry[0].attempts, 1);
        assert!(!service
            .acknowledge_sync_event(friend.public(), [7; 32], 1, 30)
            .unwrap());
        assert!(service
            .acknowledge_sync_event(friend.public(), [6; 32], 1, 30)
            .unwrap());
        drop(service);
        drop(storage);

        let reopened = Storage::open(dir.path()).unwrap();
        let service = SocialService::new(reopened, local.public());
        assert!(!service
            .acknowledge_sync_event(friend.public(), [6; 32], 1, 31)
            .unwrap());
        assert!(service.due_sync_events(30, 10).unwrap().is_empty());
    }

    #[test]
    fn feed_cursor_pages_without_duplicates_and_mute_is_feed_local() {
        let storage = Storage::memory().unwrap();
        let local = key(13);
        let friend = key(14);
        let service = publishing_service(storage.clone(), &local);
        let friend_service = publishing_service(storage, &friend);
        let mut friends = FriendsStore::default();
        friends.upsert(
            FriendId::from_public_key(friend.public()),
            FriendRecord {
                relationship: FriendRelationship::Friends,
                ..Default::default()
            },
        );

        service
            .create_post("local-1", "local one", Some(30))
            .unwrap();
        service
            .create_post("local-2", "local two", Some(20))
            .unwrap();
        friend_service
            .create_post("friend-1", "friend one", Some(10))
            .unwrap();

        let first = service.list_feed(&friends, None, 2).unwrap();
        assert_eq!(first.len(), 2);
        let cursor = SocialService::next_cursor(&first).expect("non-empty page has cursor");
        // A later arrival with an older signed timestamp must not leak into
        // the already-started snapshot, even though it sorts below the cursor.
        service
            .create_post("arrived-during-page", "late arrival", Some(5))
            .unwrap();
        let second = service.list_feed(&friends, Some(cursor), 2).unwrap();
        assert_eq!(second.len(), 1);
        assert_eq!(second[0].body, "friend one");
        assert!(first
            .iter()
            .all(|post| { second.iter().all(|next| next.post_id != post.post_id) }));

        service.set_feed_visibility(friend.public(), false).unwrap();
        let muted = service.list_feed(&friends, None, 10).unwrap();
        assert_eq!(muted.len(), 3);
        assert!(muted
            .iter()
            .all(|post| post.author_id == *local.public().as_bytes()));

        // Muting controls only the home feed; direct authorised profile reads
        // remain available to the friend relationship.
        let profile = service
            .list_author_posts(friend.public(), &friends, None, 10)
            .unwrap();
        assert_eq!(profile.len(), 1);
        assert_eq!(profile[0].body, "friend one");
    }

    #[test]
    fn remote_receipt_path_commits_projection_and_cursor_together() {
        let storage = Storage::memory().unwrap();
        let local = key(40);
        let author = key(41);
        let event = SignedSocialEvent::sign(
            &author,
            SocialEvent::Create {
                post_id: [42; 32],
                author_seq: 1,
                created_at_ms: 7,
                body: "atomic".into(),
                audience: crate::social_types::Audience::Friends,
                attachments: Vec::new(),
            },
        )
        .unwrap();
        let model = crate::social_protocol::model_event(author.public(), &event.event).unwrap();
        let event_id = match model {
            crate::social_types::SocialEventModel::Create { event_id, .. }
            | crate::social_types::SocialEventModel::Delete { event_id, .. }
            | crate::social_types::SocialEventModel::DeleteV2 { event_id, .. } => event_id.0,
        };
        let signed_bytes = crate::social_protocol::encode(&event).unwrap();

        for fault in [
            crate::storage::SocialWriteFault::BeforeCursor,
            crate::storage::SocialWriteFault::BeforeCommit,
        ] {
            let isolated = Storage::memory().unwrap();
            assert!(isolated
                .apply_remote_social_event_with_cursor(
                    local.public().as_bytes(),
                    author.public().as_bytes(),
                    author.public().as_bytes(),
                    &[42; 32],
                    1,
                    7,
                    Some("atomic"),
                    crate::social_types::Audience::Friends,
                    &[],
                    None,
                    &event_id,
                    &signed_bytes,
                    9,
                    Some(fault),
                )
                .is_err());
            assert_eq!(
                isolated
                    .social_sync_cursor(
                        local.public().as_bytes(),
                        author.public().as_bytes(),
                        author.public().as_bytes()
                    )
                    .unwrap(),
                0
            );
            assert!(isolated
                .list_social_posts(&[author.public().as_bytes().to_vec()], None, 10)
                .unwrap()
                .is_empty());
            isolated
                .with_conn(|conn| {
                    let event_count: i64 = conn
                        .query_row("SELECT COUNT(*) FROM social_event_log", [], |row| {
                            row.get(0)
                        })
                        .map_err(|error| anyhow::anyhow!(error))?;
                    assert_eq!(event_count, 0, "event ledger must roll back");
                    Ok(())
                })
                .unwrap();
        }

        let service = SocialService::new(storage, local.public());
        let mut friends = FriendsStore::default();
        friends.upsert(
            FriendId::from_public_key(author.public()),
            FriendRecord {
                relationship: FriendRelationship::Friends,
                ..Default::default()
            },
        );
        assert_eq!(
            service.apply_remote_event(&friends, &event).unwrap(),
            RemoteSocialEventOutcome::Applied
        );
        assert_eq!(
            service
                .storage
                .social_sync_cursor(
                    local.public().as_bytes(),
                    author.public().as_bytes(),
                    author.public().as_bytes()
                )
                .unwrap(),
            1
        );
        assert_eq!(
            service.apply_remote_event(&friends, &event).unwrap(),
            RemoteSocialEventOutcome::Duplicate,
            "retry after durable commit must deduplicate"
        );
        service
            .storage
            .with_conn(|conn| {
                let (stored_author, stored_bytes): (Vec<u8>, Vec<u8>) = conn
                    .query_row(
                        "SELECT author_id, signed_bytes FROM social_event_log WHERE author_seq=1",
                        [],
                        |row| Ok((row.get(0)?, row.get(1)?)),
                    )
                    .map_err(|error| anyhow::anyhow!(error))?;
                assert_eq!(stored_author, author.public().as_bytes());
                assert_eq!(stored_bytes, signed_bytes);
                Ok(())
            })
            .unwrap();
    }
}
