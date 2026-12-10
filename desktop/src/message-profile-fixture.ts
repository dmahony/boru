import type { MessageDto } from "./contract";

export const MESSAGE_PROFILE_FIXTURE_COUNT = 10_000;

/** Pure, repeatable in-memory fixture; it never calls persistence or IPC. */
export function createMessageProfileFixture(): MessageDto[] {
  return Array.from({ length: MESSAGE_PROFILE_FIXTURE_COUNT }, (_, index) => {
    const sequence = index + 1;
    return {
      id: `profile-message-${String(sequence).padStart(5, "0")}`,
      conversation_id: "profiling-disposable-room",
      sender_id: sequence % 2 ? "profiling-sender-a" : "profiling-sender-b",
      timestamp_ms: 1_700_000_000_000 + sequence * 1_000,
      kind: "text",
      body: `Deterministic profiling message ${sequence}`,
      delivery_status: null,
      attachment_handle: null,
    };
  });
}

export interface RouteWorkload { cycles: number; open: () => void | Promise<void>; close: () => void | Promise<void> }
export async function runRouteOpenCloseWorkload({ cycles, open, close }: RouteWorkload): Promise<void> {
  if (!Number.isSafeInteger(cycles) || cycles < 1 || cycles > 10_000) throw new RangeError("cycles must be an integer from 1 to 10000");
  for (let index = 0; index < cycles; index += 1) {
    await open();
    await close();
  }
}

/** Opt-in requires a dev build, an explicit build flag, and a disposable-profile URL marker. */
export function isDisposableMessageProfileEnabled(): boolean {
  return import.meta.env.DEV && import.meta.env.VITE_MESSAGE_PROFILE_FIXTURE === "1" && new URLSearchParams(window.location.search).get("disposable-profile") === "1";
}
