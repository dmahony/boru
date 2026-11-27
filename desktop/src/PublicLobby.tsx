import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { RoomDto } from "./contract";

export function PublicLobby({ onOpen }: { onOpen: (room: RoomDto) => void }) {
  const [rooms, setRooms] = useState<RoomDto[]>([]);
  const [query, setQuery] = useState("");
  const [debounced, setDebounced] = useState("");
  const [loading, setLoading] = useState(true);
  const [offline, setOffline] = useState(false);
  const [ticket, setTicket] = useState("");
  const [joining, setJoining] = useState(false);
  const [ticketMessage, setTicketMessage] = useState("");
  const [ticketError, setTicketError] = useState(false);
  useEffect(() => { const timer = window.setTimeout(() => setDebounced(query.trim().toLocaleLowerCase()), 250); return () => window.clearTimeout(timer); }, [query]);
  async function refresh() {
    setLoading(true);
    try {
      const next = await invoke<RoomDto[]>("list_rooms");
      setRooms(next); setOffline(false);
    } catch { setOffline(true); }
    finally { setLoading(false); }
  }
  useEffect(() => { void refresh(); }, []);
  async function submitTicket(event: React.FormEvent) {
    event.preventDefault();
    const value = ticket.trim();
    setTicketMessage(""); setTicketError(false);
    if (value.length < 8 || value.length > 4096 || !/^[\x21-\x7e]+$/.test(value)) { setTicketError(true); setTicketMessage("Enter a valid room ticket (8–4096 printable characters)."); return; }
    setJoining(true);
    try { await invoke("join_ticket", { ticket: value }); setTicketMessage("Room joined successfully."); setTicket(""); await refresh(); }
    catch (error) { setTicketError(true); setTicketMessage(typeof error === "object" && error && "message" in error ? String((error as {message: unknown}).message) : "Could not join this room. Check the ticket and connection."); }
    finally { setJoining(false); }
  }
  const filtered = rooms.filter(room => `${room.name} ${room.topic ?? ""}`.toLocaleLowerCase().includes(debounced));
  return <section className="public-lobby" aria-label="Public room lobby">
    <header><div><h1>Room discovery</h1><p>Browse rooms already available to this identity, or join with a room ticket.</p></div><button onClick={() => void refresh()} disabled={loading}>{loading ? "Refreshing…" : "Retry"}</button></header>
    {offline && <div className="directory-banner" role="status">Directory service unavailable. Showing the last room list available in this session. <button onClick={() => void refresh()}>Retry</button></div>}
    <form className="ticket-form" onSubmit={submitTicket}><h2>Join with a ticket</h2><label htmlFor="room-ticket">Room ticket</label><input id="room-ticket" value={ticket} onChange={event => setTicket(event.target.value)} placeholder="Paste a room ticket" maxLength={4096} /><button disabled={joining || !ticket.trim()}>{joining ? "Joining…" : "Join room"}</button>{ticketMessage && <p role={ticketError ? "alert" : "status"}>{ticketMessage}</p>}</form>
    <label className="lobby-search">Search available rooms<input type="search" value={query} onChange={event => setQuery(event.target.value)} placeholder="Search by name or topic" /></label>
    {loading && rooms.length === 0 ? <p role="status">Loading rooms…</p> : filtered.length === 0 ? <p className="empty">{offline && rooms.length === 0 ? "No cached rooms are available while offline." : rooms.length === 0 ? "No joined rooms yet. Join a room with a ticket to get started." : "No rooms match this search."}</p> : <div className="lobby-grid">{filtered.map(room => <article className="lobby-card" key={room.id}><h2>{room.name || "Untitled room"}</h2><p>{room.topic || "No topic set"}</p><small>{room.participant_count ?? "—"} members</small><button onClick={() => onOpen(room)}>Open room</button></article>)}</div>}
    <p className="lobby-note">Public directory listings are not available from the current service API; this view lists joined rooms only.</p>
  </section>;
}
