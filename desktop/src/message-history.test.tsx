// @vitest-environment jsdom
import React from "react";
import { cleanup, fireEvent, render } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { MessageDto } from "./contract";
import { MessageHistory } from "./message-history";

const message = (index: number): MessageDto => ({ id: String(index + 1), conversation_id: "c", sender_id: index % 2 === 0 ? "self" : "peer", timestamp_ms: 1_700_000_000_000 + index, kind: "text", body: `message ${index + 1}`, delivery_status: index % 3 === 0 ? "delivered" : null, attachment_handle: null });

function history(messages: MessageDto[], overrides: Partial<Parameters<typeof MessageHistory>[0]> = {}) {
  return <MessageHistory conversationId="c" messages={messages} selfId="self" loading={false} loadingOlder={false} hasOlder={false} onLoadOlder={() => {}} emptyLabel="No messages yet." {...overrides} />;
}

afterEach(cleanup);

describe("MessageHistory windowing", () => {
  it("bounds rendered rows for a large loaded history", () => {
    const view = render(history(Array.from({ length: 1_000 }, (_, index) => message(index))));
    const container = view.container.querySelector(".messages")!;
    expect(container.getAttribute("data-loaded-count")).toBe("1000");
    const rendered = Number(container.getAttribute("data-rendered-count"));
    expect(rendered).toBeGreaterThan(0);
    expect(rendered).toBeLessThanOrEqual(40);
    expect(container.querySelectorAll("article.message").length).toBe(rendered);
  });

  it("asks for one older page when the viewport reaches the top", () => {
    const onLoadOlder = vi.fn();
    const view = render(history([message(5)], { hasOlder: true, onLoadOlder }));
    fireEvent.scroll(view.container.querySelector(".messages")!);
    expect(onLoadOlder).toHaveBeenCalledTimes(1);
  });

  it("does not ask for an older page when history is exhausted or a page is in flight", () => {
    const onLoadOlder = vi.fn();
    const exhausted = render(history([message(5)], { hasOlder: false, onLoadOlder }));
    fireEvent.scroll(exhausted.container.querySelector(".messages")!);
    expect(onLoadOlder).not.toHaveBeenCalled();
    exhausted.unmount();
    const pending = render(history([message(5)], { hasOlder: true, loadingOlder: true, onLoadOlder }));
    fireEvent.scroll(pending.container.querySelector(".messages")!);
    expect(onLoadOlder).not.toHaveBeenCalled();
  });

  it("renders loading, empty and author labels", () => {
    const loading = render(history([], { loading: true }));
    expect(loading.container.textContent).toContain("Loading messages…");
    loading.unmount();
    const empty = render(history([]));
    expect(empty.container.textContent).toContain("No messages yet.");
    empty.unmount();
    const labels = render(history([message(0), message(1)]));
    expect(labels.container.textContent).toContain("You");
  });

  it("announces an in-flight older page without unmounting the window", () => {
    const view = render(history([message(5)], { hasOlder: true, loadingOlder: true }));
    expect(view.container.textContent).toContain("Loading older messages…");
    expect(view.container.querySelectorAll("article.message").length).toBe(1);
  });
});
