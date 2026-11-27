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

/// Filter and paginate one source snapshot using the BRT-041 contract.
pub fn search(source: &impl DirectorySource, query: &crate::bridge::dto::DirectoryQuery) -> DirectoryResult {
    let Some((mut rooms, updated_at_ms)) = source.snapshot() else {
        return DirectoryResult {
            rooms: Vec::new(),
            availability: Availability::Offline,
            updated_at_ms: None,
            total: 0,
        };
    };

    let name = query.name.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_lowercase);
    let topic = query.topic.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_lowercase);
    rooms.retain(|room| {
        name.as_ref().is_none_or(|filter| room.name.to_lowercase().contains(filter))
            && topic.as_ref().is_none_or(|filter| room.topic.as_deref().unwrap_or_default().to_lowercase().contains(filter))
    });
    rooms.sort_by(|a, b| a.room_id.cmp(&b.room_id));
    let total = rooms.len().min(u32::MAX as usize) as u32;
    let requested = query.limit.unwrap_or(50);
    let limit = if requested == 0 { 50 } else { requested.clamp(1, 100) } as usize;
    let offset = query.offset.unwrap_or(0) as usize;
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
    let availability = if source.refresh_failed() || now.saturating_sub(updated_at_ms) > FRESHNESS_TTL_MS {
        Availability::Stale
    } else {
        Availability::Available
    };

    DirectoryResult {
        rooms: rooms.into_iter().skip(offset).take(limit).collect(),
        availability,
        updated_at_ms: Some(updated_at_ms),
        total,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::dto::{DirectoryQuery, RoomCard};

    fn card(id: &str, name: &str, topic: Option<&str>) -> RoomCard {
        RoomCard { room_id: id.into(), name: name.into(), topic: topic.map(str::to_owned), member_count: Some(4) }
    }

    #[test]
    fn search_filters_before_pagination_and_serializes_contract_keys() {
        let source = CachedDirectorySource::cached(vec![
            card("c", "Jazz Radio", Some("live music")),
            card("a", "Jazz Club", Some("jazz")),
            card("b", "Jazz Archive", Some("history")),
        ], SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as u64, false);
        let result = search(&source, &DirectoryQuery { name: Some(" jazz ".into()), topic: Some("jazz".into()), limit: Some(1), offset: Some(0) });
        assert_eq!(result.availability, Availability::Available);
        assert_eq!(result.total, 1);
        assert_eq!(result.rooms[0].room_id, "a");
        assert_eq!(serde_json::to_value(&result).unwrap(), serde_json::json!({
            "rooms": [{"roomId":"a", "name":"Jazz Club", "topic":"jazz", "memberCount":4}],
            "availability":"available", "updatedAtMs":result.updated_at_ms, "total":1
        }));
    }

    #[test]
    fn search_paginates_deterministically_and_filters_by_topic() {
        let source = CachedDirectorySource::cached(vec![card("c", "Room C", Some("music")), card("a", "Room A", Some("music")), card("b", "Room B", Some("chat"))], 0, false);
        let result = search(&source, &DirectoryQuery { name: None, topic: Some("MUSIC".into()), limit: Some(1), offset: Some(1) });
        assert_eq!(result.availability, Availability::Stale);
        assert_eq!(result.total, 2);
        assert_eq!(result.rooms[0].room_id, "c");
    }

    #[test]
    fn search_distinguishes_offline_from_empty_available_and_failed_refresh_stale() {
        let offline = search(&CachedDirectorySource::offline(), &DirectoryQuery { name: None, topic: None, limit: None, offset: None });
        assert_eq!(offline.availability, Availability::Offline);
        assert_eq!(offline.updated_at_ms, None);
        assert_eq!(offline.total, 0);

        let fresh_empty = CachedDirectorySource::cached(Vec::new(), SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as u64, false);
        assert_eq!(search(&fresh_empty, &DirectoryQuery { name: None, topic: None, limit: None, offset: None }).availability, Availability::Available);

        let failed = CachedDirectorySource::cached(vec![card("a", "Room", None)], SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as u64, true);
        assert_eq!(search(&failed, &DirectoryQuery { name: None, topic: None, limit: None, offset: None }).availability, Availability::Stale);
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
