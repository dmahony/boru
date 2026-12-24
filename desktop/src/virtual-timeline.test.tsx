import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { MessageDto } from "./contract";
import { VirtualTimeline } from "./virtual-timeline";

const messages: MessageDto[] = Array.from({ length: 10_000 }, (_, index) => ({
  id: `message-${index}`,
  conversation_id: "room-1",
  sender_id: "peer-1",
  kind: "text",
  timestamp_ms: index * 1_000,
  body: `message body ${index}`,
  delivery_status: null,
  attachment_handle: null,
}));

describe("VirtualTimeline", () => {
  it("mounts only a bounded window for a 10k message history", () => {
    render(<VirtualTimeline messages={messages} onLoadOlder={vi.fn()} hasOlder={false} loadingOlder={false} onNearBottomChange={vi.fn()} />);
    expect(screen.getAllByRole("article").length).toBeLessThan(100);
    expect(screen.getByTestId("message-timeline")).toBeTruthy();
    expect(screen.getAllByRole("separator").length).toBeGreaterThan(0);
  });

  it("requests an older page once when repeated near-top scroll events fire", () => {
    const onLoadOlder = vi.fn();
    render(<VirtualTimeline messages={messages.slice(0, 20)} onLoadOlder={onLoadOlder} hasOlder loadingOlder={false} onNearBottomChange={vi.fn()} />);
    const scrollers = screen.getAllByTestId("message-timeline");
    const scroller = scrollers[scrollers.length - 1]!;
    fireEvent.scroll(scroller);
    fireEvent.scroll(scroller);
    expect(onLoadOlder).toHaveBeenCalledTimes(1);
  });
});
