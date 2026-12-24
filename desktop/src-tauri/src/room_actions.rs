//! Typed room lifecycle and managed-room authorization IPC commands.
use serde::{Deserialize, Serialize};
use boru_core::authorization::{AuthorizationAction, AuthorizationEvent, AuthorizationState, Role};
use boru_core::TopicId;
use tauri::State;

use crate::{bridge::AppError, AppState};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JoinRoomRequest {
    pub ticket: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateRoomResponse {
    pub topic: [u8; 32],
    pub ticket: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JoinRoomResponse {
    pub topic: [u8; 32],
}

fn runtime_error(error: impl std::fmt::Display) -> AppError {
    AppError::Internal(boru_core::room_lifecycle::normalize_error(error).to_string())
}

#[tauri::command]
pub async fn create_room(state: State<'_, AppState>) -> Result<CreateRoomResponse, AppError> {
    let runtime = state.runtime.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let guard = runtime.lock().map_err(runtime_error)?;
        let runtime = guard.as_ref().ok_or_else(|| AppError::Internal("runtime unavailable".into()))?;
        let (topic, ticket) = tauri::async_runtime::block_on(boru_core::room_lifecycle::create_room_action(runtime)).map_err(runtime_error)?;
        Ok(CreateRoomResponse { topic: *topic.as_bytes(), ticket })
    }).await.map_err(runtime_error)?
}

#[tauri::command]
pub async fn join_room(state: State<'_, AppState>, request: JoinRoomRequest) -> Result<JoinRoomResponse, AppError> {
    let runtime = state.runtime.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let guard = runtime.lock().map_err(runtime_error)?;
        let runtime = guard.as_ref().ok_or_else(|| AppError::Internal("runtime unavailable".into()))?;
        // Admission policy and managed authorization are centralized in the core
        // invitation service. Never trust identity supplied by the IPC caller.
        let accepted = boru_core::invitation_acceptance::accept_room_invitation(
            &request.ticket,
            Some(runtime.storage().as_ref()),
        )
        .map_err(runtime_error)?;
        let peers = accepted.ticket.peers.iter().map(|peer| peer.id).collect();
        let joined = tauri::async_runtime::block_on(
            boru_core::room_lifecycle::join_room_action(runtime, &request.ticket, peers),
        )
        .map_err(runtime_error)?;
        Ok(JoinRoomResponse { topic: *joined.topic.as_bytes() })
    }).await.map_err(runtime_error)?
}

#[tauri::command]
pub async fn leave_room(state: State<'_, AppState>, topic: Vec<u8>) -> Result<(), AppError> {
    let topic: [u8; 32] = topic.try_into().map_err(|_| AppError::InvalidParam { field: "topic".into(), reason: "must contain exactly 32 bytes".into() })?;
    let runtime = state.runtime.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let guard = runtime.lock().map_err(runtime_error)?;
        let runtime = guard.as_ref().ok_or_else(|| AppError::Internal("runtime unavailable".into()))?;
        tauri::async_runtime::block_on(boru_core::room_lifecycle::leave_room_action(runtime, boru_core::TopicId::from_bytes(topic))).map_err(runtime_error)
    }).await.map_err(runtime_error)?
}


#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomMemberDto { pub public_key: String, pub role: Role, pub is_banned: bool }
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomMemberRequest { pub topic: Vec<u8> }
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomModerationRequest { pub topic: Vec<u8>, pub member: String }
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomRoleRequest { pub topic: Vec<u8>, pub member: String, pub role: Role }

fn member_key(value: &str) -> Result<iroh::PublicKey, AppError> {
    value.parse().map_err(|e| AppError::InvalidParam { field: "member".into(), reason: format!("invalid public key: {e}") })
}
fn auth_state(runtime: &boru_core::desktop_runtime::DesktopRuntime, topic: TopicId) -> Result<AuthorizationState, AppError> {
    runtime.storage().load_room_authorization(&topic).map_err(runtime_error)?
        .map(|(state, _)| state).ok_or_else(|| AppError::InvalidParam { field: "topic".into(), reason: "room has no managed authorization policy".into() })
}
fn apply_authorization_action(current: &mut AuthorizationState, actor: &iroh::SecretKey, target: iroh::PublicKey, action: AuthorizationAction) -> Result<AuthorizationEvent, AppError> {
    let event = AuthorizationEvent::sign(actor, current.group_id(), current.last_sequence().saturating_add(1), target, action).map_err(runtime_error)?;
    current.apply(&event).map_err(runtime_error)?;
    Ok(event)
}
fn make_auth_event(runtime: &boru_core::desktop_runtime::DesktopRuntime, topic: TopicId, member: iroh::PublicKey, action: AuthorizationAction) -> Result<(AuthorizationState, AuthorizationEvent), AppError> {
    let mut current = auth_state(runtime, topic)?;
    let event = apply_authorization_action(&mut current, &runtime.secret_key(), member, action)?;
    runtime.storage().save_room_authorization(&topic, &current, &event).map_err(runtime_error)?;
    Ok((current, event))
}
fn member_dtos(state: &AuthorizationState) -> Vec<RoomMemberDto> {
    state.members().iter().map(|(key, role)| RoomMemberDto { public_key: key.to_string(), role: *role, is_banned: state.is_banned(key) }).collect()
}
#[tauri::command]
pub async fn list_room_members(state: State<'_, AppState>, request: RoomMemberRequest) -> Result<Vec<RoomMemberDto>, AppError> {
    let topic: [u8;32] = request.topic.try_into().map_err(|_| AppError::InvalidParam { field:"topic".into(), reason:"must contain exactly 32 bytes".into() })?;
    let runtime = state.runtime.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let guard=runtime.lock().map_err(runtime_error)?; let runtime=guard.as_ref().ok_or_else(||AppError::Internal("runtime unavailable".into()))?;
        let state=auth_state(runtime, TopicId::from_bytes(topic))?;
        Ok(member_dtos(&state))
    }).await.map_err(runtime_error)?
}
async fn moderate(state: State<'_, AppState>, request: RoomModerationRequest, action: AuthorizationAction) -> Result<(), AppError> {
    let topic:[u8;32]=request.topic.try_into().map_err(|_|AppError::InvalidParam{field:"topic".into(),reason:"must contain exactly 32 bytes".into()})?;
    let target=member_key(&request.member)?; let runtime=state.runtime.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let guard=runtime.lock().map_err(runtime_error)?;
        let runtime=guard.as_ref().ok_or_else(||AppError::Internal("runtime unavailable".into()))?;
        let (_,event)=make_auth_event(runtime,TopicId::from_bytes(topic),target,action)?;
        let payload=postcard::to_stdvec(&event).map_err(runtime_error)?;
        let bytes=postcard::to_stdvec(&boru_core::chat_core::Message::RoomAuthorization { event: payload }).map_err(runtime_error)?;
        tauri::async_runtime::block_on(runtime.broadcast_room(topic,bytes)).map_err(runtime_error)
    }).await.map_err(runtime_error)?
}
#[tauri::command]
pub async fn ban_room_member(state: State<'_, AppState>, request: RoomModerationRequest) -> Result<(), AppError> { moderate(state,request,AuthorizationAction::Ban).await }
#[tauri::command]
pub async fn change_room_member_role(state: State<'_, AppState>, request: RoomRoleRequest) -> Result<(), AppError> { moderate(state,RoomModerationRequest{topic:request.topic,member:request.member},AuthorizationAction::ChangeRole{role:request.role}).await }
#[cfg(test)]
mod tests {
    use super::*;
    use boru_core::authorization::AuthorizationError;

    fn keys() -> (iroh::SecretKey, iroh::SecretKey) {
        (iroh::SecretKey::from_bytes(&[1; 32]), iroh::SecretKey::from_bytes(&[2; 32]))
    }

    #[test]
    fn list_room_members_dto_includes_banned_member_status() {
        let (owner, member) = keys();
        let topic = TopicId::from_bytes([7; 32]);
        let mut state = AuthorizationState::new(topic, owner.public());
        let event = AuthorizationEvent::sign(&owner, topic, 1, member.public(), AuthorizationAction::Admit { role: Role::Member }).unwrap();
        state.apply(&event).unwrap();
        let event = AuthorizationEvent::sign(&owner, topic, 2, member.public(), AuthorizationAction::Ban).unwrap();
        state.apply(&event).unwrap();

        let dtos = member_dtos(&state);
        assert_eq!(dtos.len(), 2);
        let dto = dtos.iter().find(|dto| dto.public_key == member.public().to_string()).unwrap();
        assert_eq!(dto.role, Role::Member);
        assert!(dto.is_banned);
    }

    #[test]
    fn unauthorized_ban_and_role_change_are_rejected() {
        let (owner, member) = keys();
        let moderator = iroh::SecretKey::from_bytes(&[3; 32]);
        let topic = TopicId::from_bytes([7; 32]);
        let mut state = AuthorizationState::new(topic, owner.public());
        let admit = AuthorizationEvent::sign(&owner, topic, 1, member.public(), AuthorizationAction::Admit { role: Role::Member }).unwrap();
        state.apply(&admit).unwrap();
        for action in [AuthorizationAction::Ban, AuthorizationAction::ChangeRole { role: Role::Moderator }] {
            let mut unchanged = state.clone();
            assert!(matches!(apply_authorization_action(&mut unchanged, &member, moderator.public(), action), Err(AppError::Internal(_))));
            assert_eq!(unchanged, state);
        }
    }

    #[test]
    fn owner_can_ban_and_change_member_role() {
        let (owner, member) = keys();
        let topic = TopicId::from_bytes([7; 32]);
        let mut state = AuthorizationState::new(topic, owner.public());
        let admit = AuthorizationEvent::sign(&owner, topic, 1, member.public(), AuthorizationAction::Admit { role: Role::Member }).unwrap();
        state.apply(&admit).unwrap();
        let promoted = apply_authorization_action(&mut state, &owner, member.public(), AuthorizationAction::ChangeRole { role: Role::Moderator }).unwrap();
        assert_eq!(state.role_of(&member.public()), Some(Role::Moderator));
        assert_eq!(promoted.sequence, 2);
        let banned = apply_authorization_action(&mut state, &owner, member.public(), AuthorizationAction::Ban).unwrap();
        assert!(state.is_banned(&member.public()));
        assert_eq!(banned.sequence, 3);
        assert!(matches!(state.apply(&banned), Err(AuthorizationError::Replay)));
    }
}
