# Network status display and privacy policy

The Iced home status card may show the world map artwork as a backdrop and aggregate counts derived from `NetworkMapState` and current connection diagnostics. It must not plot individual peer coordinates or disclose peer identifiers in the map. IP-derived home addresses and city/location text are also suppressed in the dashboard. `NetworkMapState` online counts reflect authorized, non-stale presence records; coordinate points are a subset and are not the source for online counts.

The dashboard does not infer per-peer location freshness from aggregate map state. Show per-peer stale/offline location status only if the source exposes an authoritative timestamp/state; otherwise state that per-peer freshness is not tracked. A zero online count is explicitly presented as offline, not as a location-sharing diagnosis.

Relay URL/state, direct versus relayed transport counts, neighbor count, discovery state, and mesh health may be displayed from existing diagnostics. NAT type is not currently authoritative in the diagnostics and must be labeled unavailable/not reported, never inferred from direct or relayed paths. Do not change networking, crypto, identity, or stored user data to render this dashboard.
