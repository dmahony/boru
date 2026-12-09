// @vitest-environment jsdom
import React from "react";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ScreenSharePanel } from "./screen-share";

const mocks = vi.hoisted(() => ({ invoke: vi.fn(), listen: vi.fn(), emit: undefined as ((payload: unknown) => void) | undefined, unlisten: vi.fn(), putImageData: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: mocks.listen }));

const contact = { id: "peer-key", display_name: "Lin", status: "accepted" };
afterEach(() => { cleanup(); vi.restoreAllMocks(); vi.unstubAllGlobals(); });

describe("ScreenSharePanel", () => {
  beforeEach(() => {
    vi.stubGlobal("ImageData", class { data: Uint8ClampedArray; constructor(data: Uint8ClampedArray) { this.data = data; } });
    vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockImplementation(() => ({ putImageData: mocks.putImageData } as unknown as CanvasRenderingContext2D));
    mocks.putImageData.mockReset();
    mocks.invoke.mockReset(); mocks.listen.mockReset(); mocks.unlisten.mockReset(); mocks.emit = undefined;
    mocks.invoke.mockImplementation(async (command: string) => command === "get_contacts" ? [contact, { ...contact, id: "pending", status: "pending" }] : undefined);
    mocks.listen.mockImplementation(async (_channel: string, handler: (event: { payload: unknown }) => void) => { mocks.emit = payload => handler({ payload }); return mocks.unlisten; });
  });

  it("starts only with an accepted contact and sends the selected identity", async () => {
    render(<ScreenSharePanel />);
    await screen.findByRole("option", { name: /Lin/ });
    expect(screen.queryByRole("option", { name: /pending/ })).toBeNull();
    fireEvent.change(screen.getByLabelText("Share with contact"), { target: { value: "peer-key" } });
    fireEvent.click(screen.getByRole("button", { name: "Start sharing" }));
    await waitFor(() => expect(mocks.invoke).toHaveBeenCalledWith("start_screen_share", { peerId: "peer-key" }));
  });

  it("routes invitations through explicit accept or decline and pulls only signalled frames", async () => {
    mocks.invoke.mockImplementation(async (command: string) => {
      if (command === "get_contacts") return [contact];
      if (command === "get_screen_share_frame") return { sessionId: "s1", width: 1, height: 1, stride: 4, pixels: [1, 2, 3, 255] };
    });
    render(<ScreenSharePanel />);
    await waitFor(() => expect(mocks.emit).toBeTruthy());
    act(() => mocks.emit?.({ kind: "negotiationInvitation", sessionId: "s1", peerId: "Lin", detail: "resolutions=640x480,1280x720;fps=15-30;remoteControl=true" }));
    fireEvent.click(await screen.findByRole("button", { name: "Accept viewing" }));
    await waitFor(() => expect(mocks.invoke).toHaveBeenCalledWith("accept_screen_share", { sessionId: "s1", codec: "openh264", width: 640, height: 480, frameRate: 30 }));
    act(() => mocks.emit?.({ kind: "accepted", sessionId: "s1", peerId: "Lin" }));
    act(() => mocks.emit?.({ kind: "frameAvailable", sessionId: "s1" }));
    await waitFor(() => expect(mocks.invoke).toHaveBeenCalledWith("get_screen_share_frame", { sessionId: "s1" }));
    expect(await screen.findByRole("heading", { name: /Live screen/ })).toBeTruthy();
    await waitFor(() => expect(mocks.putImageData).toHaveBeenCalledOnce());
    const renderedImage = mocks.putImageData.mock.calls[0][0] as ImageData;
    expect(Array.from(renderedImage.data)).toEqual([1, 2, 3, 255]);
    fireEvent.click(screen.getByRole("button", { name: "Request remote control" }));
    await waitFor(() => expect(mocks.invoke).toHaveBeenCalledWith("request_screen_share_control", { sessionId: "s1" }));
    act(() => mocks.emit?.({ kind: "negotiationInvitation", sessionId: "s2", peerId: "Lin" }));
    const declineButtons = await screen.findAllByRole("button", { name: "Decline" });
    fireEvent.click(declineButtons[declineButtons.length - 1]);
    await waitFor(() => expect(mocks.invoke).toHaveBeenCalledWith("decline_screen_share", { sessionId: "s2" }));
  });

  it("surfaces command errors and unregisters its event listener on unmount", async () => {
    mocks.invoke.mockImplementation(async (command: string) => command === "get_contacts" ? [contact] : Promise.reject(new Error("command failed")));
    const view = render(<ScreenSharePanel />);
    await waitFor(() => expect(mocks.emit).toBeTruthy());
    fireEvent.click(screen.getByRole("button", { name: "Stop sharing" }));
    expect((await screen.findByRole("alert")).textContent).toContain("command failed");
    view.unmount();
    expect(mocks.unlisten).toHaveBeenCalledOnce();
  });
});
