// Bounded older-history window math for the room view.
//
// The history store is read newest-first in pages; the UI keeps the loaded
// messages in chronological order and renders only the rows that intersect the
// scroll viewport, with two spacers standing in for the rows above and below.
// That keeps DOM node count proportional to the viewport instead of the
// history length (a seeded 10k-message room must not mount 10k rows).
import type { MessageDto } from "./contract";

/** Row height assumed until a row has actually been measured (px). */
export const ESTIMATED_MESSAGE_HEIGHT = 72;
/** Rows rendered above and below the viewport to absorb fast scrolling. */
export const MESSAGE_WINDOW_OVERSCAN = 8;
/** Distance from the top of the viewport that asks for an older page. */
export const OLDER_HISTORY_THRESHOLD_PX = 400;

export interface MessageWindowGeometry {
  /** First rendered row index, inclusive. */
  start: number;
  /** Last rendered row index, exclusive. */
  end: number;
  /** Height reserved for rows above the window. */
  topSpacer: number;
  /** Height reserved for rows below the window. */
  bottomSpacer: number;
}

/** Deterministic window geometry for one scroll position. */
export function messageWindow(heights: readonly number[], scrollTop: number, viewport: number, overscan: number = MESSAGE_WINDOW_OVERSCAN): MessageWindowGeometry {
  const count = heights.length;
  if (count === 0) return { start: 0, end: 0, topSpacer: 0, bottomSpacer: 0 };
  const offsets = new Float64Array(count + 1);
  for (let index = 0; index < count; index += 1) offsets[index + 1] = offsets[index] + heights[index];
  const total = offsets[count];
  const height = Math.max(0, viewport);
  const top = Math.min(Math.max(0, scrollTop), Math.max(0, total - height));
  const bottom = top + height;
  // First row whose bottom edge falls below the viewport top.
  let low = 0;
  let high = count;
  while (low < high) {
    const mid = (low + high) >> 1;
    if (offsets[mid + 1] > top) high = mid;
    else low = mid + 1;
  }
  const start = low;
  // First row whose top edge is at or below the viewport bottom.
  low = start;
  high = count;
  while (low < high) {
    const mid = (low + high) >> 1;
    if (offsets[mid] < bottom) low = mid + 1;
    else high = mid;
  }
  const first = Math.max(0, start - overscan);
  const last = Math.min(count, Math.max(low, start + 1) + overscan);
  return { start: first, end: last, topSpacer: offsets[first], bottomSpacer: total - offsets[last] };
}

/** Compare two stored messages by their `(timestamp_ms, id)` keyset order. */
export function compareMessages(left: MessageDto, right: MessageDto): number {
  if (left.timestamp_ms !== right.timestamp_ms) return left.timestamp_ms - right.timestamp_ms;
  return compareMessageIds(left.id, right.id);
}

/** Decimal ids are compared by magnitude without parsing (no precision loss). */
export function compareMessageIds(left: string, right: string): number {
  if (left.length !== right.length) return left.length - right.length;
  return left < right ? -1 : left > right ? 1 : 0;
}

/** Merge a freshly read newest page into loaded history, keeping keyset order. */
export function mergeNewest(current: MessageDto[], incoming: MessageDto[]): MessageDto[] {
  const known = new Set(current.map(message => message.id));
  const additions = incoming.filter(message => !known.has(message.id));
  if (additions.length === 0) return current;
  return [...current, ...additions].sort(compareMessages);
}

/** Prepend an already-chronological older page without duplicates. */
export function prependOlder(current: MessageDto[], older: MessageDto[]): MessageDto[] {
  const known = new Set(current.map(message => message.id));
  const additions = older.filter(message => !known.has(message.id));
  return additions.length === 0 ? current : [...additions, ...current];
}
