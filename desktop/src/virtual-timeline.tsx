import { useVirtualizer } from "@tanstack/react-virtual";
import { useCallback, useEffect, useMemo, useRef } from "react";
import type { MessageDto } from "./contract";

export function VirtualTimeline({ messages, onLoadOlder, hasOlder, loadingOlder, onNearBottomChange, followLatest, scrollRef }: { messages: MessageDto[]; onLoadOlder: () => void; hasOlder: boolean; loadingOlder: boolean; onNearBottomChange: (value: boolean) => void; followLatest?: boolean; scrollRef?: React.RefObject<HTMLDivElement | null> }) {
  const parent = useRef<HTMLDivElement>(null);
  const loadingRef = useRef(false);
  const previousLength = useRef(messages.length);
  const rows = useMemo(() => {
    const result: ({ type: "day"; key: string; label: string } | { type: "message"; key: string; message: MessageDto; grouped: boolean })[] = [];
    let lastDay = "", lastSender = "";
    for (const message of messages) {
      const date = new Date(message.timestamp_ms);
      const day = `${date.getFullYear()}-${date.getMonth()}-${date.getDate()}`;
      if (day !== lastDay) result.push({ type: "day", key: `day:${day}`, label: date.toLocaleDateString() });
      result.push({ type: "message", key: message.id, message, grouped: message.sender_id === lastSender && day === lastDay });
      lastDay = day; lastSender = message.sender_id;
    }
    return result;
  }, [messages]);
  const virtualizer = useVirtualizer({ count: rows.length, getScrollElement: () => parent.current, estimateSize: index => rows[index]?.type === "day" ? 32 : 74, getItemKey: index => rows[index]?.key ?? index, overscan: 8, initialRect: { width: 800, height: 600 } });
  const nearBottom = useCallback(() => { const el = parent.current; if (!el) return true; return el.scrollHeight - el.scrollTop - el.clientHeight < 100; }, []);
  useEffect(() => { const el = parent.current; if (!el) return; const update = () => onNearBottomChange(nearBottom()); el.addEventListener("scroll", update, { passive: true }); update(); return () => el.removeEventListener("scroll", update); }, [nearBottom, onNearBottomChange]);
  useEffect(() => {
    if (loadingOlder) loadingRef.current = true;
    if (!loadingOlder && loadingRef.current) loadingRef.current = false;
    const el = parent.current;
    if (el && hasOlder && !loadingOlder && !loadingRef.current && el.scrollTop < 80) { loadingRef.current = true; onLoadOlder(); }
  }, [messages.length, hasOlder, loadingOlder, onLoadOlder]);
  useEffect(() => {
    if (messages.length > previousLength.current && followLatest) virtualizer.scrollToIndex(rows.length - 1, { align: "end" });
    previousLength.current = messages.length;
  }, [messages, rows.length, followLatest, virtualizer]);
  const fallback = parent.current === null || parent.current.clientHeight === 0;
  const visibleItems = fallback
    ? rows.slice(0, 50).map((row, index) => ({ key: row.key, index, start: index * 74, size: 74 }))
    : virtualizer.getVirtualItems();
  return <div ref={node => { parent.current = node; if (scrollRef) scrollRef.current = node; }} className="messages" aria-label="Message history" data-testid="message-timeline"><div style={{ height: fallback ? rows.length * 74 : virtualizer.getTotalSize(), width: "100%", position: "relative" }}>{visibleItems.map(item => { const row = rows[item.index]!; return <div key={row.key} ref={virtualizer.measureElement} data-index={item.index} style={{ position: "absolute", top: 0, left: 0, width: "100%", transform: `translateY(${item.start}px)` }}>{row.type === "day" ? <div className="timeline-day" role="separator">{row.label}</div> : <article className={`message${row.grouped ? " grouped" : ""}`} data-message-row><p>{row.message.body}</p><small>{row.grouped ? "" : `${row.message.sender_id} · `}{new Date(row.message.timestamp_ms).toLocaleTimeString()} {row.message.delivery_status && <span className="delivery">{row.message.delivery_status}</span>}</small></article>}</div>; })}</div></div>;
}
