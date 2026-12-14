// Windowed room-history list with bounded rows and older-page loading.
//
// Contract: the container is the scroll surface (`.messages`), rows outside the
// viewport are represented by two spacer blocks, and the window grows by one
// bounded page each time the reader reaches the top while `hasOlder` is set.
// Only aggregate counts are exposed as data attributes (`data-loaded-count`,
// `data-rendered-count`, `data-has-older`) so an isolated benchmark harness can
// verify the rendered-node bound without reading message contents.
import React, { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { MessageDto } from "./contract";
import { ESTIMATED_MESSAGE_HEIGHT, OLDER_HISTORY_THRESHOLD_PX, messageWindow } from "./message-window";

export interface MessageHistoryProps {
  /** Conversation being displayed; a change re-anchors the viewport to newest. */
  conversationId: string;
  /** Loaded history in chronological order. */
  messages: MessageDto[];
  /** Local identity, used to label authored rows. */
  selfId: string | null;
  /** Initial page is still in flight. */
  loading: boolean;
  /** An older page is in flight. */
  loadingOlder: boolean;
  /** Older pages remain on disk. */
  hasOlder: boolean;
  /** Requests the next older page; repeated calls are guarded by the caller. */
  onLoadOlder: () => void;
  /** Shown when the room has no stored history. */
  emptyLabel: string;
}

const VIEWPORT_FALLBACK_PX = 600;
const STICK_TO_BOTTOM_PX = 48;

export function MessageHistory({ conversationId, messages, selfId, loading, loadingOlder, hasOlder, onLoadOlder, emptyLabel }: MessageHistoryProps) {
  const container = useRef<HTMLDivElement>(null);
  const heights = useRef(new Map<string, number>());
  const [measured, setMeasured] = useState(0);
  const [scrollTop, setScrollTop] = useState(0);
  const [viewport, setViewport] = useState(0);
  const scrollFrame = useRef<number | undefined>(undefined);
  const measuredFrame = useRef<number | undefined>(undefined);
  const viewportRef = useRef({ top: 0, atBottom: true });
  const loadOlder = useRef(onLoadOlder);
  const olderState = useRef({ hasOlder, loadingOlder });
  loadOlder.current = onLoadOlder;
  olderState.current = { hasOlder, loadingOlder };
  // Pre-update metrics used to anchor the viewport when rows are prepended.
  const previous = useRef({ conversationId, firstId: null as string | null, count: messages.length });

  const rows = useMemo(() => messages.map(message => heights.current.get(message.id) ?? ESTIMATED_MESSAGE_HEIGHT), [messages, measured]);
  const geometry = messageWindow(rows, scrollTop, viewport || VIEWPORT_FALLBACK_PX);
  const visible = messages.slice(geometry.start, geometry.end);

  const measure = useCallback((node: HTMLDivElement | null) => {
    if (!node) return;
    const id = node.dataset.messageId;
    if (!id) return;
    const height = node.getBoundingClientRect().height;
    if (height <= 0) return;
    const known = heights.current.get(id);
    if (known !== undefined && Math.abs(known - height) <= 0.5) return;
    heights.current.set(id, height);
    if (measuredFrame.current !== undefined) return;
    measuredFrame.current = requestAnimationFrame(() => {
      measuredFrame.current = undefined;
      setMeasured(value => value + 1);
    });
  }, []);

  const onScroll = useCallback(() => {
    const element = container.current;
    if (!element) return;
    // Synchronous copy: the layout effect needs the reader's position from
    // before the next commit, not the last animation frame.
    viewportRef.current.top = element.scrollTop;
    viewportRef.current.atBottom = element.scrollTop + element.clientHeight >= element.scrollHeight - STICK_TO_BOTTOM_PX;
    if (scrollFrame.current === undefined) {
      scrollFrame.current = requestAnimationFrame(() => {
        scrollFrame.current = undefined;
        const live = container.current;
        if (live) setScrollTop(live.scrollTop);
      });
    }
    if (element.scrollTop <= OLDER_HISTORY_THRESHOLD_PX && olderState.current.hasOlder && !olderState.current.loadingOlder) loadOlder.current();
  }, []);

  useEffect(() => {
    const element = container.current;
    if (!element) return;
    setViewport(element.clientHeight);
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(() => setViewport(element.clientHeight));
    observer.observe(element);
    return () => observer.disconnect();
  }, []);

  useEffect(() => () => {
    if (scrollFrame.current !== undefined) cancelAnimationFrame(scrollFrame.current);
    if (measuredFrame.current !== undefined) cancelAnimationFrame(measuredFrame.current);
  }, []);

  useLayoutEffect(() => {
    const element = container.current;
    if (!element) return;
    // Wait until the initial page has replaced the loading placeholder: at that
    // commit the rows exist, so scrollHeight is the real history height.
    if (loading) return;
    const before = previous.current;
    const prepended = before.count > 0 && messages.length > before.count && messages[0]?.id !== before.firstId;
    if (before.conversationId !== conversationId || (before.count === 0 && messages.length > 0)) {
      element.scrollTop = element.scrollHeight;
    } else if (prepended) {
      // Older rows were added above the reader: keep the anchor row in place.
      let added = 0;
      for (let index = 0; index < messages.length - before.count; index += 1) added += heights.current.get(messages[index].id) ?? ESTIMATED_MESSAGE_HEIGHT;
      element.scrollTop = viewportRef.current.top + added;
    } else if (messages.length > before.count && viewportRef.current.atBottom) {
      element.scrollTop = element.scrollHeight;
    }
    viewportRef.current.top = element.scrollTop;
    viewportRef.current.atBottom = element.scrollTop + element.clientHeight >= element.scrollHeight - STICK_TO_BOTTOM_PX;
    previous.current = { conversationId, firstId: messages[0]?.id ?? null, count: messages.length };
  }, [conversationId, messages, loading]);

  const self = selfId;
  return (
    <div
      ref={container}
      className="messages"
      aria-live="polite"
      data-loaded-count={messages.length}
      data-rendered-count={visible.length}
      data-has-older={hasOlder ? "true" : "false"}
      onScroll={onScroll}
    >
      {loading ? <p>Loading messages…</p> : messages.length === 0 ? <p className="empty">{emptyLabel}</p> : <>
        {loadingOlder && <p className="history-status" role="status">Loading older messages…</p>}
        <div style={{ height: geometry.topSpacer }} aria-hidden="true" />
        {visible.map(message => (
          <article className="message" key={message.id} data-message-id={message.id} ref={measure}>
            <p>{message.body}</p>
            <small>{message.sender_id === self ? "You" : message.sender_id.slice(0, 12)} · {new Date(message.timestamp_ms).toLocaleTimeString()} {message.delivery_status && <span className="delivery">{message.delivery_status}</span>}</small>
          </article>
        ))}
        <div style={{ height: geometry.bottomSpacer }} aria-hidden="true" />
      </>}
    </div>
  );
}
