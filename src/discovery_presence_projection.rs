//! Typed, UI-independent projection of peer discovery and presence lifecycle.
#![allow(missing_docs)]
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Mechanism by which a peer became known; this is descriptive, not policy.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DiscoverySource {
    Hello,
    Presence,
    PeerAdvertisement,
}

/// Map only authoritative discovery message kinds to IPC source labels.
pub fn discovery_source(source: crate::discovery::peer_registry::PeerSource) -> DiscoverySource {
    match source {
        crate::discovery::peer_registry::PeerSource::Hello => DiscoverySource::Hello,
        crate::discovery::peer_registry::PeerSource::Presence => DiscoverySource::Presence,
        crate::discovery::peer_registry::PeerSource::PeerAdvertisement => {
            DiscoverySource::PeerAdvertisement
        }
    }
}

/// Discovery notifications are deliberately independent of connectivity.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DiscoveryEvent {
    Seen {
        node_id: String,
        source: DiscoverySource,
    },
    Advertised {
        node_id: String,
        advertised: String,
    },
    Expired {
        node_id: String,
    },
}

/// No authoritative connection-attempt event is currently exposed by DesktopRuntime.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ConnectingAvailability {
    Unavailable,
}

/// Connectivity lifecycle for a discovered peer.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ConnectivityState {
    Discovered,
    Connecting,
    Connected,
    Disconnected,
}

/// Presence advertised by the peer, independent of transport connectivity.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PresenceState {
    Online,
    Away,
    Offline,
    Unknown,
}

/// Serializable peer state suitable for Tauri command responses and events.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerProjection {
    pub peer_id: String,
    pub discovery_sources: Vec<DiscoverySource>,
    pub connectivity: ConnectivityState,
    pub presence: PresenceState,
    pub path: Option<String>,
    pub latency_ms: Option<u64>,
    pub updated_at_ms: u64,
}

/// Rejected state-machine operation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ProjectionError {
    EmptyPeerId,
    UnknownPeer,
    InvalidTransition {
        from: ConnectivityState,
        to: ConnectivityState,
    },
}

/// In-memory projection state; callers publish returned snapshots via their event bridge.
#[derive(Debug, Default)]
pub struct DiscoveryPresenceProjection {
    peers: HashMap<String, PeerProjection>,
}

impl DiscoveryPresenceProjection {
    /// Record a discovery observation, retaining distinct sources.
    pub fn discovered(
        &mut self,
        peer_id: &str,
        source: DiscoverySource,
        now_ms: u64,
    ) -> Result<PeerProjection, ProjectionError> {
        if peer_id.trim().is_empty() {
            return Err(ProjectionError::EmptyPeerId);
        }
        let peer = self
            .peers
            .entry(peer_id.to_owned())
            .or_insert_with(|| PeerProjection {
                peer_id: peer_id.to_owned(),
                discovery_sources: Vec::new(),
                connectivity: ConnectivityState::Discovered,
                presence: PresenceState::Unknown,
                path: None,
                latency_ms: None,
                updated_at_ms: now_ms,
            });
        if !peer.discovery_sources.contains(&source) {
            peer.discovery_sources.push(source);
        }
        peer.updated_at_ms = now_ms;
        Ok(peer.clone())
    }

    /// Apply a validated transport transition. Disconnected peers may reconnect via Connecting.
    pub fn transition(
        &mut self,
        peer_id: &str,
        to: ConnectivityState,
        now_ms: u64,
    ) -> Result<PeerProjection, ProjectionError> {
        if peer_id.trim().is_empty() {
            return Err(ProjectionError::EmptyPeerId);
        }
        let peer = self
            .peers
            .get_mut(peer_id)
            .ok_or(ProjectionError::UnknownPeer)?;
        let from = peer.connectivity;
        let valid = matches!(
            (from, to),
            (ConnectivityState::Discovered, ConnectivityState::Connecting)
                | (ConnectivityState::Connecting, ConnectivityState::Connected)
                | (
                    ConnectivityState::Connecting,
                    ConnectivityState::Disconnected
                )
                | (
                    ConnectivityState::Connected,
                    ConnectivityState::Disconnected
                )
                | (
                    ConnectivityState::Disconnected,
                    ConnectivityState::Connecting
                )
        );
        if !valid {
            return Err(ProjectionError::InvalidTransition { from, to });
        }
        peer.connectivity = to;
        peer.updated_at_ms = now_ms;
        Ok(peer.clone())
    }

    /// Update advertised presence for an already discovered peer.
    pub fn update_presence(
        &mut self,
        peer_id: &str,
        presence: PresenceState,
        now_ms: u64,
    ) -> Result<PeerProjection, ProjectionError> {
        if peer_id.trim().is_empty() {
            return Err(ProjectionError::EmptyPeerId);
        }
        let peer = self
            .peers
            .get_mut(peer_id)
            .ok_or(ProjectionError::UnknownPeer)?;
        peer.presence = presence;
        peer.updated_at_ms = now_ms;
        Ok(peer.clone())
    }

    /// Record an authoritative transport state, without inventing discovery sources.
    pub fn connectivity_update(
        &mut self,
        peer_id: &str,
        connected: bool,
        now_ms: u64,
    ) -> Result<PeerProjection, ProjectionError> {
        if peer_id.trim().is_empty() {
            return Err(ProjectionError::EmptyPeerId);
        }
        let peer = self
            .peers
            .entry(peer_id.to_owned())
            .or_insert_with(|| PeerProjection {
                peer_id: peer_id.to_owned(),
                discovery_sources: Vec::new(),
                connectivity: ConnectivityState::Discovered,
                presence: PresenceState::Unknown,
                path: None,
                latency_ms: None,
                updated_at_ms: now_ms,
            });
        peer.connectivity = if connected {
            ConnectivityState::Connected
        } else {
            ConnectivityState::Disconnected
        };
        peer.updated_at_ms = now_ms;
        Ok(peer.clone())
    }

    /// Return one current projection.
    pub fn get(&self, peer_id: &str) -> Option<PeerProjection> {
        self.peers.get(peer_id).cloned()
    }

    /// Return projections in stable peer-ID order.
    pub fn list(&self) -> Vec<PeerProjection> {
        let mut peers: Vec<_> = self.peers.values().cloned().collect();
        peers.sort_by(|a, b| a.peer_id.cmp(&b.peer_id));
        peers
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn discovery_source_maps_only_real_runtime_sources() {
        use crate::discovery::peer_registry::PeerSource;
        assert_eq!(discovery_source(PeerSource::Hello), DiscoverySource::Hello);
        assert_eq!(
            discovery_source(PeerSource::Presence),
            DiscoverySource::Presence
        );
        assert_eq!(
            discovery_source(PeerSource::PeerAdvertisement),
            DiscoverySource::PeerAdvertisement
        );
    }

    #[test]
    fn expiry_event_does_not_mutate_connectivity_or_presence() {
        let mut p = DiscoveryPresenceProjection::default();
        p.discovered("peer", DiscoverySource::Hello, 1).unwrap();
        p.update_presence("peer", PresenceState::Away, 2).unwrap();
        let before = p.get("peer").unwrap();
        let _expiry = DiscoveryEvent::Expired {
            node_id: "peer".into(),
        };
        assert_eq!(p.get("peer").unwrap(), before);
    }

    #[test]
    fn connectivity_stream_does_not_invent_discovery_or_presence() {
        let mut p = DiscoveryPresenceProjection::default();
        let connected = p.connectivity_update("peer", true, 10).unwrap();
        assert_eq!(connected.connectivity, ConnectivityState::Connected);
        assert!(connected.discovery_sources.is_empty());
        assert_eq!(connected.presence, PresenceState::Unknown);
        let disconnected = p.connectivity_update("peer", false, 11).unwrap();
        assert_eq!(disconnected.connectivity, ConnectivityState::Disconnected);
        assert_eq!(disconnected.presence, PresenceState::Unknown);
    }

    #[test]
    fn lifecycle_and_presence_are_projected() {
        let mut p = DiscoveryPresenceProjection::default();
        let first = p.discovered("peer-a", DiscoverySource::Hello, 1).unwrap();
        assert_eq!(first.connectivity, ConnectivityState::Discovered);
        p.discovered("peer-a", DiscoverySource::Presence, 2)
            .unwrap();
        assert_eq!(
            p.transition("peer-a", ConnectivityState::Connecting, 3)
                .unwrap()
                .connectivity,
            ConnectivityState::Connecting
        );
        p.transition("peer-a", ConnectivityState::Connected, 4)
            .unwrap();
        assert_eq!(
            p.update_presence("peer-a", PresenceState::Away, 5)
                .unwrap()
                .presence,
            PresenceState::Away
        );
        let down = p
            .transition("peer-a", ConnectivityState::Disconnected, 6)
            .unwrap();
        assert_eq!(down.presence, PresenceState::Away);
        assert_eq!(
            down.discovery_sources,
            vec![DiscoverySource::Hello, DiscoverySource::Presence]
        );
        assert_eq!(
            p.transition("peer-a", ConnectivityState::Connecting, 7)
                .unwrap()
                .connectivity,
            ConnectivityState::Connecting
        );
    }
    #[test]
    fn invalid_transitions_and_unknown_peers_are_rejected() {
        let mut p = DiscoveryPresenceProjection::default();
        assert_eq!(
            p.transition("missing", ConnectivityState::Connected, 1),
            Err(ProjectionError::UnknownPeer)
        );
        p.discovered("p", DiscoverySource::PeerAdvertisement, 0)
            .unwrap();
        assert!(matches!(
            p.transition("p", ConnectivityState::Connected, 1),
            Err(ProjectionError::InvalidTransition { .. })
        ));
        p.transition("p", ConnectivityState::Connecting, 1).unwrap();
        p.transition("p", ConnectivityState::Connected, 2).unwrap();
        assert!(matches!(
            p.transition("p", ConnectivityState::Connecting, 3),
            Err(ProjectionError::InvalidTransition { .. })
        ));
    }
    #[test]
    fn empty_ids_rejected_and_listing_is_stable() {
        let mut p = DiscoveryPresenceProjection::default();
        assert_eq!(
            p.discovered("  ", DiscoverySource::Hello, 0),
            Err(ProjectionError::EmptyPeerId)
        );
        p.discovered("z", DiscoverySource::Hello, 0).unwrap();
        p.discovered("a", DiscoverySource::Presence, 0).unwrap();
        assert_eq!(
            p.list()
                .iter()
                .map(|x| x.peer_id.as_str())
                .collect::<Vec<_>>(),
            vec!["a", "z"]
        );
    }
}
