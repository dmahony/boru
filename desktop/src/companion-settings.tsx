import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

type Invitation = { invitation: string; expiresAtMs: number };
type Claim = { invitationId: string; deviceKey: string; deviceName: string; comparisonCode: string; status: string };
type Device = { registrationId: string; deviceId: string; grantRevision: number; revoked: boolean };

export function CompanionSettings() {
  const [invite, setInvite] = useState<Invitation | null>(null);
  const [claims, setClaims] = useState<Claim[]>([]);
  const [devices, setDevices] = useState<Device[]>([]);
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState("");
  const [error, setError] = useState("");

  const refresh = useCallback(async () => {
    try {
      const [nextClaims, nextDevices] = await Promise.all([
        invoke<Claim[]>("companion_list_claims"),
        invoke<Device[]>("list_companion_devices"),
      ]);
      if (!Array.isArray(nextClaims) || !Array.isArray(nextDevices)) throw new Error("Companion status returned an invalid response");
      setClaims(nextClaims);
      setDevices(nextDevices.filter((device: Device) => !device.revoked));
      setError("");
    } catch (cause) { setError(String(cause)); }
    finally { setLoading(false); }
  }, []);
  useEffect(() => { void refresh(); }, [refresh]);

  async function createInvite() {
    setBusy("invite"); setError("");
    try {
      const result = await invoke<Invitation>("create_companion_invitation", { request: { routingHints: [] } });
      setInvite(result);
      await refresh();
    } catch (cause) { setError(String(cause)); }
    finally { setBusy(""); }
  }
  async function decide(claim: Claim, approved: boolean) {
    setBusy(claim.invitationId); setError("");
    try {
      await invoke(approved ? "approve_companion_claim" : "deny_companion_claim", { request: { invitationId: claim.invitationId } });
      await refresh();
    } catch (cause) { setError(String(cause)); }
    finally { setBusy(""); }
  }
  async function revoke(device: Device) {
    setBusy(device.registrationId); setError("");
    try {
      await invoke("revoke_companion_device", { registrationId: device.registrationId });
      await refresh();
    } catch (cause) { setError(String(cause)); }
    finally { setBusy(""); }
  }

  return <section aria-label="Companion devices" className="companion-settings">
    <h2>Companion devices</h2>
    <section aria-label="Invite a device">
      <h3>Pair a device</h3>
      <button disabled={busy === "invite"} onClick={() => void createInvite()}>{busy === "invite" ? "Creating invite…" : "Create pairing invite"}</button>
      {invite ? <><p>Scan or copy this pairing payload:</p><textarea aria-label="Pairing invitation" readOnly value={invite.invitation} /><p>Expires {new Date(invite.expiresAtMs).toLocaleString()}</p><button onClick={() => void navigator.clipboard?.writeText(invite.invitation).catch(cause => setError(String(cause)))}>Copy invitation</button></> : <p className="empty">No active invitation.</p>}
    </section>
    <section aria-label="Device claims">
      <h3>Pairing requests</h3>
      {loading ? <p role="status">Loading pairing requests…</p> : claims.length === 0 ? <p className="empty">No pairing requests.</p> : claims.map(claim => <article key={claim.invitationId}>
        <strong>{claim.deviceName || claim.deviceKey}</strong><p>Comparison code: <code>{claim.comparisonCode}</code></p><p>Status: {claim.status}</p>
        {claim.status === "pending" && <><button disabled={busy === claim.invitationId} onClick={() => void decide(claim, true)}>Approve</button><button disabled={busy === claim.invitationId} onClick={() => void decide(claim, false)}>Deny</button></>}
      </article>)}
    </section>
    <section aria-label="Linked devices">
      <h3>Linked devices</h3>
      {loading ? <p role="status">Loading linked devices…</p> : devices.length === 0 ? <p className="empty">No linked devices.</p> : devices.map(device => <article key={device.registrationId}>
        <strong>{device.deviceId}</strong><p>Grant revision {device.grantRevision}</p><button disabled={busy === device.registrationId} onClick={() => void revoke(device)}>Revoke</button>
      </article>)}
    </section>
    {error && <p role="alert" className="error">Companion action failed: {error}</p>}
    <button onClick={() => void refresh()}>Refresh companion status</button>
  </section>;
}
