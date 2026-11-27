use std::{collections::HashMap, sync::Mutex};

use boru_core::{
    diagnostics::DiscoverySource,
    peer_projection::{
        ConnectionState, PeerObservation, PeerProjection, PresenceState, PresenceUpdate,
    },
};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, State};

pub const EVENT: &str = "boru://peer-projection";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerRequest {
    pub peer_id: String,
    pub observation: PeerObservationDto,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum PeerObservationDto {
    Discovered {
        source: DiscoverySource,
    },
    Connecting,
    Connected,
    Disconnected,
    Presence {
        state: PresenceStateDto,
        observed_at_ms: Option<u64>,
    },
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PresenceStateDto {
    Online,
    Offline,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PeerProjectionDto {
    pub peer_id: String,
    pub discovery_source: Option<DiscoverySource>,
    pub connection: ConnectionStateDto,
    pub presence: Option<PresenceUpdateDto>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionStateDto {
    Discovered,
    Connecting,
    Connected,
    Disconnected,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PresenceUpdateDto {
    pub state: PresenceStateDto,
    pub observed_at_ms: Option<u64>,
}

#[derive(Default)]
pub struct ProjectionState(Mutex<HashMap<String, PeerProjection>>);

impl From<PeerObservationDto> for PeerObservation {
    fn from(value: PeerObservationDto) -> Self {
        match value {
            PeerObservationDto::Discovered { source } => Self::Discovered { source },
            PeerObservationDto::Connecting => Self::Connecting,
            PeerObservationDto::Connected => Self::Connected,
            PeerObservationDto::Disconnected => Self::Disconnected,
            PeerObservationDto::Presence {
                state,
                observed_at_ms,
            } => Self::Presence(PresenceUpdate {
                state: match state {
                    PresenceStateDto::Online => PresenceState::Online,
                    PresenceStateDto::Offline => PresenceState::Offline,
                },
                observed_at_ms,
            }),
        }
    }
}

impl From<(&str, &PeerProjection)> for PeerProjectionDto {
    fn from((peer_id, value): (&str, &PeerProjection)) -> Self {
        Self {
            peer_id: peer_id.to_owned(),
            discovery_source: value.discovery_source.clone(),
            connection: match value.connection {
                ConnectionState::Discovered => ConnectionStateDto::Discovered,
                ConnectionState::Connecting => ConnectionStateDto::Connecting,
                ConnectionState::Connected => ConnectionStateDto::Connected,
                ConnectionState::Disconnected => ConnectionStateDto::Disconnected,
            },
            presence: value.presence.map(|p| PresenceUpdateDto {
                state: match p.state {
                    PresenceState::Online => PresenceStateDto::Online,
                    PresenceState::Offline => PresenceStateDto::Offline,
                },
                observed_at_ms: p.observed_at_ms,
            }),
        }
    }
}

#[tauri::command]
pub fn observe_peer(
    app: AppHandle,
    state: State<'_, ProjectionState>,
    request: PeerRequest,
) -> Result<PeerProjectionDto, String> {
    apply_observation(&state, &request.peer_id, request.observation.into()).and_then(|projection| {
        let _ = app.emit(EVENT, &projection);
        Ok(projection)
    })
}

#[tauri::command]
pub fn get_peer_projection(
    state: State<'_, ProjectionState>,
    peer_id: String,
) -> Result<Option<PeerProjectionDto>, String> {
    let guard = state
        .0
        .lock()
        .map_err(|_| "peer projection lock poisoned".to_owned())?;
    Ok(guard.get(&peer_id).map(|p| (peer_id.as_str(), p).into()))
}

fn apply_observation(
    state: &ProjectionState,
    peer_id: &str,
    observation: PeerObservation,
) -> Result<PeerProjectionDto, String> {
    if peer_id.trim().is_empty() {
        return Err("peerId must not be empty".into());
    }
    let mut projections = state
        .0
        .lock()
        .map_err(|_| "peer projection lock poisoned".to_owned())?;
    let projection = projections.entry(peer_id.to_owned()).or_default();
    projection
        .apply(observation)
        .map_err(|error| error.to_string())?;
    Ok((peer_id, &*projection).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_and_event_contract_serialize_and_invalid_transition_is_rejected() {
        let request: PeerRequest = serde_json::from_value(
            serde_json::json!({"peerId":"peer-a","observation":{"kind":"connected"}}),
        )
        .unwrap();
        let state = ProjectionState::default();
        let projected =
            apply_observation(&state, &request.peer_id, request.observation.into()).unwrap();
        assert_eq!(
            serde_json::to_value(projected).unwrap()["connection"],
            "connected"
        );
        let invalid = apply_observation(&state, "peer-a", PeerObservation::Connecting).unwrap_err();
        assert!(invalid.contains("invalid peer connection transition"));
        let presence = PeerRequest {
            peer_id: "peer-b".into(),
            observation: PeerObservationDto::Presence {
                state: PresenceStateDto::Online,
                observed_at_ms: Some(7),
            },
        };
        let encoded = serde_json::to_value(presence).unwrap();
        assert_eq!(encoded["observation"]["kind"], "presence");
        assert_eq!(encoded["observation"]["observedAtMs"], 7);
    }
}
