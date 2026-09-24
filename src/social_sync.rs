//! Friends-only QUIC transport for the social protocol.
//!
//! This is intentionally a small request/response protocol. The existing
//! identity, SQLite store, and friends roster remain authoritative; this
//! module only authenticates the peer, bounds the exchange, and commits remote
//! events through [`SocialService`] before acknowledging them.

use std::time::Duration;

use iroh::{
    endpoint::Connection,
    protocol::{AcceptError, ProtocolHandler},
    Endpoint, EndpointAddr, PublicKey, SecretKey,
};
use n0_error::{bail_any, Result};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::{
    friends::{FriendRelationship, FriendsStore},
    social::SocialService,
    social_protocol::{
        decode, encode, validate_response, SignedSocialEvent, SocialEvent, SocialRequest,
        SocialResponse, MAX_SOCIAL_FRAME_BYTES, MAX_SOCIAL_RECORDS, SOCIAL_PROTOCOL_VERSION,
    },
    storage::Storage,
};

const EXCHANGE_TIMEOUT: Duration = Duration::from_secs(15);

/// Protocol handler for authenticated friends-only social sync.
#[derive(Clone)]
pub struct SocialSyncProtocol {
    service: SocialService,
    friends: FriendsStore,
    secret: SecretKey,
}

impl SocialSyncProtocol {
    /// Construct a handler over the existing Boru identity and database.
    pub fn new(storage: Storage, secret: SecretKey, friends: FriendsStore) -> Self {
        let service = SocialService::new(storage, secret.public());
        Self {
            service,
            friends,
            secret,
        }
    }
}

impl std::fmt::Debug for SocialSyncProtocol {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SocialSyncProtocol")
            .field("local", &self.secret.public())
            .finish()
    }
}

impl ProtocolHandler for SocialSyncProtocol {
    async fn accept(&self, connection: Connection) -> Result<(), AcceptError> {
        let handler = self.clone();
        tokio::spawn(async move {
            if let Err(error) = tokio::time::timeout(EXCHANGE_TIMEOUT, handler.exchange(connection))
                .await
                .map_err(|_| n0_error::anyerr!("social exchange timed out"))?
            {
                tracing::debug!("social exchange rejected: {error:#}");
            }
            Ok::<(), anyhow::Error>(())
        });
        Ok(())
    }
}

impl SocialSyncProtocol {
    async fn exchange(&self, connection: Connection) -> Result<()> {
        let remote = connection.remote_id();
        if !is_friend(&self.friends, remote) {
            bail_any!("social peer is not an accepted friend");
        }
        let (mut send, mut recv) = connection
            .accept_bi()
            .await
            .map_err(|e| n0_error::anyerr!("social accept stream: {e}"))?;
        let size =
            recv.read_u32_le()
                .await
                .map_err(|e| n0_error::anyerr!("social request length: {e}"))? as usize;
        if size > MAX_SOCIAL_FRAME_BYTES {
            bail_any!("social request too large");
        }
        let mut bytes = vec![0; size];
        recv.read_exact(&mut bytes)
            .await
            .map_err(|e| n0_error::anyerr!("social request body: {e}"))?;
        let request: SocialRequest = decode(&bytes).map_err(|e| n0_error::anyerr!(e))?;
        let response = self.handle(remote, request)?;
        validate_response(&response).map_err(|e| n0_error::anyerr!(e))?;
        let encoded = encode(&response).map_err(|e| n0_error::anyerr!(e))?;
        send.write_u32_le(encoded.len() as u32)
            .await
            .map_err(|e| n0_error::anyerr!("social response length: {e}"))?;
        send.write_all(&encoded)
            .await
            .map_err(|e| n0_error::anyerr!("social response body: {e}"))?;
        send.finish()
            .map_err(|e| n0_error::anyerr!("social response finish: {e}"))?;
        Ok(())
    }

    fn handle(&self, remote: PublicKey, request: SocialRequest) -> Result<SocialResponse> {
        match request {
            SocialRequest::Capability { version } => Ok(if version == SOCIAL_PROTOCOL_VERSION {
                SocialResponse::Capability { version }
            } else {
                SocialResponse::UnsupportedVersion
            }),
            SocialRequest::Publish { event } => {
                if event.author != remote || !is_friend(&self.friends, remote) || !event.verify() {
                    return Ok(SocialResponse::Denied);
                }
                let (post_id, author_seq) = event_key(&event);
                // A false result is an idempotent duplicate, not a delivery
                // failure: peer authorization and signature checks already
                // passed, so it is safe to acknowledge the durable state.
                self.service.apply_remote_event(&self.friends, &event)?;
                if event.author == remote {
                    Ok(SocialResponse::StoredAck {
                        author: event.author,
                        post_id,
                        author_seq,
                    })
                } else {
                    Ok(SocialResponse::Denied)
                }
            }
            SocialRequest::Ack {
                author,
                post_id,
                author_seq,
            } => {
                if author != self.secret.public() {
                    return Ok(SocialResponse::Denied);
                }
                self.service.acknowledge_sync_event(
                    remote,
                    post_id,
                    author_seq,
                    unix_ms(),
                )?;
                Ok(SocialResponse::StoredAck {
                    author,
                    post_id,
                    author_seq,
                })
            }
            SocialRequest::Recent { author, limit } => {
                if author != self.secret.public() {
                    return Ok(SocialResponse::Denied);
                }
                // The local service is the authorization boundary. This first
                // transport slice serves only live records; tombstones remain
                // durable locally and are never exposed as deleted bodies.
                let posts = self.service.list_author_posts(
                    author,
                    &self.friends,
                    None,
                    usize::from(limit).min(MAX_SOCIAL_RECORDS),
                )?;
                let records = posts
                    .into_iter()
                    .map(|post| {
                        SignedSocialEvent::sign(
                            &self.secret,
                            SocialEvent::Create {
                                post_id: post.post_id,
                                author_seq: post.author_seq,
                                created_at_ms: post.created_at_ms,
                                body: post.body,
                            },
                        )
                    })
                    .collect::<postcard::Result<Vec<_>>>()
                    .map_err(|e| n0_error::anyerr!("social sign record: {e}"))?;
                let head_seq = records
                    .iter()
                    .filter_map(|r| match r.event {
                        SocialEvent::Create { author_seq, .. }
                        | SocialEvent::Delete { author_seq, .. } => Some(author_seq),
                    })
                    .max()
                    .unwrap_or(0);
                Ok(SocialResponse::Records {
                    author,
                    head_seq,
                    records,
                })
            }
            SocialRequest::ChangesAfter {
                author,
                after_seq,
                limit,
            } => {
                if author != self.secret.public() {
                    return Ok(SocialResponse::Denied);
                }
                let records = self.service.list_author_events_after(
                    author,
                    &self.friends,
                    after_seq,
                    usize::from(limit).min(MAX_SOCIAL_RECORDS),
                    &self.secret,
                )?;
                let head_seq = records
                    .iter()
                    .map(|record| match record.event {
                        SocialEvent::Create { author_seq, .. }
                        | SocialEvent::Delete { author_seq, .. } => author_seq,
                    })
                    .max()
                    .unwrap_or(after_seq);
                Ok(SocialResponse::Records {
                    author,
                    head_seq,
                    records,
                })
            }
        }
    }
}

/// Start the durable social outbox worker. A row is completed only after a
/// matching stored acknowledgement is received from an accepted friend.
pub fn spawn_social_outbox_worker(
    endpoint: Endpoint,
    storage: Storage,
    secret: SecretKey,
    friends: FriendsStore,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let service = SocialService::new(storage, secret.public());
        loop {
            let now = unix_ms();
            if let Ok(rows) = service.due_sync_events(now, 32) {
                for row in rows {
                    let Ok(peer_bytes) = <[u8; 32]>::try_from(row.peer_id.as_slice()) else {
                        continue;
                    };
                    let Ok(peer) = PublicKey::from_bytes(&peer_bytes) else {
                        continue;
                    };
                    let Some(record) =
                        friends.get(&crate::friends::FriendId::from_public_key(peer))
                    else {
                        continue;
                    };
                    if record.relationship != FriendRelationship::Friends {
                        continue;
                    }
                    let Ok(event) = decode::<SignedSocialEvent>(&row.event) else {
                        continue;
                    };
                    let delivered = send_publish(&endpoint, record.known_addrs.iter(), &event)
                        .await
                        .is_ok();
                    let next = if delivered {
                        now
                    } else {
                        now.saturating_add(retry_delay(row.attempts))
                    };
                    let _ = service.finish_sync_event(row.id, delivered, next);
                }
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    })
}

async fn send_publish<'a>(
    endpoint: &Endpoint,
    addrs: impl IntoIterator<Item = &'a EndpointAddr>,
    event: &SignedSocialEvent,
) -> Result<()> {
    for addr in addrs {
        let Ok(connection) = endpoint
            .connect(addr.clone(), crate::social_protocol::SOCIAL_ALPN)
            .await
        else {
            continue;
        };
        let Ok((mut send, mut recv)) = connection.open_bi().await else {
            continue;
        };
        let request = encode(&SocialRequest::Publish {
            event: event.clone(),
        })
        .map_err(|e| n0_error::anyerr!(e))?;
        send.write_u32_le(request.len() as u32)
            .await
            .map_err(|e| n0_error::anyerr!(e))?;
        send.write_all(&request)
            .await
            .map_err(|e| n0_error::anyerr!(e))?;
        send.finish().map_err(|e| n0_error::anyerr!(e))?;
        let len = recv.read_u32_le().await.map_err(|e| n0_error::anyerr!(e))? as usize;
        if len > MAX_SOCIAL_FRAME_BYTES {
            continue;
        }
        let mut bytes = vec![0; len];
        recv.read_exact(&mut bytes)
            .await
            .map_err(|e| n0_error::anyerr!(e))?;
        let response: SocialResponse = decode(&bytes).map_err(|e| n0_error::anyerr!(e))?;
        if let SocialResponse::StoredAck {
            author,
            post_id,
            author_seq,
        } = response
        {
            let (expected_id, expected_seq) = event_key(event);
            if author == event.author && post_id == expected_id && author_seq == expected_seq {
                return Ok(());
            }
        }
    }
    bail_any!("social publish was not acknowledged")
}

fn retry_delay(attempts: u64) -> u64 {
    1_000 * 2u64.saturating_pow(attempts.min(8) as u32).min(300)
}

fn unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn is_friend(friends: &FriendsStore, peer: PublicKey) -> bool {
    friends
        .get(&crate::friends::FriendId::from_public_key(peer))
        .is_some_and(|r| r.relationship == FriendRelationship::Friends)
}

fn event_key(event: &SignedSocialEvent) -> ([u8; 32], u64) {
    match event.event {
        SocialEvent::Create {
            post_id,
            author_seq,
            ..
        }
        | SocialEvent::Delete {
            post_id,
            author_seq,
            ..
        } => (post_id, author_seq),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::friends::{FriendId, FriendRecord};
    use crate::social_protocol::{SocialEvent, SocialRequest, SocialResponse};

    fn friend_store(peer: PublicKey) -> FriendsStore {
        let mut friends = FriendsStore::default();
        friends.upsert(
            FriendId::from_public_key(peer),
            FriendRecord {
                relationship: FriendRelationship::Friends,
                ..Default::default()
            },
        );
        friends
    }

    #[test]
    fn publish_requires_accepted_friend_and_returns_stored_ack() {
        let local = SecretKey::from_bytes(&[41; 32]);
        let friend = SecretKey::from_bytes(&[42; 32]);
        let service = SocialSyncProtocol::new(
            Storage::memory().unwrap(),
            local.clone(),
            friend_store(friend.public()),
        );
        let event = SignedSocialEvent::sign(
            &friend,
            SocialEvent::Create {
                post_id: [9; 32],
                author_seq: 1,
                created_at_ms: 10,
                body: "hello".into(),
            },
        )
        .unwrap();

        let response = service
            .handle(friend.public(), SocialRequest::Publish { event })
            .unwrap();
        assert!(matches!(response, SocialResponse::StoredAck { author, .. } if author == friend.public()));

        let stranger = SecretKey::from_bytes(&[43; 32]);
        let denied = service
            .handle(
                stranger.public(),
                SocialRequest::Publish {
                    event: SignedSocialEvent::sign(
                        &stranger,
                        SocialEvent::Create {
                            post_id: [8; 32],
                            author_seq: 1,
                            created_at_ms: 11,
                            body: "blocked".into(),
                        },
                    )
                    .unwrap(),
                },
            )
            .unwrap();
        assert!(matches!(denied, SocialResponse::Denied));
    }

    #[test]
    fn changes_after_includes_delete_tombstones_after_cursor() {
        let local = SecretKey::from_bytes(&[51; 32]);
        let friend = SecretKey::from_bytes(&[52; 32]);
        let storage = Storage::memory().unwrap();
        let local_service = SocialService::new(storage.clone(), local.public());
        let created = local_service.create_post("create", "remove me", Some(20)).unwrap();
        local_service
            .delete_post("delete", created.post_id, Some(30))
            .unwrap();
        let sync = SocialSyncProtocol::new(storage, local.clone(), friend_store(friend.public()));

        let response = sync
            .handle(
                friend.public(),
                SocialRequest::ChangesAfter {
                    author: local.public(),
                    after_seq: 0,
                    limit: 10,
                },
            )
            .unwrap();
        let SocialResponse::Records { records, .. } = response else {
            panic!("expected social records");
        };
        // The terminal tombstone replaces the create at the same author
        // sequence, so replay after the cursor yields one safe delete event.
        assert_eq!(records.len(), 1);
        assert!(matches!(records[0].event, SocialEvent::Delete { .. }));
    }
}
