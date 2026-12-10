//! Explicit opt-in IPC surface for local automated desktop tests.
//! This module is absent unless `diagnostics-test` is enabled.
use tauri::State;

use crate::AppState;

/// Authenticate a local test command using the ephemeral harness token.
fn authenticate(token: &str) -> Result<(), String> {
    let expected = std::env::var("BORU_TEST_DIAGNOSTICS_TOKEN")
        .map_err(|_| "test diagnostics token is not configured".to_owned())?;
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
    let guard = state.runtime.lock().map_err(|_| "runtime state lock poisoned".to_owned())?;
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

#[cfg(test)]
mod tests {
    use super::{authenticate, constant_time_eq};

    #[test]
    fn token_comparison_rejects_empty_and_mismatched_values() {
        assert!(!constant_time_eq(b"", b"secret"));
        assert!(!constant_time_eq(b"wrong", b"secret"));
        assert!(constant_time_eq(b"secret", b"secret"));
    }

    #[test]
    fn authentication_rejects_missing_and_wrong_tokens() {
        std::env::remove_var("BORU_TEST_DIAGNOSTICS_TOKEN");
        assert_eq!(authenticate("secret").unwrap_err(), "test diagnostics token is not configured");
        std::env::set_var("BORU_TEST_DIAGNOSTICS_TOKEN", "secret");
        assert_eq!(authenticate("").unwrap_err(), "unauthorized");
        assert_eq!(authenticate("wrong").unwrap_err(), "unauthorized");
        assert!(authenticate("secret").is_ok());
        std::env::remove_var("BORU_TEST_DIAGNOSTICS_TOKEN");
    }
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    left.iter().zip(right).fold(0u8, |diff, (a, b)| diff | (a ^ b)) == 0
}
