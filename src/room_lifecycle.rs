//! Production room lifecycle facade shared by desktop frontends.
use anyhow::{anyhow, Result};
use serde::Serialize;
use crate::{
    chat_core::protocol::{ManagedRoomInvitation, Ticket},
    desktop_runtime::DesktopRuntime,
    proto::TopicId,
    room_ticket::decode_room_ticket,
};

/// Room invitation text produced by the protocol's managed-ticket encoder.
pub type RoomInvitationTicket = String;

/// Stable caller-facing error representation for room actions.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomActionError {
    /// Stable machine-readable category.
    pub code: &'static str,
    /// Human-readable diagnostic.
    pub message: String,
}
impl std::fmt::Display for RoomActionError { fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, "{}: {}", self.code, self.message) } }
impl std::error::Error for RoomActionError {}

/// Normalize backend errors to a stable caller-facing shape.
pub fn normalize_error(error: impl std::fmt::Display) -> RoomActionError {
    tracing::warn!("room action failed: {error}");
    RoomActionError { code: "room_action_failed", message: error.to_string() }
}


/// A successfully subscribed room.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JoinedRoom { /// Gossip topic.
    pub topic: TopicId,
}

/// Create, persist and mint a managed room invitation.
pub async fn create_room(runtime: &DesktopRuntime) -> Result<(TopicId, RoomInvitationTicket)> {
    let topic = TopicId::from_bytes(rand::random());
    let owner = runtime.secret_key();
    let bootstrap = crate::authorization::AuthorizationBootstrap::sign(&owner, topic)
        .map_err(|e| anyhow!("sign room authorization root: {e}"))?;
    let state = crate::authorization::AuthorizationState::new(topic, owner.public());
    runtime.storage().initialize_room_authorization_root(&topic, &bootstrap, &state)?;
    runtime.storage().add_room_membership(&topic)?;
    let ticket = ManagedRoomInvitation { version: 1, ticket: Ticket::new(topic, vec![]), bootstrap }.encode()?;
    Ok((topic, ticket))
}

/// Decode a ticket and subscribe before returning, seeding its endpoint peers.
pub async fn join_by_ticket(runtime: &DesktopRuntime, ticket: &str, peers: Vec<iroh::EndpointId>) -> Result<JoinedRoom> {
    let decoded = decode_room_ticket(ticket).map_err(|e| anyhow!("invalid room ticket: {e:?}"))?;
    let topic = TopicId::from_bytes(decoded.topic);
    runtime.join_room_with_peers(decoded.topic, peers).await?;
    runtime.storage().add_room_membership(&topic)?;
    Ok(JoinedRoom { topic })
}

/// Leave the room and remove its local membership record.
pub async fn leave_room(runtime: &DesktopRuntime, topic: TopicId) -> Result<()> {
    runtime.room_sender_session().leave(topic).await;
    runtime.storage().remove_room_membership(&topic)?;
    Ok(())
}

/// Typed createRoom action.
pub async fn create_room_action(runtime: &DesktopRuntime) -> Result<(TopicId, RoomInvitationTicket), RoomActionError> { create_room(runtime).await.map_err(normalize_error) }
/// Typed joinRoom action.
pub async fn join_room_action(runtime: &DesktopRuntime, ticket: &str, peers: Vec<iroh::EndpointId>) -> Result<JoinedRoom, RoomActionError> { join_by_ticket(runtime, ticket, peers).await.map_err(normalize_error) }
/// Typed leaveRoom action.
pub async fn leave_room_action(runtime: &DesktopRuntime, topic: TopicId) -> Result<(), RoomActionError> { leave_room(runtime, topic).await.map_err(normalize_error) }

fn apply_moderation(runtime: &DesktopRuntime, topic: TopicId, target: iroh::PublicKey, action: crate::authorization::AuthorizationAction) -> Result<(), RoomActionError> {
    let result = (|| -> Result<()> {
        let storage = runtime.storage();
        let (mut state, _) = storage.load_room_authorization(&topic)?.ok_or_else(|| anyhow!("room authorization state unavailable"))?;
        let event = crate::authorization::AuthorizationEvent::sign(&runtime.secret_key(), topic, state.last_sequence().saturating_add(1), target, action)?;
        state.apply(&event)?;
        storage.save_room_authorization(&topic, &state, &event)?;
        Ok(())
    })();
    result.map_err(normalize_error)
}

/// Typed kickMember action; records the signed membership revocation.
pub fn kick_member(runtime: &DesktopRuntime, topic: TopicId, member: iroh::PublicKey) -> Result<(), RoomActionError> { apply_moderation(runtime, topic, member, crate::authorization::AuthorizationAction::Ban) }
/// Typed banMember action.
pub fn ban_member(runtime: &DesktopRuntime, topic: TopicId, member: iroh::PublicKey) -> Result<(), RoomActionError> { apply_moderation(runtime, topic, member, crate::authorization::AuthorizationAction::Ban) }
/// Typed changeMemberRole action.
pub fn change_member_role(runtime: &DesktopRuntime, topic: TopicId, member: iroh::PublicKey, role: crate::authorization::Role) -> Result<(), RoomActionError> { apply_moderation(runtime, topic, member, crate::authorization::AuthorizationAction::ChangeRole { role }) }

/// Caller-facing room member projection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomMember {
    /// Member identity.
    pub peer: iroh::PublicKey,
    /// Current authorization role.
    pub role: crate::authorization::Role,
}
/// Typed listMembers action.
pub fn list_members(runtime: &DesktopRuntime, topic: TopicId) -> Result<Vec<RoomMember>, RoomActionError> {
    let (state, _) = runtime.storage().load_room_authorization(&topic).map_err(normalize_error)?
        .ok_or_else(|| RoomActionError { code: "room_not_managed", message: "Room membership data is unavailable.".into() })?;
    Ok(state.members().iter().map(|(peer, role)| RoomMember { peer: *peer, role: *role }).collect())
}

/// Query the current public-room directory snapshot.
pub fn directory_query(directory: &crate::room_directory::RoomDirectory) -> Vec<crate::room_directory::DirectoryEntry> {
    directory.snapshot()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat_core::protocol::ManagedRoomInvitation;

    #[test]
    fn managed_ticket_is_decoded_by_join_path_decoder() {
        let secret = iroh::SecretKey::generate();
        let topic = TopicId::from_bytes([0x42; 32]);
        let bootstrap = crate::authorization::AuthorizationBootstrap::sign(&secret, topic).unwrap();
        let ticket = ManagedRoomInvitation { version: 1, ticket: Ticket::new(topic, vec![]), bootstrap }.encode().unwrap();
        let decoded = decode_room_ticket(&ticket).unwrap();
        assert_eq!(decoded.topic, [0x42; 32]);
        assert_eq!(decoded.kind, crate::room_ticket::RoomTicketKind::ManagedV1);
    }
}
