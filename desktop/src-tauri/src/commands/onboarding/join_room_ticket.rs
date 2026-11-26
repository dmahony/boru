/// Join a room using a ticket string supplied as camelCase `ticket` from JavaScript.
/// On success the response object property is camelCase `{ topicId }`.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JoinRoomTicketResponse {
    pub topic_id: String,
}

fn ticket_error(code: &'static str, message: &'static str) -> crate::ipc::error::CommandError {
    crate::ipc::error::CommandError::ticket(code, message)
}

fn validate_ticket_input(ticket: &str) -> Result<&str, crate::ipc::error::CommandError> {
    let ticket = ticket.trim();
    if ticket.is_empty() {
        return Err(ticket_error("empty_ticket", "Paste a ticket before joining a room."));
    }
    Ok(ticket)
}

#[tauri::command]
pub async fn join_room_ticket(
    state: tauri::State<'_, crate::AppState>,
    ticket: String,
) -> Result<JoinRoomTicketResponse, crate::ipc::error::CommandError> {
    let ticket = validate_ticket_input(&ticket)?.to_owned();

    let (topic, peers) = {
        let runtime_cell = state.runtime.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let guard = runtime_cell.lock().map_err(|_| crate::ipc::error::CommandError::internal())?;
            let runtime = guard.as_ref().ok_or_else(crate::ipc::error::CommandError::internal)?;
            let storage = runtime.storage();

            use boru_core::chat_core::protocol::{ManagedRoomInvitation, ManagedRoomInvitationV2, RoomInvitation, Ticket};
            let managed_v2 = if ticket.starts_with(ManagedRoomInvitationV2::PREFIX) {
                Some(ManagedRoomInvitationV2::parse(&ticket).map_err(|_| ticket_error("invalid_ticket", "This room ticket is invalid."))?)
            } else { None };
            let managed_v1 = if ticket.starts_with(ManagedRoomInvitation::PREFIX) {
                Some(ManagedRoomInvitation::parse(&ticket).map_err(|_| ticket_error("invalid_ticket", "This room ticket is invalid."))?)
            } else { None };
            let decoded = if let Some(inv) = managed_v2.as_ref() {
                inv.ticket.clone()
            } else if let Some(inv) = managed_v1.as_ref() {
                inv.ticket.clone()
            } else {
                match RoomInvitation::parse(&ticket).map_err(|_| ticket_error("invalid_ticket", "This room ticket is invalid."))? {
                    RoomInvitation::Stable(invite) => Ticket::with_discovery(invite.topic, Vec::new(), invite.discovery_secret),
                    RoomInvitation::Legacy(ticket) => ticket,
                }
            };

            if let Some(invitation) = managed_v2.as_ref() {
                storage.accept_room_authorization_invitation_v2(invitation)
                    .map_err(|_| ticket_error("ticket_not_authorized", "This invitation is not authorized for this identity."))?;
                match storage.load_room_authorization(&decoded.topic) {
                    Ok(Some(_)) => {},
                    _ => return Err(ticket_error("ticket_not_authorized", "This invitation is not authorized for this identity.")),
                }
            } else if let Some(invitation) = managed_v1.as_ref() {
                storage.accept_room_authorization_bootstrap(&decoded.topic, &invitation.bootstrap, invitation.bootstrap.owner)
                    .map_err(|_| ticket_error("ticket_not_authorized", "This invitation is not authorized for this identity."))?;
                match storage.load_room_authorization(&decoded.topic) {
                    Ok(Some(_)) => {},
                    _ => return Err(ticket_error("ticket_not_authorized", "This invitation is not authorized for this identity.")),
                }
            }
            if boru_core::discovery_topic::topic_kind(decoded.topic) == boru_core::discovery_topic::TopicKind::Discovery {
                return Err(ticket_error("invalid_ticket", "This room ticket is invalid."));
            }
            Ok((decoded.topic, decoded.peers.into_iter().map(|addr| addr.id).collect::<Vec<_>>()))
        }).await.map_err(|_| crate::ipc::error::CommandError::internal())??
    };

    let runtime_cell = state.runtime.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let guard = runtime_cell.lock().map_err(|_| crate::ipc::error::CommandError::internal())?;
        let runtime = guard.as_ref().ok_or_else(crate::ipc::error::CommandError::internal)?;
        tauri::async_runtime::block_on(runtime.join_room_with_peers(*topic.as_bytes(), peers))
            .map_err(|_| crate::ipc::error::CommandError::internal())
    }).await.map_err(|_| crate::ipc::error::CommandError::internal())??;

    Ok(JoinRoomTicketResponse { topic_id: topic.to_string() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_or_whitespace_ticket_is_rejected_before_runtime_access() {
        for value in ["", "  \n\t  "] {
            let error = validate_ticket_input(value).unwrap_err();
            assert_eq!(error.code, "empty_ticket");
            assert_eq!(error.message, "Paste a ticket before joining a room.");
        }
    }

    #[test]
    fn response_serializes_topic_id_in_camel_case() {
        let response = JoinRoomTicketResponse { topic_id: "topic".into() };
        assert_eq!(serde_json::to_value(response).unwrap(), serde_json::json!({"topicId": "topic"}));
    }
}
