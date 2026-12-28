//! Atomic, runtime-authorized friend relationship lifecycle transitions.
use crate::{
    friend_request::{FriendRequest, FriendRequestError, FriendRequestStatus, FriendRequestStore},
    friends::{FriendId, FriendRelationship, FriendsStore},
    storage::Storage,
};
use n0_error::Result;

/// Coordinates friend request and relationship persistence in one SQLite commit.
#[derive(Debug)]
pub struct RelationshipTransitions<'a> {
    storage: &'a Storage,
    friends: &'a mut FriendsStore,
    requests: &'a mut FriendRequestStore,
    local_peer: String,
}

impl<'a> RelationshipTransitions<'a> {
    /// Construct a transition coordinator bound to the local peer identity.
    pub fn new(
        storage: &'a Storage,
        friends: &'a mut FriendsStore,
        requests: &'a mut FriendRequestStore,
        local_peer: impl Into<String>,
    ) -> Self {
        Self {
            storage,
            friends,
            requests,
            local_peer: local_peer.into(),
        }
    }

    /// Create an outgoing request; only the local identity may be its requester.
    pub fn create(
        &mut self,
        requester: &str,
        recipient: &str,
        message: Option<String>,
    ) -> Result<(FriendRequest, FriendRelationship)> {
        self.authorize(requester, "create")?;
        let current = self
            .friends
            .get(&FriendId::new(recipient))
            .map(|r| r.relationship)
            .unwrap_or(FriendRelationship::NotFriend);
        if current != FriendRelationship::NotFriend {
            return Err(anyhow::anyhow!(
                "cannot create a friend request while relationship is {current:?}"
            )
            .into());
        }
        let mut requests = self.requests.clone();
        let request = requests
            .send_request(requester, recipient, message)
            .map_err(domain_error)?;
        self.commit(&requests, self.friends)?;
        *self.requests = requests;
        Ok((request, FriendRelationship::NotFriend))
    }

    /// Prepare an outgoing invitation request together with the exact signed
    /// `ContactAction::FriendRequest` bytes that will be delivered over
    /// whisper.
    ///
    /// The pending request, its signed bytes, and the (still `NotFriend`)
    /// relationship record for the recipient are written in one SQLite
    /// transaction. In-memory stores are only published after the commit
    /// succeeds, so a storage failure leaves both the durable rows and the
    /// caller's stores unchanged.
    ///
    /// # Errors
    ///
    /// - The requester is not the local peer (authorization).
    /// - The recipient is the requester (self invitation).
    /// - The relationship is already established or blocked.
    /// - A pending request already exists between the pair.
    pub fn prepare_outgoing(
        &mut self,
        requester: &str,
        recipient: &str,
        message: Option<String>,
        signed_action: Vec<u8>,
    ) -> Result<FriendRequest> {
        self.authorize(requester, "prepare outgoing")?;
        if requester == recipient {
            return Err(anyhow::anyhow!("cannot prepare an invitation to yourself").into());
        }
        if let Some(record) = self.friends.get(&FriendId::new(recipient)) {
            if record.relationship != FriendRelationship::NotFriend {
                return Err(anyhow::anyhow!(
                    "cannot prepare an invitation while relationship is {:?}",
                    record.relationship
                )
                .into());
            }
        }
        let mut requests = self.requests.clone();
        let request = requests
            .send_request(requester, recipient, message)
            .map_err(domain_error)?;
        requests.store_pending_signed_message(request.id.clone(), signed_action);
        let mut friends = self.friends.clone();
        // The invitation records the recipient as a known peer without
        // granting friendship; only an accepted request may do that.
        friends.ensure_friend(FriendId::new(recipient));
        self.commit(&requests, &friends)?;
        *self.requests = requests;
        *self.friends = friends;
        Ok(request)
    }

    /// Accept an incoming request for the local peer.
    pub fn accept(&mut self, request_id: &str, actor: &str) -> Result<FriendRelationship> {
        let mut requests = self.requests.clone();
        let request = requests
            .accept_request(request_id, actor)
            .map_err(domain_error)?;
        self.authorize(actor, "accept")?;
        if self
            .friends
            .get(&FriendId::new(&request.requester))
            .is_some_and(|r| r.relationship != FriendRelationship::NotFriend)
        {
            return Err(anyhow::anyhow!(
                "cannot accept a request while the relationship is already established or blocked"
            )
            .into());
        }
        let id = FriendId::new(request.requester.clone());
        let mut friends = self.friends.clone();
        friends.set_relationship(id, FriendRelationship::Friends);
        self.commit(&requests, &friends)?;
        *self.requests = requests;
        *self.friends = friends;
        Ok(FriendRelationship::Friends)
    }

    /// Decline an incoming request for the local peer.
    pub fn decline(&mut self, request_id: &str, actor: &str) -> Result<FriendRelationship> {
        let mut requests = self.requests.clone();
        let request = requests
            .decline_request(request_id, actor)
            .map_err(domain_error)?;
        self.authorize(actor, "decline")?;
        let mut friends = self.friends.clone();
        friends.set_relationship(
            FriendId::new(request.requester),
            FriendRelationship::NotFriend,
        );
        self.commit(&requests, &friends)?;
        *self.requests = requests;
        *self.friends = friends;
        Ok(FriendRelationship::NotFriend)
    }

    /// Block a peer, closing any pending request between the pair atomically.
    pub fn block(&mut self, peer: &str, actor: &str) -> Result<FriendRelationship> {
        self.authorize(actor, "block")?;
        if peer == actor {
            return Err(anyhow::anyhow!("cannot block yourself").into());
        }
        let mut requests = self.requests.clone();
        requests.close_pending_with(peer, &self.local_peer, FriendRequestStatus::Declined);
        let mut friends = self.friends.clone();
        friends.set_relationship(FriendId::new(peer), FriendRelationship::Blocked);
        self.commit(&requests, &friends)?;
        *self.requests = requests;
        *self.friends = friends;
        Ok(FriendRelationship::Blocked)
    }

    /// Unblock a peer and return the relationship to `NotFriend`.
    pub fn unblock(&mut self, peer: &str, actor: &str) -> Result<FriendRelationship> {
        self.authorize(actor, "unblock")?;
        let id = FriendId::new(peer);
        if self.friends.get(&id).map(|r| r.relationship) != Some(FriendRelationship::Blocked) {
            return Err(anyhow::anyhow!("cannot unblock a peer that is not blocked").into());
        }
        let mut friends = self.friends.clone();
        friends.set_relationship(id, FriendRelationship::NotFriend);
        self.commit(self.requests, &friends)?;
        *self.friends = friends;
        Ok(FriendRelationship::NotFriend)
    }

    fn authorize(&self, actor: &str, action: &str) -> Result<()> {
        if actor != self.local_peer {
            return Err(
                anyhow::anyhow!("unauthorized {action}: actor is not the local peer").into(),
            );
        }
        Ok(())
    }

    fn commit(&self, requests: &FriendRequestStore, friends: &FriendsStore) -> Result<()> {
        self.storage.with_transaction(|tx| {
            friends.persist_in_transaction(tx)?;
            requests.persist_in_transaction(tx)?;
            Ok(())
        })
    }
}

fn domain_error(error: FriendRequestError) -> n0_error::AnyError {
    anyhow::anyhow!("{error}").into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp() -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "boru-rel-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    #[test]
    fn lifecycle_and_atomic_failure() {
        let dir = temp();
        let storage = Storage::open(&dir).unwrap();
        let local = iroh::SecretKey::generate().public().to_string();
        let peer = iroh::SecretKey::generate().public().to_string();
        let mut friends = FriendsStore::empty_at(&dir);
        let mut requests = FriendRequestStore::empty_at(&dir);
        let _outgoing = RelationshipTransitions::new(&storage, &mut friends, &mut requests, &local)
            .create(
                &local,
                &iroh::SecretKey::generate().public().to_string(),
                Some("hello".into()),
            )
            .unwrap();
        let req = requests.send_request(&peer, &local, None).unwrap();
        assert!(
            RelationshipTransitions::new(&storage, &mut friends, &mut requests, &local)
                .accept(&req.id, &peer)
                .is_err()
        );
        assert!(
            RelationshipTransitions::new(&storage, &mut friends, &mut requests, &peer)
                .decline(&req.id, &local)
                .is_err()
        );
        assert_eq!(
            RelationshipTransitions::new(&storage, &mut friends, &mut requests, &local)
                .accept(&req.id, &local)
                .unwrap(),
            FriendRelationship::Friends
        );
        let decliner = iroh::SecretKey::generate().public().to_string();
        let decline_request = requests.send_request(&decliner, &local, None).unwrap();
        assert_eq!(
            RelationshipTransitions::new(&storage, &mut friends, &mut requests, &local)
                .decline(&decline_request.id, &local)
                .unwrap(),
            FriendRelationship::NotFriend
        );
        assert_eq!(
            RelationshipTransitions::new(&storage, &mut friends, &mut requests, &local)
                .block(&peer, &local)
                .unwrap(),
            FriendRelationship::Blocked
        );
        assert_eq!(
            RelationshipTransitions::new(&storage, &mut friends, &mut requests, &local)
                .unblock(&peer, &local)
                .unwrap(),
            FriendRelationship::NotFriend
        );

        let next = RelationshipTransitions::new(&storage, &mut friends, &mut requests, &local)
            .create(&local, &peer, None)
            .unwrap()
            .0;
        storage.with_conn(|conn| { conn.execute_batch("CREATE TRIGGER fail_requests BEFORE INSERT ON friend_requests BEGIN SELECT RAISE(ABORT, 'injected'); END;").map_err(|e| anyhow::anyhow!(e).into()) }).unwrap();
        let result = RelationshipTransitions::new(&storage, &mut friends, &mut requests, &local)
            .block(&peer, &local);
        assert!(result.is_err());
        assert_eq!(
            friends.get(&FriendId::new(&peer)).unwrap().relationship,
            FriendRelationship::NotFriend
        );
        assert_eq!(
            requests.get(&next.id).unwrap().status,
            FriendRequestStatus::Pending
        );
        let durable_friends = FriendsStore::load_from_sqlite(&storage, &dir);
        assert_eq!(
            durable_friends
                .get(&FriendId::new(&peer))
                .unwrap()
                .relationship,
            FriendRelationship::NotFriend
        );
        let durable_requests = FriendRequestStore::load(&dir).unwrap();
        assert_eq!(
            durable_requests.get(&next.id).unwrap().status,
            FriendRequestStatus::Pending
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn prepare_outgoing_persists_signed_request_atomically_and_rejects_invalid_pairs() {
        let dir = temp();
        let storage = Storage::open(&dir).unwrap();
        let local = iroh::SecretKey::generate().public().to_string();
        let peer = iroh::SecretKey::generate().public().to_string();
        let other = iroh::SecretKey::generate().public().to_string();
        let mut friends = FriendsStore::empty_at(&dir);
        let mut requests = FriendRequestStore::empty_at(&dir);
        let signed_action = b"signed ContactAction::FriendRequest bytes".to_vec();

        let request = RelationshipTransitions::new(&storage, &mut friends, &mut requests, &local)
            .prepare_outgoing(&local, &peer, Some("hello".into()), signed_action.clone())
            .expect("valid outbound request should prepare");
        assert_eq!(request.status, FriendRequestStatus::Pending);
        assert_eq!(request.requester, local);
        assert_eq!(request.recipient, peer);
        assert_eq!(
            friends.get(&FriendId::new(&peer)).unwrap().relationship,
            FriendRelationship::NotFriend
        );
        assert_eq!(
            requests.take_pending_signed_message(&request.id),
            Some(signed_action.clone())
        );

        let durable_requests = FriendRequestStore::load(&dir).unwrap();
        assert_eq!(
            durable_requests.get(&request.id).unwrap().status,
            FriendRequestStatus::Pending
        );
        assert_eq!(
            durable_requests
                .clone()
                .take_pending_signed_message(&request.id),
            Some(signed_action)
        );

        assert!(
            RelationshipTransitions::new(&storage, &mut friends, &mut requests, &local)
                .prepare_outgoing(&local, &local, None, vec![1])
                .is_err(),
            "self invitation must be rejected"
        );
        assert!(
            RelationshipTransitions::new(&storage, &mut friends, &mut requests, &local)
                .prepare_outgoing(&local, &peer, None, vec![2])
                .is_err(),
            "duplicate pending invitation must be rejected"
        );
        assert!(
            RelationshipTransitions::new(&storage, &mut friends, &mut requests, &other)
                .prepare_outgoing(&local, &other, None, vec![3])
                .is_err(),
            "non-local requester must be rejected"
        );

        RelationshipTransitions::new(&storage, &mut friends, &mut requests, &local)
            .block(&other, &local)
            .unwrap();
        assert!(
            RelationshipTransitions::new(&storage, &mut friends, &mut requests, &local)
                .prepare_outgoing(&local, &other, None, vec![4])
                .is_err(),
            "blocked invitation must be rejected"
        );
        assert!(requests.list_pending(&other).is_empty());

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn prepare_outgoing_rolls_back_request_and_signed_bytes_on_sqlite_failure() {
        let dir = temp();
        let storage = Storage::open(&dir).unwrap();
        let local = iroh::SecretKey::generate().public().to_string();
        let peer = iroh::SecretKey::generate().public().to_string();
        let mut friends = FriendsStore::empty_at(&dir);
        let mut requests = FriendRequestStore::empty_at(&dir);
        storage.with_conn(|conn| {
            conn.execute_batch("CREATE TRIGGER fail_pending_message BEFORE INSERT ON friend_request_pending_messages BEGIN SELECT RAISE(ABORT, 'injected prepare failure'); END;")
                .map_err(|e| anyhow::anyhow!(e).into())
        }).unwrap();

        assert!(
            RelationshipTransitions::new(&storage, &mut friends, &mut requests, &local)
                .prepare_outgoing(&local, &peer, Some("hello".into()), vec![9, 8, 7])
                .is_err()
        );
        assert!(requests.list_pending(&peer).is_empty());
        assert!(friends.get(&FriendId::new(&peer)).is_none());
        let durable_requests = FriendRequestStore::load(&dir).unwrap();
        assert!(durable_requests.list_pending(&peer).is_empty());
        assert!(FriendsStore::load_from_sqlite(&storage, &dir)
            .get(&FriendId::new(&peer))
            .is_none());

        let _ = std::fs::remove_dir_all(dir);
    }
}
