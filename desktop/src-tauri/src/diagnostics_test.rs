//! Explicit opt-in IPC surface for local automated desktop tests.
//! This module is absent unless `diagnostics-test` is enabled.
use tauri::State;

use crate::AppState;

/// Authenticate a local test command using the ephemeral harness token.
fn authenticate(token: &str) -> Result<(), String> {
    let expected = std::env::var("BORU_TEST_DIAGNOSTICS_TOKEN").ok();
    authenticate_with(token, expected.as_deref())
}

fn authenticate_with(token: &str, expected: Option<&str>) -> Result<(), String> {
    let expected = expected.ok_or_else(|| "test diagnostics token is not configured".to_owned())?;
    if token.is_empty() || !constant_time_eq(token.as_bytes(), expected.as_bytes()) {
        return Err("unauthorized".to_owned());
    }
    Ok(())
}

/// Minimal authenticated smoke probe.
#[tauri::command]
pub(crate) fn test_diagnostics_ping(
    state: State<'_, AppState>,
    token: String,
) -> Result<&'static str, String> {
    authenticate(&token)?;
    let guard = state
        .runtime
        .lock()
        .map_err(|_| "runtime state lock poisoned".to_owned())?;
    if guard.is_none() {
        return Err("runtime unavailable".to_owned());
    }
    Ok("ok")
}

/// Read the normal runtime snapshot through an explicitly test-only IPC command.
/// No database or filesystem access is exposed by this command.
#[tauri::command]
pub(crate) async fn test_diagnostics_snapshot(
    state: State<'_, AppState>,
    token: String,
) -> Result<super::SnapshotResponse, String> {
    authenticate(&token)?;
    super::get_app_snapshot(state).await
}

const DEFAULT_REPLAY_PAGE_SIZE: u32 = 64;
const MAX_REPLAY_PAGE_SIZE: u32 = 256;

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ReplayCursor {
    epoch: String,
    revision: u64,
}

#[derive(serde::Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(crate) enum ReplayPage {
    Events {
        events: Vec<super::UiEventEnvelope>,
        #[serde(rename = "nextCursor")]
        next_cursor: ReplayCursor,
        #[serde(rename = "hasMore")]
        has_more: bool,
    },
    Resnapshot {
        #[serde(rename = "currentRevision")]
        current_revision: u64,
    },
}

fn replay_page_size(limit: Option<u32>) -> Result<usize, String> {
    let limit = limit.unwrap_or(DEFAULT_REPLAY_PAGE_SIZE);
    if !(1..=MAX_REPLAY_PAGE_SIZE).contains(&limit) {
        return Err(format!(
            "limit must be between 1 and {MAX_REPLAY_PAGE_SIZE}"
        ));
    }
    Ok(limit as usize)
}

fn bound_replay(replay: super::ReplayDto, cursor: super::CursorDto, limit: usize) -> ReplayPage {
    match replay {
        super::ReplayDto::Events { events } => {
            let has_more = events.len() > limit;
            let events: Vec<_> = events.into_iter().take(limit).collect();
            let next_cursor = events.last().map_or(
                ReplayCursor {
                    epoch: cursor.epoch,
                    revision: cursor.revision,
                },
                |event| ReplayCursor {
                    epoch: event.epoch.clone(),
                    revision: event.revision,
                },
            );
            ReplayPage::Events {
                events,
                next_cursor,
                has_more,
            }
        }
        super::ReplayDto::Resnapshot { current_revision } => {
            ReplayPage::Resnapshot { current_revision }
        }
    }
}

/// Authenticate and return a bounded page from the normal runtime event journal.
#[tauri::command]
pub(crate) async fn test_diagnostics_replay_ui_events(
    state: State<'_, AppState>,
    token: String,
    cursor: super::CursorDto,
    limit: Option<u32>,
) -> Result<ReplayPage, String> {
    authenticate(&token)?;
    let limit = replay_page_size(limit)?;
    let replay_cursor = super::CursorDto {
        epoch: cursor.epoch.clone(),
        revision: cursor.revision,
    };
    let replay = super::replay_ui_events(state, replay_cursor).await?;
    Ok(bound_replay(replay, cursor, limit))
}

#[cfg(test)]
mod tests {
    use super::{authenticate_with, bound_replay, constant_time_eq, replay_page_size, ReplayPage};

    #[test]
    fn token_comparison_rejects_empty_and_mismatched_values() {
        assert!(!constant_time_eq(b"", b"secret"));
        assert!(!constant_time_eq(b"wrong", b"secret"));
        assert!(constant_time_eq(b"secret", b"secret"));
    }

    #[test]
    fn authentication_rejects_missing_and_wrong_tokens() {
        assert_eq!(
            authenticate_with("secret", None).unwrap_err(),
            "test diagnostics token is not configured"
        );
        assert_eq!(
            authenticate_with("", Some("secret")).unwrap_err(),
            "unauthorized"
        );
        assert_eq!(
            authenticate_with("wrong", Some("secret")).unwrap_err(),
            "unauthorized"
        );
        assert!(authenticate_with("secret", Some("secret")).is_ok());
    }

    #[test]
    fn replay_page_size_is_bounded() {
        assert_eq!(replay_page_size(None).unwrap(), 64);
        assert_eq!(replay_page_size(Some(1)).unwrap(), 1);
        assert_eq!(replay_page_size(Some(256)).unwrap(), 256);
        assert!(replay_page_size(Some(0)).is_err());
        assert!(replay_page_size(Some(257)).is_err());
    }

    #[test]
    fn replay_page_advances_cursor_and_reports_remaining_events() {
        let cursor = super::super::CursorDto {
            epoch: "epoch-1".into(),
            revision: 0,
        };
        let events = (1..=3)
            .map(|revision| super::super::UiEventEnvelope {
                epoch: "epoch-1".into(),
                revision,
                event_id: format!("epoch-1:{revision}"),
            })
            .collect();
        let page = bound_replay(super::super::ReplayDto::Events { events }, cursor, 2);
        let ReplayPage::Events {
            events,
            next_cursor,
            has_more,
        } = page
        else {
            panic!("expected an events page");
        };
        assert_eq!(events.len(), 2);
        assert_eq!(next_cursor.epoch, "epoch-1");
        assert_eq!(next_cursor.revision, 2);
        assert!(has_more);
    }

    #[test]
    fn resnapshot_response_uses_camel_case_fields() {
        let page = bound_replay(
            super::super::ReplayDto::Resnapshot {
                current_revision: 9,
            },
            super::super::CursorDto {
                epoch: "epoch-1".into(),
                revision: 0,
            },
            2,
        );

        assert_eq!(
            serde_json::to_value(page).unwrap(),
            serde_json::json!({"kind": "resnapshot", "currentRevision": 9})
        );
    }
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    left.iter()
        .zip(right)
        .fold(0u8, |diff, (a, b)| diff | (a ^ b))
        == 0
}
