import { describe, expect, it } from "vitest";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { Button, Input, Tabs, TabsList, TabsTrigger, TabsContent, TunnelManager } from "./ui";
import { invoke } from "@tauri-apps/api/core";
import { beforeEach, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const tunnel = { id: "t-1", target: "127.0.0.1:8080", status: "connected" as const, allowedPeer: "peer-a", expiresAtMs: 0, activeConnections: 2 };
beforeEach(() => vi.mocked(invoke).mockReset());

describe("Boru UI primitives", () => {
  it("renders tokenized button and labeled input", () => {
    render(
      <>
        <Button>Send</Button>
        <label htmlFor="message">Message</label>
        <Input id="message" />
      </>,
    );
    expect(screen.getByRole("button", { name: "Send" })).toBeTruthy();
    expect(screen.getByLabelText("Message")).toBeTruthy();
  });
  it("supports keyboard operation for tabs", async () => {
    const user = userEvent.setup();
    render(
      <Tabs defaultValue="one">
        <TabsList>
          <TabsTrigger value="one">One</TabsTrigger>
          <TabsTrigger value="two">Two</TabsTrigger>
        </TabsList>
        <TabsContent value="one">First panel</TabsContent>
        <TabsContent value="two">Second panel</TabsContent>
      </Tabs>,
    );
    const first = screen.getByRole("tab", { name: "One" });
    first.focus();
    await user.keyboard("{ArrowRight}");
    expect(
      screen.getByRole("tab", { name: "Two" }).getAttribute("data-state"),
    ).toBe("active");
    expect(screen.getByText("Second panel")).toBeTruthy();
  });

  it("shows loading, then renders tunnel connection details", async () => {
    let resolve!: (value: typeof tunnel[]) => void;
    vi.mocked(invoke).mockReturnValueOnce(new Promise(resolvePromise => { resolve = resolvePromise; }));
    render(<TunnelManager />);
    expect(screen.getByRole("status").textContent).toContain("Loading");
    resolve([tunnel]);
    expect(await screen.findByText("Shared service: 127.0.0.1:8080")).toBeTruthy();
    expect(screen.getByText("Active connections").nextElementSibling?.textContent).toBe("2");
  });

  it("shows empty and failed listing states", async () => {
    vi.mocked(invoke).mockResolvedValueOnce([]);
    const { unmount } = render(<TunnelManager />);
    expect(await screen.findByText("No tunnel connections yet.")).toBeTruthy();
    unmount();
    vi.mocked(invoke).mockRejectedValueOnce("no_identity");
    render(<TunnelManager />);
    expect((await screen.findByRole("alert")).textContent).toContain("Select an identity");
  });

  it("submits revoke and reflects the revoked state", async () => {
    vi.mocked(invoke).mockResolvedValueOnce([tunnel]).mockResolvedValueOnce(undefined).mockResolvedValueOnce([{ ...tunnel, status: "revoked" }]);
    const user = userEvent.setup();
    render(<TunnelManager />);
    await user.click(await screen.findByRole("button", { name: "Revoke tunnel for peer-a" }));
    expect(invoke).toHaveBeenCalledWith("revoke_tunnel", { tunnelId: "t-1" });
    expect(await screen.findByText("State: revoked")).toBeTruthy();
  });
});
