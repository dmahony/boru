import { useVirtualizer } from "@tanstack/react-virtual";
import { useCallback, useEffect, useRef } from "react";
import type { MessageDto } from "./contract";

export function VirtualTimeline({ messages, onLoadOlder, hasOlder, loadingOlder, onNearBottomChange }: { messages: MessageDto[]; onLoadOlder: () => void; hasOlder: boolean; loadingOlder: boolean; onNearBottomChange: (value: boolean) => void }) {
  const parent = useRef<HTMLDivElement>(null);
  const virtualizer = useVirtualizer({ count: messages.length, getScrollElement: () => parent.current, estimateSize: () => 74, getItemKey: index => messages[index]?.id ?? index, overscan: 8, initialRect: { width: 800, height: 600 } });
  const nearBottom = useCallback(() => { const el = parent.current; if (!el) return true; return el.scrollHeight - el.scrollTop - el.clientHeight < 100; }, []);
  useEffect(() => { const el = parent.current; if (!el) return; const update = () => onNearBottomChange(nearBottom()); el.addEventListener("scroll", update, { passive: true }); update(); return () => el.removeEventListener("scroll", update); }, [nearBottom, onNearBottomChange]);
  useEffect(() => { if (parent.current?.scrollTop === 0 && hasOlder && !loadingOlder) onLoadOlder(); }, [messages.length, hasOlder, loadingOlder, onLoadOlder]);
  const fallback = parent.current === null || parent.current.clientHeight === 0;
  const visibleItems = fallback
    ? messages.slice(0, 50).map((message, index) => ({ key: message.id, index, start: index * 74, size: 74 }))
    : virtualizer.getVirtualItems();
  return <div ref={parent} className="messages" aria-label="Message history" data-testid="message-timeline"><div style={{ height: fallback ? messages.length * 74 : virtualizer.getTotalSize(), width: "100%", position: "relative" }}>{visibleItems.map(item => { const message = messages[item.index]!; return <article className="message" key={message.id} data-message-row data-index={item.index} ref={virtualizer.measureElement} style={{ position: "absolute", top: 0, left: 0, width: "100%", transform: `translateY(${item.start}px)` }}><p>{message.body}</p><small>{message.sender_id} · {new Date(message.timestamp_ms).toLocaleTimeString()} {message.delivery_status && <span className="delivery">{message.delivery_status}</span>}</small></article>; })}</div></div>;
}
