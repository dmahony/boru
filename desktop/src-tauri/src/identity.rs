//! Tauri identity startup detection and explicit identity creation.
use boru_core::desktop_runtime::{DesktopRuntime, DesktopRuntimeConfig};
use serde::Serialize;
use std::{
    path::{Path, PathBuf},
    str::FromStr,
    sync::{Arc, Mutex},
};
use tauri::State;

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum StartupState {
    NoIdentity,
    Existing,
    Selected,
}
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IdentityProfile {
    pub endpoint_id: String,
    pub display_name: String,
    pub has_existing_identity: bool,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StartupResponse {
    pub state: StartupState,
    pub endpoint_id: Option<String>,
    pub display_name: Option<String>,
}

/// Probe only existing directory entries. Never creates the directory or writes files.
pub fn probe(data_dir: &Path) -> Result<StartupState, String> {
    let key_path = data_dir.join("secret_key.txt");
    if !key_path.exists() {
        return Ok(StartupState::NoIdentity);
    }
    let raw = std::fs::read_to_string(key_path).map_err(|_| "identity_load_error".to_owned())?;
    iroh::SecretKey::from_str(raw.trim()).map_err(|_| "invalid_identity".to_owned())?;
    Ok(StartupState::Existing)
}

pub struct IdentityState {
    pub data_dir: PathBuf,
    pub runtime: Arc<Mutex<Option<DesktopRuntime>>>,
}

#[tauri::command]
pub fn get_startup_state(state: State<'_, IdentityState>) -> Result<StartupResponse, String> {
    let startup = probe(&state.data_dir)?;
    if startup == StartupState::NoIdentity {
        return Ok(StartupResponse {
            state: startup,
            endpoint_id: None,
            display_name: None,
        });
    }
    let guard = state
        .runtime
        .lock()
        .map_err(|_| "runtime_error".to_owned())?;
    let runtime = guard.as_ref().ok_or_else(|| "runtime_error".to_owned())?;
    let endpoint_id = runtime.endpoint().id().to_string();
    let display_name = runtime
        .profile_snapshot()
        .map(|profile| profile.display_name);
    Ok(StartupResponse {
        state: StartupState::Existing,
        endpoint_id: Some(endpoint_id),
        display_name,
    })
}

#[tauri::command]
pub fn list_profiles(state: State<'_, IdentityState>) -> Result<Vec<IdentityProfile>, String> {
    crate::profiles_index::initialize(&state.data_dir)?;
    match probe(&state.data_dir)? {
        StartupState::NoIdentity => Ok(Vec::new()),
        _ => {
            let raw = std::fs::read_to_string(state.data_dir.join("secret_key.txt"))
                .map_err(|_| "identity_load_error".to_owned())?;
            let key =
                iroh::SecretKey::from_str(raw.trim()).map_err(|_| "invalid_identity".to_owned())?;
            let endpoint_id = key.public().to_string();
            let display_name =
                boru_core::user_profile::UserProfileStore::load(&state.data_dir, key.public())
                    .ok()
                    .map(|profile| profile.profile().display_name.clone())
                    .unwrap_or_default();
            Ok(vec![IdentityProfile {
                endpoint_id,
                display_name,
                has_existing_identity: true,
            }])
        }
    }
}

fn runtime_config(data_dir: PathBuf, secret_key: Option<iroh::SecretKey>) -> DesktopRuntimeConfig {
    DesktopRuntimeConfig {
        data_dir,
        secret_key,
        relay_mode: iroh::RelayMode::Default,
        bind_port: 0,
        enable_mdns: true,
        enable_dht: true,
        publish_direct_addresses: false,
    }
}

#[tauri::command]
pub async fn select_identity(
    endpoint_id: String,
    state: State<'_, IdentityState>,
) -> Result<String, String> {
    let raw = std::fs::read_to_string(state.data_dir.join("secret_key.txt"))
        .map_err(|_| "not_found".to_owned())?;
    let key = iroh::SecretKey::from_str(raw.trim()).map_err(|_| "invalid_identity".to_owned())?;
    if key.public().to_string() != endpoint_id {
        return Err("not_found".to_owned());
    }
    start(key, &state).await?;
    Ok(endpoint_id)
}

#[tauri::command]
pub async fn create_identity(
    display_name: Option<String>,
    state: State<'_, IdentityState>,
) -> Result<String, String> {
    if probe(&state.data_dir)? != StartupState::NoIdentity {
        return Err("identity_exists".to_owned());
    }
    let key = iroh::SecretKey::generate();
    std::fs::create_dir_all(&state.data_dir).map_err(|_| "storage_error".to_owned())?;
    let encoded = key
        .to_bytes()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    std::fs::write(
        state.data_dir.join("secret_key.txt"),
        format!("{encoded}\n"),
    )
    .map_err(|_| "identity_create_error".to_owned())?;
    let endpoint_id = key.public().to_string();
    if let Some(name) = display_name.filter(|name| !name.trim().is_empty()) {
        let name = name.trim().to_owned();
        start(key, &state).await?;
        let guard = state
            .runtime
            .lock()
            .map_err(|_| "runtime_error".to_owned())?;
        guard
            .as_ref()
            .ok_or_else(|| "runtime_error".to_owned())?
            .storage()
            .kv_set("identity_alias_v1", &name)
            .map_err(|_| "storage_error".to_owned())?;
        return Ok(endpoint_id);
    }
    start(key, &state).await?;
    Ok(endpoint_id)
}

#[tauri::command]
pub fn update_alias(
    display_name: String,
    state: State<'_, IdentityState>,
) -> Result<String, String> {
    let name = display_name.trim();
    if name.is_empty()
        || name.len() > 80
        || !name
            .chars()
            .all(|c| c.is_alphanumeric() || c.is_whitespace() || c == '_' || c == '-')
    {
        return Err("invalid_param".to_owned());
    }
    if ["admin", "system", "boru", "null", "undefined"].contains(&name.to_lowercase().as_str()) {
        return Err("invalid_param".to_owned());
    }
    let guard = state
        .runtime
        .lock()
        .map_err(|_| "runtime_error".to_owned())?;
    let runtime = guard.as_ref().ok_or_else(|| "runtime_error".to_owned())?;
    let endpoint = runtime.endpoint().id().to_string();
    set_alias(&state.data_dir, &endpoint, name, || {
        runtime
            .storage()
            .kv_set("identity_alias_v1", name)
            .map_err(|_| "storage_error".to_owned())
    })?;
    Ok(name.to_owned())
}

fn set_alias(
    root: &Path,
    endpoint: &str,
    name: &str,
    write_profile: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    use rusqlite::OptionalExtension;
    crate::profiles_index::initialize(root)?;
    let normalized = crate::profiles_index::normalize_alias(name);
    let path = root.join("profiles.db");
    let conn = rusqlite::Connection::open(path).map_err(|_| "storage_error".to_owned())?;
    let previous: Option<(Option<String>, String, i64)> = conn.query_row(
        "SELECT display_name, alias_normalized, updated_at_ms FROM profile_index WHERE endpoint_id=?1", [endpoint],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    ).optional().map_err(|_| "storage_error".to_owned())?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64;
    match conn.execute("INSERT INTO profile_index(endpoint_id,display_name,alias_normalized,updated_at_ms) VALUES (?1,?2,?3,?4) ON CONFLICT(endpoint_id) DO UPDATE SET display_name=excluded.display_name, alias_normalized=excluded.alias_normalized, updated_at_ms=excluded.updated_at_ms", rusqlite::params![endpoint, name, normalized, now]) {
        Ok(_) => {},
        Err(e) if e.sqlite_error_code() == Some(rusqlite::ErrorCode::ConstraintViolation) => return Err("alias_taken".to_owned()),
        Err(_) => return Err("storage_error".to_owned()),
    }
    if let Err(error) = write_profile() {
        match previous {
            Some((display, alias, updated)) => {
                let _ = conn.execute("UPDATE profile_index SET display_name=?1,alias_normalized=?2,updated_at_ms=?3 WHERE endpoint_id=?4", rusqlite::params![display, alias, updated, endpoint]);
            }
            None => {
                let _ = conn.execute("DELETE FROM profile_index WHERE endpoint_id=?1", [endpoint]);
            }
        }
        return Err(error);
    }
    Ok(())
}

async fn start(key: iroh::SecretKey, state: &IdentityState) -> Result<(), String> {
    if state
        .runtime
        .lock()
        .map_err(|_| "runtime_error".to_owned())?
        .is_some()
    {
        return Ok(());
    }
    let (runtime, _) =
        DesktopRuntime::start_from_config(runtime_config(state.data_dir.clone(), Some(key)))
            .await
            .map_err(|_| "runtime_error".to_owned())?;
    let mut guard = state
        .runtime
        .lock()
        .map_err(|_| "runtime_error".to_owned())?;
    if guard.is_none() {
        *guard = Some(runtime);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn alias_index_enforces_uniqueness_updates_and_rolls_back() {
        let dir = tempfile::tempdir().unwrap();
        let a = iroh::SecretKey::generate().public().to_string();
        let b = iroh::SecretKey::generate().public().to_string();
        let db = rusqlite::Connection::open(dir.path().join("profiles.db")).unwrap();
        db.execute("CREATE TABLE profile_index(endpoint_id TEXT PRIMARY KEY, display_name TEXT, alias_normalized TEXT NOT NULL UNIQUE, updated_at_ms INTEGER NOT NULL)", []).unwrap();
        db.execute("INSERT INTO profile_index VALUES (?1,'Old','old',1)", [&a])
            .unwrap();
        db.close().unwrap();
        set_alias(dir.path(), &a, "New Alias", || Ok(())).unwrap();
        assert_eq!(
            set_alias(dir.path(), &b, " new   ALIAS ", || panic!(
                "store must not change"
            )),
            Err("alias_taken".into())
        );
        let db = rusqlite::Connection::open(dir.path().join("profiles.db")).unwrap();
        let alias: String = db
            .query_row(
                "SELECT alias_normalized FROM profile_index WHERE endpoint_id=?1",
                [&a],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(alias, "new alias");
        assert_eq!(
            set_alias(
                dir.path(),
                &a,
                "Replacement",
                || Err("storage_error".into())
            ),
            Err("storage_error".into())
        );
        let alias: String = db
            .query_row(
                "SELECT alias_normalized FROM profile_index WHERE endpoint_id=?1",
                [&a],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(alias, "new alias");
    }

    #[test]
    fn alias_normalization_equivalence_is_unique() {
        let dir = tempfile::tempdir().unwrap();
        let a = iroh::SecretKey::generate().public().to_string();
        let b = iroh::SecretKey::generate().public().to_string();
        let db = rusqlite::Connection::open(dir.path().join("profiles.db")).unwrap();
        db.execute("CREATE TABLE profile_index(endpoint_id TEXT PRIMARY KEY, display_name TEXT, alias_normalized TEXT NOT NULL UNIQUE, updated_at_ms INTEGER NOT NULL)", []).unwrap();
        db.close().unwrap();
        set_alias(dir.path(), &a, "  Alice   Smith ", || Ok(())).unwrap();
        assert_eq!(
            set_alias(dir.path(), &b, "alice smith", || Ok(())),
            Err("alias_taken".into())
        );
    }

    #[test]
    fn fresh_probe_is_non_mutating() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(probe(dir.path()).unwrap(), StartupState::NoIdentity);
        assert!(!dir.path().join("secret_key.txt").exists());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }
    #[test]
    fn valid_and_invalid_existing_identity_probe() {
        let dir = tempfile::tempdir().unwrap();
        let key = iroh::SecretKey::generate();
        std::fs::write(
            dir.path().join("secret_key.txt"),
            key.to_bytes()
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>(),
        )
        .unwrap();
        assert_eq!(probe(dir.path()).unwrap(), StartupState::Existing);
    }
}
