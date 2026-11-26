export const JOIN_TICKET_COPY = {
  empty: "Paste a ticket before joining a room.",
  discovery: "This ticket is for the discovery service, not a chat room.",
  pending: "Joining room…",
  invalid: "This room ticket is invalid.",
  unreachable: "Unable to reach this room.",
  internal: "Unable to join this room.",
} as const;

export type JoinTicketErrorCode = "invalid_ticket" | "ticket_unreachable" | "internal" | "already_joined";

/** UI-only validation: Rust remains authoritative for supported ticket formats. */
export function validateJoinTicket(input: string): { ticket: string } | { error: string } {
  const ticket = input.trim();
  return ticket ? { ticket } : { error: JOIN_TICKET_COPY.empty };
}

/** Never expose arbitrary Tauri rejection strings; only map known stable codes. */
export function joinTicketErrorMessage(cause: unknown): string {
  let code: unknown;
  if (cause && typeof cause === "object" && "code" in cause) code = (cause as { code?: unknown }).code;
  else if (typeof cause === "string") {
    try { code = (JSON.parse(cause) as { code?: unknown }).code; } catch { /* sanitized fallback below */ }
  }
  switch (code as JoinTicketErrorCode) {
    case "invalid_ticket": return JOIN_TICKET_COPY.invalid;
    case "ticket_unreachable": return JOIN_TICKET_COPY.unreachable;
    case "already_joined": return "This room is already joined.";
    case "internal": return JOIN_TICKET_COPY.internal;
    default: return JOIN_TICKET_COPY.internal;
  }
}
