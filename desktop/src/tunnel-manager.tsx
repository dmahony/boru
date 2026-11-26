import * as React from "react";
import { invoke } from "@tauri-apps/api/core";
import type { TunnelDto } from "./contract";
import { CreateShareTunnelDialog } from "./dialogs";

const errorMessages: Record<string, string> = {
  no_identity: "Create or select a profile before managing tunnels.",
  runtime_unavailable: "The tunnel service is unavailable. Try again shortly.",
  invalid_tunnel_id: "This tunnel could not be identified. Refresh the list and try again.",
  tunnel_unavailable: "This tunnel is no longer available. Refresh the list.",
  untrusted_peer: "This contact is no longer trusted. Choose a trusted contact and try again.",
};
function readableError(error: unknown): string {
  const code = typeof error === "string" ? error : "";
  return errorMessages[code] ?? "Tunnel management failed. Check your connection and try again.";
}
function shortPeer(peer: string): string { return peer.length > 16 ? `${peer.slice(0, 8)}…${peer.slice(-6)}` : peer; }
function expiry(value: number): string { return new Date(value).toLocaleString(); }

export function TunnelManager() {
  const [tunnels, setTunnels] = React.useState<TunnelDto[]>([]);
  const [loading, setLoading] = React.useState(true);
  const [error, setError] = React.useState("");
  const [busyId, setBusyId] = React.useState<string | null>(null);
  const [shareOpen, setShareOpen] = React.useState(false);

  const refresh = React.useCallback(async () => {
    setLoading(true); setError("");
    try { setTunnels(await invoke<TunnelDto[]>("tunnel_list")); }
    catch (cause) { setError(readableError(cause)); }
    finally { setLoading(false); }
  }, []);
  React.useEffect(() => { void refresh(); }, [refresh]);

  async function revoke(tunnel: TunnelDto) {
    if (busyId) return;
    setBusyId(tunnel.id); setError("");
    try {
      await invoke("revoke_tunnel", { tunnelId: tunnel.id });
      await refresh();
    } catch (cause) { setError(readableError(cause)); }
    finally { setBusyId(null); }
  }

  return <section className="tunnel-manager" aria-labelledby="tunnel-manager-heading">
    <header className="tunnel-manager-header"><div><h2 id="tunnel-manager-heading">Shared tunnels</h2><p>Manage tunnels you have shared with trusted contacts.</p></div>
      <button type="button" onClick={() => setShareOpen(true)}>Share a tunnel</button>
    </header>
    {loading ? <p role="status">Loading shared tunnels…</p> : error ? <div><p role="alert">{error}</p><button type="button" onClick={() => void refresh()}>Try again</button></div> : tunnels.length === 0 ? <div className="empty" role="status"><p>No shared tunnels yet. Share a local service with a trusted contact to get started.</p><button type="button" onClick={() => setShareOpen(true)}>Share a tunnel</button></div> :
      <div className="tunnel-list" role="list" aria-label="Shared tunnels">{tunnels.map(tunnel => <article className="tunnel-row" role="listitem" key={tunnel.id}>
        <div><strong>{tunnel.target}</strong><span>Status: {tunnel.status}</span></div>
        <div><span>Allowed peer: <span title={tunnel.allowedPeer}>{shortPeer(tunnel.allowedPeer)}</span></span><span>Expires: {expiry(tunnel.expiresAtMs)}</span><span>Active connections: {tunnel.activeConnections}</span></div>
        {tunnel.status === "revoked" ? <span>Revoked</span> : <button type="button" aria-label={`Revoke tunnel to ${tunnel.target}`} disabled={busyId !== null} onClick={() => void revoke(tunnel)}>{busyId === tunnel.id ? "Revoking…" : "Revoke"}</button>}
      </article>)}</div>}
    <CreateShareTunnelDialog open={shareOpen} onOpenChange={open => { setShareOpen(open); if (!open) void refresh(); }} />
  </section>;
}
