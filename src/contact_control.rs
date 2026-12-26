//! Authenticated application of signed contact controls received over Whisper.

use std::path::Path;

use iroh::PublicKey;
use n0_error::Result;

use crate::{
    contact::{direct_topic, validate_addrs, ContactAction, SignedContactMessage},
    friend_request::{FriendRequestError, FriendRequestStatus, FriendRequestStore},
    friends::{DirectConversationState, FriendId, FriendRelationship, FriendsStore},
    storage::Storage,
};

/// The durable effect of applying one authenticated contact control.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContactControlResult {
    /// A relationship, request, or direct-conversation record was committed.
    Applied,
    /// The request was already pending; no duplicate request was created.
    Duplicate,
    /// The signed action is valid but not applicable to the current relationship.
    Ignored,
}

/// Verify and apply a control received from `transport_peer`.
///
/// The envelope signer must match the authenticated Whisper peer. Every
/// relationship mutation is prepared on cloned stores and committed together
/// before the in-memory stores are replaced.
pub fn apply_received_control(
    storage: &Storage,
    data_dir: &Path,
    local_peer: PublicKey,
    transport_peer: PublicKey,
    content: &[u8],
) -> Result<ContactControlResult> {
    let (sender, action) = SignedContactMessage::verify(content, Some(transport_peer))?;
    if sender == local_peer {
        return Err(
            anyhow::anyhow!("cannot apply a contact control from the local identity").into(),
        );
    }

    let mut friends = FriendsStore::try_load_from_sqlite(storage, data_dir.to_path_buf())?;
    let mut requests = FriendRequestStore::load(data_dir)?;
    let friend_id = FriendId::from_public_key(sender);
    let relationship = friends
        .get(&friend_id)
        .map(|record| record.relationship)
        .unwrap_or(FriendRelationship::NotFriend);
    if relationship == FriendRelationship::Blocked {
        return Err(anyhow::anyhow!("contact control rejected for blocked peer").into());
    }

    match action {
        ContactAction::FriendRequest { name } => {
            if relationship == FriendRelationship::Friends {
                return Ok(ContactControlResult::Ignored);
            }
            let mut next_friends = friends.clone();
            if let Some(name) = name {
                next_friends.ensure_friend(friend_id).last_announced_name = Some(name);
            }
            let mut next_requests = requests.clone();
            let result = match next_requests.send_request(
                sender.to_string(),
                local_peer.to_string(),
                None,
            ) {
                Ok(_) => ContactControlResult::Applied,
                Err(FriendRequestError::DuplicatePending { .. }) => ContactControlResult::Duplicate,
                Err(error) => {
                    return Err(anyhow::anyhow!("store incoming friend request: {error}").into())
                }
            };
            persist(
                &mut friends,
                &mut requests,
                next_friends,
                next_requests,
                storage,
            )?;
            Ok(result)
        }
        ContactAction::FriendRequestAccepted => {
            let local = local_peer.to_string();
            let remote = sender.to_string();
            let Some(request_id) = requests
                .list_outgoing_by_status(&local, FriendRequestStatus::Pending)
                .into_iter()
                .find(|request| request.recipient == remote)
                .map(|request| request.id.clone())
            else {
                return Ok(ContactControlResult::Ignored);
            };
            let mut next_requests = requests.clone();
            next_requests
                .confirm_outgoing_accepted(&request_id, &local)
                .map_err(|error| anyhow::anyhow!("confirm outgoing request: {error}"))?;
            next_requests.take_pending_signed_message(&request_id);
            let mut next_friends = friends.clone();
            let record = next_friends.ensure_friend(friend_id);
            record.relationship = FriendRelationship::Friends;
            record.set_direct_conversation(
                direct_topic(&local_peer, &sender),
                DirectConversationState::Active,
            );
            persist(
                &mut friends,
                &mut requests,
                next_friends,
                next_requests,
                storage,
            )?;
            Ok(ContactControlResult::Applied)
        }
        ContactAction::FriendRequestRejected => {
            let local = local_peer.to_string();
            let remote = sender.to_string();
            let Some(request_id) = requests
                .list_outgoing_by_status(&local, FriendRequestStatus::Pending)
                .into_iter()
                .find(|request| request.recipient == remote)
                .map(|request| request.id.clone())
            else {
                return Ok(ContactControlResult::Ignored);
            };
            let mut next_requests = requests.clone();
            // The authenticated remote sender is the recipient of our request.
            next_requests
                .decline_request(&request_id, &remote)
                .map_err(|error| anyhow::anyhow!("confirm outgoing decline: {error}"))?;
            next_requests.take_pending_signed_message(&request_id);
            let next_friends = friends.clone();
            persist(
                &mut friends,
                &mut requests,
                next_friends,
                next_requests,
                storage,
            )?;
            Ok(ContactControlResult::Applied)
        }
        ContactAction::ConversationInvite { topic, addrs } => {
            if relationship != FriendRelationship::Friends {
                return Ok(ContactControlResult::Ignored);
            }
            if topic != direct_topic(&local_peer, &sender) || !validate_addrs(sender, &addrs) {
                return Err(anyhow::anyhow!("invalid direct conversation invitation").into());
            }
            let mut next_friends = friends.clone();
            let record = next_friends.ensure_friend(friend_id);
            record.record_addrs(addrs);
            record.set_direct_conversation(topic, DirectConversationState::Active);
            let next_requests = requests.clone();
            persist(
                &mut friends,
                &mut requests,
                next_friends,
                next_requests,
                storage,
            )?;
            Ok(ContactControlResult::Applied)
        }
        ContactAction::AddressUpdate { addrs } => {
            if relationship != FriendRelationship::Friends {
                return Ok(ContactControlResult::Ignored);
            }
            if !validate_addrs(sender, &addrs) {
                return Err(anyhow::anyhow!(
                    "address update contains an address owned by another peer"
                )
                .into());
            }
            let mut next_friends = friends.clone();
            next_friends.ensure_friend(friend_id).record_addrs(addrs);
            let next_requests = requests.clone();
            persist(
                &mut friends,
                &mut requests,
                next_friends,
                next_requests,
                storage,
            )?;
            Ok(ContactControlResult::Applied)
        }
        ContactAction::MailboxAdvertise { .. } | ContactAction::TunnelOffer { .. } => {
            Ok(ContactControlResult::Ignored)
        }
    }
}

fn persist(
    friends: &mut FriendsStore,
    requests: &mut FriendRequestStore,
    next_friends: FriendsStore,
    next_requests: FriendRequestStore,
    storage: &Storage,
) -> Result<()> {
    storage.with_transaction(|tx| {
        next_friends.persist_in_transaction(tx)?;
        next_requests.persist_in_transaction(tx)?;
        Ok(())
    })?;
    *friends = next_friends;
    *requests = next_requests;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::relationship_transitions::RelationshipTransitions;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "boru-contact-control-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn signed(secret: &iroh::SecretKey, action: ContactAction) -> Vec<u8> {
        SignedContactMessage::sign(secret, &action).unwrap()
    }

    fn stores(dir: &std::path::Path) -> (Storage, FriendsStore, FriendRequestStore) {
        let storage = Storage::open(dir).unwrap();
        let friends = FriendsStore::empty_at(dir);
        let requests = FriendRequestStore::empty_at(dir);
        (storage, friends, requests)
    }

    #[test]
    fn verifies_transport_identity_and_rejects_invalid_or_self_controls() {
        let dir = temp_dir();
        let (storage, _, _) = stores(&dir);
        let local = iroh::SecretKey::generate();
        let sender = iroh::SecretKey::generate();
        let other = iroh::SecretKey::generate();
        let bytes = signed(&sender, ContactAction::FriendRequest { name: None });
        assert!(
            apply_received_control(&storage, &dir, local.public(), other.public(), &bytes).is_err()
        );
        assert!(apply_received_control(
            &storage,
            &dir,
            local.public(),
            sender.public(),
            b"invalid"
        )
        .is_err());
        let self_bytes = signed(&local, ContactAction::FriendRequest { name: None });
        assert!(apply_received_control(
            &storage,
            &dir,
            local.public(),
            local.public(),
            &self_bytes
        )
        .is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn incoming_requests_are_blocked_and_duplicate_safe() {
        let dir = temp_dir();
        let (storage, mut friends, requests) = stores(&dir);
        let local = iroh::SecretKey::generate();
        let peer = iroh::SecretKey::generate();
        friends.set_relationship(
            FriendId::from_public_key(peer.public()),
            FriendRelationship::Blocked,
        );
        friends.save_to_sqlite(&storage).unwrap();
        let bytes = signed(
            &peer,
            ContactAction::FriendRequest {
                name: Some("Peer".into()),
            },
        );
        assert!(
            apply_received_control(&storage, &dir, local.public(), peer.public(), &bytes).is_err()
        );
        assert!(requests.is_empty());

        friends.set_relationship(
            FriendId::from_public_key(peer.public()),
            FriendRelationship::NotFriend,
        );
        friends.save_to_sqlite(&storage).unwrap();
        assert_eq!(
            apply_received_control(&storage, &dir, local.public(), peer.public(), &bytes).unwrap(),
            ContactControlResult::Applied
        );
        assert_eq!(
            apply_received_control(&storage, &dir, local.public(), peer.public(), &bytes).unwrap(),
            ContactControlResult::Duplicate
        );
        let persisted = FriendRequestStore::load(&dir).unwrap();
        assert_eq!(
            persisted
                .list_incoming_by_status(&local.public().to_string(), FriendRequestStatus::Pending)
                .len(),
            1
        );
        let persisted_friends = FriendsStore::try_load_from_sqlite(&storage, dir.clone()).unwrap();
        assert_eq!(
            persisted_friends
                .get(&FriendId::from_public_key(peer.public()))
                .unwrap()
                .last_announced_name
                .as_deref(),
            Some("Peer")
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn authenticated_accept_and_decline_update_only_matching_outgoing_requests() {
        let dir = temp_dir();
        let (storage, mut friends, mut requests) = stores(&dir);
        let local = iroh::SecretKey::generate();
        let accepted_peer = iroh::SecretKey::generate();
        let declined_peer = iroh::SecretKey::generate();
        let accepted_request = RelationshipTransitions::new(
            &storage,
            &mut friends,
            &mut requests,
            local.public().to_string(),
        )
        .create(
            &local.public().to_string(),
            &accepted_peer.public().to_string(),
            None,
        )
        .unwrap()
        .0;
        let declined_request = RelationshipTransitions::new(
            &storage,
            &mut friends,
            &mut requests,
            local.public().to_string(),
        )
        .create(
            &local.public().to_string(),
            &declined_peer.public().to_string(),
            None,
        )
        .unwrap()
        .0;

        assert_eq!(
            apply_received_control(
                &storage,
                &dir,
                local.public(),
                accepted_peer.public(),
                &signed(&accepted_peer, ContactAction::FriendRequestAccepted)
            )
            .unwrap(),
            ContactControlResult::Applied
        );
        assert_eq!(
            apply_received_control(
                &storage,
                &dir,
                local.public(),
                declined_peer.public(),
                &signed(&declined_peer, ContactAction::FriendRequestRejected)
            )
            .unwrap(),
            ContactControlResult::Applied
        );
        let persisted = FriendRequestStore::load(&dir).unwrap();
        assert_eq!(
            persisted.get(&accepted_request.id).unwrap().status,
            FriendRequestStatus::Accepted
        );
        assert_eq!(
            persisted.get(&declined_request.id).unwrap().status,
            FriendRequestStatus::Declined
        );
        let persisted_friends = FriendsStore::try_load_from_sqlite(&storage, dir.clone()).unwrap();
        let accepted = persisted_friends
            .get(&FriendId::from_public_key(accepted_peer.public()))
            .unwrap();
        assert_eq!(accepted.relationship, FriendRelationship::Friends);
        assert_eq!(
            accepted.direct_conversation().unwrap().state,
            DirectConversationState::Active
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn conversation_invites_do_not_create_friendships() {
        let dir = temp_dir();
        let (storage, _, _) = stores(&dir);
        let local = iroh::SecretKey::generate();
        let peer = iroh::SecretKey::generate();
        let topic = direct_topic(&local.public(), &peer.public());
        let bytes = signed(
            &peer,
            ContactAction::ConversationInvite {
                topic,
                addrs: Vec::new(),
            },
        );
        assert_eq!(
            apply_received_control(&storage, &dir, local.public(), peer.public(), &bytes).unwrap(),
            ContactControlResult::Ignored
        );
        assert!(FriendsStore::try_load_from_sqlite(&storage, dir.clone())
            .unwrap()
            .is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn failed_transaction_leaves_in_memory_and_sqlite_state_unchanged() {
        let dir = temp_dir();
        let (storage, _, _) = stores(&dir);
        storage.with_conn(|conn| {
            conn.execute_batch("CREATE TRIGGER reject_friend_request BEFORE INSERT ON friend_requests BEGIN SELECT RAISE(ABORT, 'test rollback'); END;")
                .map_err(|error| n0_error::anyerr!("create rollback trigger: {error}"))?;
            Ok(())
        }).unwrap();
        let local = iroh::SecretKey::generate();
        let peer = iroh::SecretKey::generate();
        let bytes = signed(
            &peer,
            ContactAction::FriendRequest {
                name: Some("Peer".into()),
            },
        );
        assert!(
            apply_received_control(&storage, &dir, local.public(), peer.public(), &bytes).is_err()
        );
        assert!(FriendsStore::try_load_from_sqlite(&storage, dir.clone())
            .unwrap()
            .is_empty());
        assert!(FriendRequestStore::load(&dir).unwrap().is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
