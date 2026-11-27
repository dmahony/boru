use std::time::{SystemTime, UNIX_EPOCH};

use crate::bridge::dto::{Availability, DirectoryResult, RoomCard};

const FRESHNESS_TTL_MS: u64 = 60_000;

/// Read-only boundary for a public directory feed. Implementations should return
/// `None` when there is no successfully fetched dataset to serve.
pub trait DirectorySource: Send + Sync {
    fn snapshot(&self) -> Option<(Vec<RoomCard>, u64)>;
    fn refresh_failed(&self) -> bool {
        false
    }
}

/// In-memory source adapter. The current Tauri runtime has no feed attached, so
/// its default instance is empty/offline; tests and future feed adapters can
/// supply cached public cards without coupling this layer to room storage.
pub struct CachedDirectorySource {
    rooms: Vec<RoomCard>,
    updated_at_ms: Option<u64>,
    refresh_failed: bool,
}

impl CachedDirectorySource {
    pub fn offline() -> Self {
        Self { rooms: Vec::new(), updated_at_ms: None, refresh_failed: false }
    }

    pub fn cached(rooms: Vec<RoomCard>, updated_at_ms: u64, refresh_failed: bool) -> Self {
        Self { rooms, updated_at_ms: Some(updated_at_ms), refresh_failed }
    }

    pub fn result(&self) -> DirectoryResult {
        let Some(updated_at_ms) = self.updated_at_ms else {
            return DirectoryResult { rooms: self.rooms.clone(), availability: Availability::Offline, updated_at_ms: None, total: self.rooms.len() as u32 };
        };
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
        let availability = if self.refresh_failed || now.saturating_sub(updated_at_ms) > FRESHNESS_TTL_MS {
            Availability::Stale
        } else {
            Availability::Available
        };
        DirectoryResult { rooms: self.rooms.clone(), availability, updated_at_ms: Some(updated_at_ms), total: self.rooms.len() as u32 }
    }
}

impl DirectorySource for CachedDirectorySource {
    fn snapshot(&self) -> Option<(Vec<RoomCard>, u64)> {
        self.updated_at_ms.map(|time| (self.rooms.clone(), time))
    }

    fn refresh_failed(&self) -> bool {
        self.refresh_failed
    }
}
