import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

type Peer = { peerId: string; discoverySources: string[]; connectivity: string; presence: string; updatedAtMs: number };
type Contact = { id: string; display_name: string; status: "pending" | "accepted" | "blocked" };
type Request = { requestId: string; peerId: string; direction: "incoming" | "outgoing"; message: string | null; createdAtUnixMs: number };
type Profile = { peerId: string; relationship: string; projection: Peer | null };
type InvitationResponse = { peerId: string; requestId: string | null; outcome: string; persisted: boolean; delivery: "sent" | "failed" | "notRequired"; transportError: string | null };
type FriendRequestResponse = { requestId: string; peerId: string; persisted: boolean; delivery: "sent" | "failed"; transportError: string | null };
export function ContactsPanel({ onStartDm, ownProfile }: { onStartDm: (id: string) => void; ownProfile: { id: string; display_name: string; description: string | null } | null }) {
  const [tab, setTab] = useState<"friends" | "discover" | "profile">("friends");
  const [contacts, setContacts] = useState<Contact[]>([]);
  const [requests, setRequests] = useState<Request[]>([]);
  const [peers, setPeers] = useState<Peer[]>([]);
  const [profile, setProfile] = useState<Profile | null>(null);
  const [selected, setSelected] = useState("");
  const [peerInput, setPeerInput] = useState("");
  const [invitationNotice, setInvitationNotice] = useState("");
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [profileName, setProfileName] = useState(ownProfile?.display_name ?? "");
  const [profileSaved, setProfileSaved] = useState(false);
  const [generatedInvitation, setGeneratedInvitation] = useState("");
  const [invitationPeerId, setInvitationPeerId] = useState("");
  const [requestNotice, setRequestNotice] = useState("");
  async function reload() {
    setLoading(true); setError("");
    try { const [cs, rs, ps] = await Promise.all([invoke<Contact[]>("get_contacts"), invoke<Request[]>("list_friend_requests"), invoke<Peer[]>("list_peer_projections")]); setContacts(cs); setRequests(rs); setPeers(ps); }
    catch (e) { setError(String(e)); }
    finally { setLoading(false); }
  }
  useEffect(() => { void reload(); let unlisten: (() => void) | undefined; void listen("boru://peer-projection", () => { void reload(); }).then(fn => { unlisten = fn; }); void listen("boru://discovery-update", () => { void reload(); }).then(fn => { const prev = unlisten; unlisten = () => { prev?.(); fn(); }; }); return () => unlisten?.(); }, []);
  async function showProfile(id: string) { setSelected(id); setTab("profile"); setError(""); try { setProfile(await invoke<Profile>("get_peer_profile", { request: { peerId: id } })); } catch (e) { setError(String(e)); } }
  async function action(command: string, args: Record<string, unknown>) {
    setBusy(true); setError("");
    try {
      if (command === "accept_friend_request" || command === "decline_friend_request") {
        const result = await invoke<FriendRequestResponse>(command, args);
        const verb = command === "accept_friend_request" ? "accepted" : "declined";
        setRequestNotice(result.delivery === "sent"
          ? `Friend request ${verb} and sent to ${result.peerId}.`
          : `Friend request ${verb} locally for ${result.peerId}; confirmation delivery failed${result.transportError ? `: ${result.transportError}` : "."}`);
        await reload();
        await showProfile(result.peerId);
      } else {
        await invoke(command, args);
        await reload();
      }
    } catch (e) { setError(String(e)); }
    finally { setBusy(false); }
  }
  async function acceptPeerInvitation(invitation: string) {
    setBusy(true); setError(""); setInvitationNotice("");
    try {
      const result = await invoke<InvitationResponse>("accept_invitation", { args: { invitation } });
      setInvitationPeerId(result.peerId);
      setInvitationNotice(!result.persisted
        ? `Invitation was not saved for ${result.peerId}.`
        : result.delivery === "failed"
        ? `Invitation saved for ${result.peerId}; transport delivery failed${result.transportError ? `: ${result.transportError}` : "."}`
        : result.delivery === "sent" ? `Invitation saved and sent to ${result.peerId}.`
          : `Invitation state is already saved for ${result.peerId}.`);
      setPeerInput("");
      await reload();
    } catch (e) { setError(`Invitation was not accepted or saved: ${String(e)}`); }
    finally { setBusy(false); }
  }
  const accepted = contacts.filter(c => c.status === "accepted");
  const incoming = requests.filter(r => r.direction === "incoming");
  const outgoing = requests.filter(r => r.direction === "outgoing");
  const discovered = peers.filter(p => !contacts.some(c => c.id === p.peerId && (c.status === "accepted" || c.status === "blocked")));
  return <section className="contacts-panel" aria-label="Contacts and discovery">
    <header className="contacts-header"><div><h2>People</h2><p>Friends, peer discovery and profile details</p></div><button onClick={() => void reload()} disabled={loading}>Refresh</button></header>
    <nav className="contacts-tabs" aria-label="People sections">{(["friends", "discover", "profile"] as const).map(name => <button key={name} aria-pressed={tab === name} onClick={() => { setTab(name); if (name === "profile") setSelected(""); }}>{name === "friends" ? `Friends (${accepted.length})` : name === "discover" ? `Discover (${discovered.length})` : "My profile"}</button>)}</nav>
    {error && <p className="error" role="alert">{error}</p>}{requestNotice && <p role="status">{requestNotice}</p>}{loading ? <p role="status">Loading contacts and peers…</p> : tab === "friends" ? <>
      <form className="peer-request-form" onSubmit={e => { e.preventDefault(); void acceptPeerInvitation(peerInput.trim()); }}><input aria-label="Peer invitation" placeholder="Paste peer invitation" value={peerInput} onChange={e => setPeerInput(e.target.value)} /><button disabled={busy || !peerInput.trim()}>Accept invitation</button></form>
      {invitationNotice && <><p role="status">{invitationNotice}</p>{invitationPeerId && <button onClick={() => void showProfile(invitationPeerId)}>View peer relationship</button>}</>}
      <h3>Friends</h3>{accepted.length ? accepted.map(c => <article className="peer-row" key={c.id}><button className="peer-name" onClick={() => void showProfile(c.id)}>{c.display_name || c.id}</button><span className="peer-badge">Friend</span><button onClick={() => void invoke<string>("start_direct_message", { request: { peerId: c.id } }).then(topic => onStartDm(topic)).catch(e => setError(String(e)))}>Message</button><button disabled={busy} onClick={() => void action("block_friend", { args: { peerId: c.id, message: null } })}>Block</button></article>) : <p className="empty">No friends yet. Discover peers or accept an invitation.</p>}
      <h3>Incoming requests</h3>{incoming.length ? incoming.map(r => <article className="peer-row" key={r.requestId}><span>{r.peerId}</span>{r.message && <small>{r.message}</small>}<button disabled={busy} onClick={() => void action("accept_friend_request", { args: { requestId: r.requestId } })}>Accept</button><button disabled={busy} onClick={() => void action("decline_friend_request", { args: { requestId: r.requestId } })}>Decline</button></article>) : <p className="empty">No incoming requests.</p>}
<h3>Outgoing requests</h3>{outgoing.length ? outgoing.map(r => <article className="peer-row" key={r.requestId}><span>{r.peerId}</span><span className="peer-badge">Awaiting response</span></article>) : <p className="empty">No outgoing requests.</p>}
    </> : tab === "discover" ? discovered.length ? discovered.map(peer => <article className="peer-row" key={peer.peerId}><button className="peer-name" onClick={() => void showProfile(peer.peerId)}>{peer.peerId}</button><span className={`peer-badge ${peer.connectivity}`}>{peer.connectivity}</span><span className="peer-badge">{peer.presence}</span><small>Via {peer.discoverySources.join(", ") || "discovery"}</small><button onClick={() => void showProfile(peer.peerId)}>View profile</button><button disabled={busy} onClick={() => void action("friend_request", { args: { peerId: peer.peerId, message: null } })}>Add friend</button></article>) : <p className="empty">No peers discovered yet. Boru will show peers as they are observed.</p> : selected && profile ? <article className="profile-card"><h3>{profile.peerId}</h3><p>Relationship: {profile.relationship}</p><p>Connection: {profile.projection?.connectivity ?? "Not currently connected"}</p><p>Presence: {profile.projection?.presence ?? "Unknown"}</p><p>Discovery sources: {profile.projection?.discoverySources.join(", ") || "None recorded"}</p><button disabled={busy} onClick={() => void showProfile(profile.peerId)}>Refresh relationship</button>{profile.relationship === "friends" && <button onClick={() => void invoke<string>("start_direct_message", { request: { peerId: profile.peerId } }).then(topic => onStartDm(topic)).catch(e => setError(String(e)))}>Start direct message</button>}</article> : ownProfile ? <article className="profile-card"><h3>{ownProfile.display_name || "Your profile"}</h3><p>{ownProfile.description || "No profile bio yet."}</p><small>{ownProfile.id}</small><button type="button" disabled={busy} onClick={() => { setBusy(true); setError(""); void invoke<string>("create_peer_invitation").then(setGeneratedInvitation).catch(e => setError(String(e))).finally(() => setBusy(false)); }}>Create invitation</button>{generatedInvitation && <label>Peer invitation<input aria-label="Generated peer invitation" readOnly value={generatedInvitation} /></label>}<form onSubmit={e => { e.preventDefault(); setBusy(true); setError(""); void invoke<string>("update_alias", { displayName: profileName.trim() }).then(value => { setProfileName(value); setProfileSaved(true); }).catch(e => setError(String(e))).finally(() => setBusy(false)); }}><label>Display name<input aria-label="Profile display name" value={profileName} onChange={e => { setProfileName(e.target.value); setProfileSaved(false); }} /></label><button disabled={busy || profileName.length > 64}>Save profile</button></form>{profileSaved && <p role="status">Profile saved.</p>}</article> : <p className="empty">No peer selected.</p>}
  </section>;
}
