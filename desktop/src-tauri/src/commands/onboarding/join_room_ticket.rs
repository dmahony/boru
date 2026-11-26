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

fn map_ticket_join_error(error: boru_core::room_ticket_join::TicketJoinError) -> crate::ipc::error::CommandError {
    use boru_core::room_ticket_join::TicketJoinError;
    match error {
        TicketJoinError::Empty => ticket_error("empty_ticket", "Paste a ticket before joining a room."),
        TicketJoinError::Invalid => ticket_error("invalid_ticket", "This room ticket is invalid."),
        TicketJoinError::NotAuthorized => ticket_error("ticket_not_authorized", "This invitation is not authorized for this identity."),
        TicketJoinError::Internal => crate::ipc::error::CommandError::internal(),
    }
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

    let topic = {
        let runtime_cell = state.runtime.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let guard = runtime_cell.lock().map_err(|_| crate::ipc::error::CommandError::internal())?;
            let runtime = guard.as_ref().ok_or_else(crate::ipc::error::CommandError::internal)?;
            let plan = boru_core::room_ticket_join::plan_ticket_join(&ticket, Some(runtime.storage()))
                .map_err(map_ticket_join_error)?;
            let topic = plan.topic;
            let session = runtime.room_sender_session();
            tauri::async_runtime::block_on(boru_core::room_ticket_join::execute_ticket_join(&session, &plan))
                .map_err(map_ticket_join_error)?;
            Ok::<_, crate::ipc::error::CommandError>(topic)
        }).await.map_err(|_| crate::ipc::error::CommandError::internal())??
    };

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
    fn maps_empty_ticket_join_error() {
        assert_eq!(map_ticket_join_error(boru_core::room_ticket_join::TicketJoinError::Empty).code, "empty_ticket");
    }

    #[test]
    fn maps_invalid_ticket_join_error() {
        assert_eq!(map_ticket_join_error(boru_core::room_ticket_join::TicketJoinError::Invalid).code, "invalid_ticket");
    }

    #[test]
    fn maps_unauthorized_ticket_join_error() {
        assert_eq!(map_ticket_join_error(boru_core::room_ticket_join::TicketJoinError::NotAuthorized).code, "ticket_not_authorized");
    }

    #[test]
    fn maps_internal_ticket_join_error() {
        assert_eq!(map_ticket_join_error(boru_core::room_ticket_join::TicketJoinError::Internal).code, "internal");
    }

    #[test]
    fn response_serializes_topic_id_in_camel_case() {
        let response = JoinRoomTicketResponse { topic_id: "topic".into() };
        assert_eq!(serde_json::to_value(response).unwrap(), serde_json::json!({"topicId": "topic"}));
    }
}
