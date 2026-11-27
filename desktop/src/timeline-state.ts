import type { MessageDto } from "./contract";

export type TimelineState = { messages: MessageDto[]; cursor: string | null; loading: boolean };
export function prependOlder(current: MessageDto[], older: MessageDto[]): MessageDto[] {
  const byId = new Map<string, MessageDto>();
  for (const message of [...older, ...current]) byId.set(message.id, message);
  return [...byId.values()].sort((a, b) => a.timestamp_ms - b.timestamp_ms || a.id.localeCompare(b.id));
}
export async function loadOlderPage(conversationId: string, cursor: string, requestId: string) {
  return import("@tauri-apps/api/core").then(({ invoke }) => invoke<{ items: MessageDto[]; next_cursor: string | null }>("get_messages_page", { conversationId, cursor, limit: 50, requestId }));
}
