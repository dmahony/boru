//! Pure discovery, connection, and presence projections for frontend adapters.
//!
//! This module models observations without performing networking, persistence,
//! identity validation, or frontend-specific policy.

use crate::diagnostics::DiscoverySource;

/// Projected connection state of a discovered peer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConnectionState {
    /// Peer has been observed, but no connection attempt is active.
    Discovered,
    /// A connection attempt is in progress.
    Connecting,
    /// A connection has been established.
    Connected,
    /// A previously active connection has ended.
    Disconnected,
}

/// Presence status reported by an observation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PresenceState {
    /// Peer is currently observed as present.
    Online,
    /// Peer is currently observed as absent.
    Offline,
}

/// An observed presence change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PresenceUpdate {
    /// The new presence state.
    pub state: PresenceState,
    /// Optional observation time in milliseconds since the Unix epoch.
    pub observed_at_ms: Option<u64>,
}

/// Input observation for the pure peer projection reducer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PeerObservation {
    /// Peer was discovered through the given mechanism.
    Discovered {
        /// Mechanism that reported the peer.
        source: DiscoverySource,
    },
    /// A connection attempt began.
    Connecting,
    /// A connection was established.
    Connected,
    /// A connection ended.
    Disconnected,
    /// Presence was updated independently of connection lifecycle.
    Presence(PresenceUpdate),
}

/// Current projected state for one peer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerProjection {
    /// Most recently observed discovery source, if any.
    pub discovery_source: Option<DiscoverySource>,
    /// Current connection lifecycle state.
    pub connection: ConnectionState,
    /// Most recently observed presence update, if any.
    pub presence: Option<PresenceUpdate>,
}

impl Default for PeerProjection {
    fn default() -> Self {
        Self {
            discovery_source: None,
            connection: ConnectionState::Discovered,
            presence: None,
        }
    }
}

/// A rejected state transition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidTransition {
    /// State before the attempted transition.
    pub from: ConnectionState,
    /// Requested next state.
    pub to: ConnectionState,
}

impl std::fmt::Display for InvalidTransition {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "invalid peer connection transition: {:?} -> {:?}",
            self.from, self.to
        )
    }
}

impl std::error::Error for InvalidTransition {}

impl PeerProjection {
    /// Apply one observation, rejecting invalid lifecycle transitions.
    pub fn apply(&mut self, observation: PeerObservation) -> Result<(), InvalidTransition> {
        match observation {
            PeerObservation::Discovered { source } => {
                self.discovery_source = Some(source);
                if self.connection == ConnectionState::Disconnected {
                    self.connection = ConnectionState::Discovered;
                }
                Ok(())
            }
            PeerObservation::Presence(update) => {
                self.presence = Some(update);
                Ok(())
            }
            PeerObservation::Connecting => self.transition(ConnectionState::Connecting),
            PeerObservation::Connected => self.transition(ConnectionState::Connected),
            PeerObservation::Disconnected => self.transition(ConnectionState::Disconnected),
        }
    }

    fn transition(&mut self, to: ConnectionState) -> Result<(), InvalidTransition> {
        let from = self.connection;
        let allowed = matches!(
            (from, to),
            (ConnectionState::Discovered, ConnectionState::Connecting)
                | (ConnectionState::Discovered, ConnectionState::Connected)
                | (ConnectionState::Connecting, ConnectionState::Connected)
                | (ConnectionState::Connecting, ConnectionState::Disconnected)
                | (ConnectionState::Connected, ConnectionState::Disconnected)
                | (ConnectionState::Disconnected, ConnectionState::Connecting)
                | (ConnectionState::Disconnected, ConnectionState::Connected)
        );
        if !allowed {
            return Err(InvalidTransition { from, to });
        }
        self.connection = to;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn projection(state: ConnectionState) -> PeerProjection {
        PeerProjection {
            connection: state,
            ..PeerProjection::default()
        }
    }

    #[test]
    fn accepts_each_supported_connection_transition() {
        let transitions = [
            (ConnectionState::Discovered, ConnectionState::Connecting),
            (ConnectionState::Discovered, ConnectionState::Connected),
            (ConnectionState::Connecting, ConnectionState::Connected),
            (ConnectionState::Connecting, ConnectionState::Disconnected),
            (ConnectionState::Connected, ConnectionState::Disconnected),
            (ConnectionState::Disconnected, ConnectionState::Connecting),
            (ConnectionState::Disconnected, ConnectionState::Connected),
        ];
        for (from, to) in transitions {
            let mut state = projection(from);
            let event = match to {
                ConnectionState::Connecting => PeerObservation::Connecting,
                ConnectionState::Connected => PeerObservation::Connected,
                ConnectionState::Disconnected => PeerObservation::Disconnected,
                ConnectionState::Discovered => {
                    unreachable!("no transition event targets Discovered")
                }
            };
            assert_eq!(state.apply(event), Ok(()), "{from:?} -> {to:?}");
            assert_eq!(state.connection, to);
        }
    }

    #[test]
    fn rejects_representative_invalid_transitions_without_mutation() {
        for (from, event, to) in [
            (
                ConnectionState::Discovered,
                PeerObservation::Disconnected,
                ConnectionState::Disconnected,
            ),
            (
                ConnectionState::Connected,
                PeerObservation::Connecting,
                ConnectionState::Connecting,
            ),
            (
                ConnectionState::Disconnected,
                PeerObservation::Disconnected,
                ConnectionState::Disconnected,
            ),
        ] {
            let mut state = projection(from);
            assert_eq!(state.apply(event), Err(InvalidTransition { from, to }));
            assert_eq!(state.connection, from);
        }
    }

    #[test]
    fn discovery_and_presence_observations_update_projection() {
        let mut state = PeerProjection::default();
        state
            .apply(PeerObservation::Discovered {
                source: DiscoverySource::Mdns,
            })
            .unwrap();
        assert_eq!(state.discovery_source, Some(DiscoverySource::Mdns));
        let presence = PresenceUpdate {
            state: PresenceState::Online,
            observed_at_ms: Some(42),
        };
        state.apply(PeerObservation::Presence(presence)).unwrap();
        assert_eq!(state.presence, Some(presence));
        assert_eq!(state.connection, ConnectionState::Discovered);
    }

    #[test]
    fn rediscovery_reopens_disconnected_peer() {
        let mut state = projection(ConnectionState::Disconnected);
        state
            .apply(PeerObservation::Discovered {
                source: DiscoverySource::Gossip,
            })
            .unwrap();
        assert_eq!(state.connection, ConnectionState::Discovered);
        assert_eq!(state.discovery_source, Some(DiscoverySource::Gossip));
    }
}
