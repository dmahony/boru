//! Typed, UI-independent invitation parsing and managed-room admission.
//!
//! This service deliberately accepts no caller-supplied identity. Recipient identity
//! for managed v2 invitations is bound into and validated from the signed envelope.

use crate::{
    chat_core::protocol::{ManagedRoomInvitation, ManagedRoomInvitationV2, RoomInvitation, Ticket},
    discovery_topic::{topic_kind, TopicKind},
    storage::Storage,
};

/// The decoded invitation and its transport ticket after admission checks.
#[derive(Clone, Debug)]
pub struct AcceptedRoomInvitation {
    /// Ticket preserving all supplied peer/bootstrap addresses.
    pub ticket: Ticket,
    /// Whether the accepted invitation carried managed-room authorization.
    pub managed: bool,
}

/// Parse and accept an invitation, persisting managed-room authority before join.
///
/// Managed v1 pins only its verified owner root and does not itself grant room
/// membership. Managed v2 persists its validated recipient-bound admission history.
/// Ticket-only invitations retain their original peers and discovery secret. Gossip
/// subscription and the application's metadata/roster setup remain the caller's job;
/// this service does not replace `subscribe_and_join`.
pub fn accept_room_invitation(
    input: &str,
    storage: Option<&Storage>,
) -> anyhow::Result<AcceptedRoomInvitation> {
    let input = input.trim();
    anyhow::ensure!(!input.is_empty(), "invitation is empty");

    let v2 = if input.starts_with(ManagedRoomInvitationV2::PREFIX) {
        Some(ManagedRoomInvitationV2::parse(input)?)
    } else {
        None
    };
    let v1 = if v2.is_none() && input.starts_with(ManagedRoomInvitation::PREFIX) {
        Some(ManagedRoomInvitation::parse(input)?)
    } else {
        None
    };
    let ticket = if let Some(invitation) = &v2 {
        invitation.ticket.clone()
    } else if let Some(invitation) = &v1 {
        invitation.ticket.clone()
    } else {
        match RoomInvitation::parse(input)? {
            RoomInvitation::Stable(invite) => Ticket {
                topic: invite.topic,
                peers: Vec::new(),
                discovery_secret: Some(invite.discovery_secret),
            },
            RoomInvitation::Legacy(ticket) => ticket,
        }
    };

    if topic_kind(ticket.topic) == TopicKind::Discovery {
        anyhow::bail!("discovery topics cannot be joined as rooms");
    }

    if let Some(invitation) = &v2 {
        let storage = storage.ok_or_else(|| {
            anyhow::anyhow!("SQLite storage unavailable; managed room cannot be joined")
        })?;
        storage.accept_room_authorization_invitation_v2(invitation)?;
        ensure_managed_policy(storage, &ticket)?;
    } else if let Some(invitation) = &v1 {
        let storage = storage.ok_or_else(|| {
            anyhow::anyhow!("SQLite storage unavailable; managed room cannot be joined")
        })?;
        storage.accept_room_authorization_bootstrap(
            &ticket.topic,
            &invitation.bootstrap,
            invitation.bootstrap.owner,
        )?;
        ensure_managed_policy(storage, &ticket)?;
    }

    Ok(AcceptedRoomInvitation {
        ticket,
        managed: v1.is_some() || v2.is_some(),
    })
}

fn ensure_managed_policy(storage: &Storage, ticket: &Ticket) -> anyhow::Result<()> {
    match storage.load_room_authorization(&ticket.topic)? {
        Some(_) => Ok(()),
        None => anyhow::bail!("managed-room policy is missing; access remains denied"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_invalid_ticket_without_network_or_storage() {
        let error = accept_room_invitation("not-a-room-invitation", None).unwrap_err();
        assert!(!error.to_string().is_empty());
    }

    #[test]
    fn managed_invitation_requires_local_authorization_storage() {
        let owner = iroh::SecretKey::generate();
        let topic = crate::proto::TopicId::from_bytes([0x6a; 32]);
        let bootstrap = crate::authorization::AuthorizationBootstrap::sign(&owner, topic).unwrap();
        let invitation = ManagedRoomInvitation {
            version: 1,
            ticket: Ticket::new(topic, vec![]),
            bootstrap,
        }
        .encode()
        .unwrap();

        let error = accept_room_invitation(&invitation, None).unwrap_err();
        assert!(error.to_string().contains("SQLite storage unavailable"));
    }
}
