//! Shared, GUI-free planning and execution for room-ticket joins.

use crate::{
    chat_core::protocol::{ManagedRoomInvitation, ManagedRoomInvitationV2, RoomInvitation, Ticket},
    desktop_runtime::RoomSenderSession,
    discovery_topic::{topic_kind, TopicKind},
    storage::Storage,
    TopicId,
};
use iroh::{EndpointAddr, PublicKey};

/// Sanitized failure categories for ticket joining.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TicketJoinError {
    /// The input was empty after trimming.
    Empty,
    /// The ticket was malformed or points to a forbidden topic.
    Invalid,
    /// A managed invitation is not authorized for this identity.
    NotAuthorized,
    /// Joining failed internally.
    Internal,
}

/// The authorization model represented by a parsed invitation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InvitationKind {
    /// An ordinary stable or legacy room ticket.
    Open,
    /// Legacy managed invitation format.
    ManagedV1 {
        /// Owner key pinned by the signed bootstrap.
        owner: PublicKey,
    },
    /// Recipient-authorized managed invitation format.
    ManagedV2 {
        /// Identity explicitly authorized by the invitation.
        recipient: PublicKey,
    },
}

/// Parsed and authorized data needed to join a room.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TicketJoinPlan {
    /// Room topic.
    pub topic: TopicId,
    /// Ticket-provided bootstrap endpoints.
    pub peers: Vec<EndpointAddr>,
    /// Invitation authorization classification.
    pub invitation: InvitationKind,
}

/// Parse a room invitation and apply managed-room authorization to storage.
pub fn plan_ticket_join(
    ticket: &str,
    storage: Option<&Storage>,
) -> Result<TicketJoinPlan, TicketJoinError> {
    let ticket = ticket.trim();
    if ticket.is_empty() {
        return Err(TicketJoinError::Empty);
    }

    let (decoded, invitation) = if ticket.starts_with(ManagedRoomInvitationV2::PREFIX) {
        let managed =
            ManagedRoomInvitationV2::parse(ticket).map_err(|_| TicketJoinError::Invalid)?;
        let storage = storage.ok_or(TicketJoinError::NotAuthorized)?;
        storage
            .accept_room_authorization_invitation_v2(&managed)
            .map_err(|_| TicketJoinError::NotAuthorized)?;
        match storage.load_room_authorization(&managed.ticket.topic) {
            Ok(Some(_)) => (),
            _ => return Err(TicketJoinError::NotAuthorized),
        }
        (
            managed.ticket.clone(),
            InvitationKind::ManagedV2 {
                recipient: managed.recipient,
            },
        )
    } else if ticket.starts_with(ManagedRoomInvitation::PREFIX) {
        let managed = ManagedRoomInvitation::parse(ticket).map_err(|_| TicketJoinError::Invalid)?;
        let storage = storage.ok_or(TicketJoinError::NotAuthorized)?;
        storage
            .accept_room_authorization_bootstrap(
                &managed.ticket.topic,
                &managed.bootstrap,
                managed.bootstrap.owner,
            )
            .map_err(|_| TicketJoinError::NotAuthorized)?;
        match storage.load_room_authorization(&managed.ticket.topic) {
            Ok(Some(_)) => (),
            _ => return Err(TicketJoinError::NotAuthorized),
        }
        (
            managed.ticket.clone(),
            InvitationKind::ManagedV1 {
                owner: managed.bootstrap.owner,
            },
        )
    } else {
        let decoded = match RoomInvitation::parse(ticket).map_err(|_| TicketJoinError::Invalid)? {
            RoomInvitation::Stable(invite) => {
                Ticket::with_discovery(invite.topic, Vec::new(), invite.discovery_secret)
            }
            RoomInvitation::Legacy(ticket) => ticket,
        };
        (decoded, InvitationKind::Open)
    };

    if topic_kind(decoded.topic) == TopicKind::Discovery {
        return Err(TicketJoinError::Invalid);
    }
    Ok(TicketJoinPlan {
        topic: decoded.topic,
        peers: decoded.peers,
        invitation,
    })
}

/// Join the planned topic, including endpoint hints supplied by its ticket.
pub async fn execute_ticket_join(
    session: &RoomSenderSession,
    plan: &TicketJoinPlan,
) -> Result<(), TicketJoinError> {
    session
        .join_with_peers(
            plan.topic.as_bytes().to_owned(),
            plan.peers.iter().map(|peer| peer.id).collect(),
        )
        .await
        .map_err(|_| TicketJoinError::Internal)
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::{
        authorization::{AuthorizationAction, AuthorizationBootstrap, AuthorizationEvent, Role},
        chat_core::protocol::{ManagedRoomInvitationV2, Ticket},
    };

    fn managed_v2_invitation(
        owner: &iroh::SecretKey,
        recipient: &iroh::SecretKey,
        topic: TopicId,
    ) -> String {
        let event = AuthorizationEvent::sign(
            owner,
            topic,
            1,
            recipient.public(),
            AuthorizationAction::Admit { role: Role::Member },
        )
        .unwrap();
        ManagedRoomInvitationV2 {
            version: 2,
            ticket: Ticket::new(topic, Vec::new()),
            bootstrap: AuthorizationBootstrap::sign(owner, topic).unwrap(),
            recipient: recipient.public(),
            events: vec![event],
        }
        .encode()
        .unwrap()
    }

    #[test]
    fn empty_and_whitespace_tickets_are_rejected() {
        for input in ["", "   "] {
            assert_eq!(plan_ticket_join(input, None), Err(TicketJoinError::Empty));
        }
    }

    #[test]
    fn malformed_ticket_is_invalid() {
        assert_eq!(
            plan_ticket_join("not a ticket", None),
            Err(TicketJoinError::Invalid)
        );
    }

    #[test]
    fn directory_topic_ticket_is_invalid() {
        let ticket = Ticket::new(crate::discovery_topic::BORU_DISCOVERY_TOPIC_V1, Vec::new());
        assert_eq!(
            plan_ticket_join(&ticket.to_string(), None),
            Err(TicketJoinError::Invalid)
        );
    }

    #[test]
    fn managed_v2_ticket_requires_authorized_storage() {
        let owner = iroh::SecretKey::from_bytes(&[0x71; 32]);
        let recipient = iroh::SecretKey::from_bytes(&[0x72; 32]);
        let encoded = managed_v2_invitation(&owner, &recipient, TopicId::from_bytes([0x73; 32]));
        assert_eq!(
            plan_ticket_join(&encoded, None),
            Err(TicketJoinError::NotAuthorized)
        );
    }

    #[test]
    fn managed_v2_ticket_plans_authorized_join() {
        let owner = iroh::SecretKey::from_bytes(&[0x71; 32]);
        let recipient = iroh::SecretKey::from_bytes(&[0x72; 32]);
        let topic = TopicId::from_bytes([0x73; 32]);
        let encoded = managed_v2_invitation(&owner, &recipient, topic);
        let storage = Storage::memory().unwrap();
        let plan = plan_ticket_join(&encoded, Some(&storage)).unwrap();
        assert_eq!(plan.topic, topic);
        assert!(plan.peers.is_empty());
        assert_eq!(
            plan.invitation,
            InvitationKind::ManagedV2 {
                recipient: recipient.public()
            }
        );
    }
}
