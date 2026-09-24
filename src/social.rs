//! Local profile timeline and friends-only home feed operations.
//!
//! This service is deliberately transport-agnostic. It reads and writes the
//! shared SQLite database and applies the explicit friends roster at read time;
//! network adapters can reuse the same projection without creating a second
//! identity, cache, or retry worker.

use std::time::{SystemTime, UNIX_EPOCH};

use iroh::PublicKey;
use n0_error::{Result, StdResultExt};

use crate::{
    friends::{FriendId, FriendRelationship, FriendsStore},
    social_protocol::{SignedSocialEvent, SocialEvent},
    storage::{SocialPostRow, Storage},
};

/// Maximum text size for a first-release social post.
pub const MAX_SOCIAL_POST_BYTES: usize = 10_000;
/// Maximum number of posts returned by one page.
pub const MAX_SOCIAL_PAGE_SIZE: usize = 100;

/// A stable keyset cursor for chronological feed pagination.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SocialFeedCursor {
    /// Signed creation timestamp of the last returned post.
    pub created_at_ms: u64,
    /// Post id of the last returned post, used as a tie-breaker.
    pub post_id: [u8; 32],
}

/// Safe post data exposed to profile and home screens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SocialPostRead {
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
}

/// Result of creating a post.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreatedSocialPost {
    /// Stable post identifier.
    pub post_id: [u8; 32],
    /// Author sequence allocated for this post.
    pub author_seq: u64,
    /// Whether this call inserted a new row rather than replaying a request.
    pub inserted: bool,
}

/// Application service for local social timelines and the home newsfeed.
#[derive(Debug, Clone)]
pub struct SocialService {
    storage: Storage,
    local_identity: PublicKey,
}

impl SocialService {
    /// Create a service over the existing Boru storage and identity.
    pub fn new(storage: Storage, local_identity: PublicKey) -> Self {
        Self {
            storage,
            local_identity,
        }
    }

    /// Persist a local post idempotently under a durable request id.
    pub fn create_post(
        &self,
        request_id: &str,
        body: &str,
        created_at_ms: Option<u64>,
    ) -> Result<CreatedSocialPost> {
        let body = body.trim();
        if body.is_empty() {
            return Err(n0_error::anyerr!("social post must not be empty"));
        }
        if body.len() > MAX_SOCIAL_POST_BYTES {
            return Err(n0_error::anyerr!("social post exceeds the size limit"));
        }
        if request_id.trim().is_empty() {
            return Err(n0_error::anyerr!("social request id must not be empty"));
        }
        let created_at_ms = created_at_ms.unwrap_or_else(now_ms);
        let mut post_id = [0u8; 32];
        getrandom::fill(&mut post_id).std_context("generate social post id")?;
        let mut request_bytes = Vec::with_capacity(body.len() + 9);
        request_bytes.extend_from_slice(body.as_bytes());
        request_bytes.extend_from_slice(&created_at_ms.to_be_bytes());
        let request_hash = *blake3::hash(&request_bytes).as_bytes();
        let row = self.storage.create_social_post(
            self.local_identity.as_bytes(),
            request_id,
            &request_hash,
            &post_id,
            body,
            created_at_ms,
        )?;
        let post_id: [u8; 32] = row
            .post_id
            .try_into()
            .map_err(|_| n0_error::anyerr!("stored social post id has invalid length"))?;
        Ok(CreatedSocialPost {
            post_id,
            author_seq: row.author_seq,
            inserted: row.inserted,
        })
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
        self.storage.delete_social_post(
            self.local_identity.as_bytes(),
            request_id,
            &request_hash,
            &post_id,
            deleted_at_ms.unwrap_or_else(now_ms),
        )
    }

    /// Apply a signed event only when its author is an accepted friend.
    /// Signature verification happens before touching SQLite, and duplicate or
    /// stale events are harmless no-ops for reconnect/history replay.
    pub fn apply_remote_event(
        &self,
        friends: &FriendsStore,
        signed: &SignedSocialEvent,
    ) -> Result<bool> {
        if !signed.verify()
            || signed.author == self.local_identity
            || !is_friend(friends, signed.author)
        {
            return Ok(false);
        }
        let author_id = *signed.author.as_bytes();
        match &signed.event {
            SocialEvent::Create {
                post_id,
                author_seq,
                created_at_ms,
                body,
            } => self.storage.apply_remote_social_event(
                &author_id,
                post_id,
                *author_seq,
                *created_at_ms,
                Some(body),
                None,
            ),
            SocialEvent::Delete {
                post_id,
                author_seq,
                deleted_at_ms,
            } => self.storage.apply_remote_social_event(
                &author_id,
                post_id,
                *author_seq,
                0,
                None,
                Some(*deleted_at_ms),
            ),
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
                    (_, Some(deleted_at_ms)) => SocialEvent::Delete {
                        post_id,
                        author_seq: row.author_seq,
                        deleted_at_ms,
                    },
                    (Some(body), None) => SocialEvent::Create {
                        post_id,
                        author_seq: row.author_seq,
                        created_at_ms: row.created_at_ms,
                        body,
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
        let after = cursor.map(|cursor| (cursor.created_at_ms, cursor.post_id.to_vec()));
        self.storage
            .list_social_posts(&author_bytes, after, limit.min(MAX_SOCIAL_PAGE_SIZE))?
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
    })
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

    fn key(byte: u8) -> SecretKey {
        SecretKey::from_bytes(&[byte; 32])
    }

    #[test]
    fn feed_contains_only_self_and_accepted_visible_friends() {
        let storage = Storage::memory().unwrap();
        let local = key(1);
        let friend = key(2);
        let stranger = key(3);
        let service = SocialService::new(storage, local.public());
        service.create_post("local", "local", Some(1)).unwrap();
        let friend_service = SocialService::new(service.storage.clone(), friend.public());
        friend_service
            .create_post("friend", "friend", Some(2))
            .unwrap();
        let stranger_service = SocialService::new(service.storage.clone(), stranger.public());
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
    fn deletion_is_terminal_and_idempotent() {
        let storage = Storage::memory().unwrap();
        let local = key(4);
        let service = SocialService::new(storage, local.public());
        let first = service.create_post("same", "hello", Some(10)).unwrap();
        assert!(service
            .delete_post("delete", first.post_id, Some(12))
            .unwrap());
        assert!(!service
            .delete_post("delete", first.post_id, Some(13))
            .unwrap());
        assert!(service
            .list_author_posts(local.public(), &FriendsStore::default(), None, 10)
            .unwrap()
            .is_empty());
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
            },
        )
        .unwrap();
        assert!(service.apply_remote_event(&friends, &event).unwrap());
        assert!(!service.apply_remote_event(&friends, &event).unwrap());
        assert_eq!(
            service
                .list_feed(&friends, None, 10)
                .unwrap()
                .iter()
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
            },
        )
        .unwrap();
        assert!(!service.apply_remote_event(&friends, &denied).unwrap());
    }

    #[test]
    fn social_outbox_is_durable_until_acknowledged() {
        let storage = Storage::memory().unwrap();
        let local = key(11);
        let friend = key(12);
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
            &local,
            SocialEvent::Create {
                post_id: [6; 32],
                author_seq: 1,
                created_at_ms: 30,
                body: "queued".into(),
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
        service.finish_sync_event(retry[0].id, true, 30).unwrap();
        assert!(service.due_sync_events(30, 10).unwrap().is_empty());
    }
}
