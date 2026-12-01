// @vitest-environment jsdom
import React from "react";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
import { CallControls, type CallSnapshot } from "./calls";

const idle: CallSnapshot = {
  phase: "idle",
  call_id: null,
  peer_id: null,
  peer_name: null,
  kind: null,
  audio_muted: false,
  audio_deafened: false,
  camera_enabled: false,
  input_devices: [],
  output_devices: [],
  selected_input_id: null,
  selected_output_id: null,
  error: null,
};
afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});
describe("CallControls", () => {
  it("starts a voice call through the call IPC bridge", async () => {
    invoke.mockImplementation(async (name: string) =>
      name === "get_call_state" ? idle : undefined,
    );
    render(<CallControls peerId="peer-1" peerName="Ada" />);
    fireEvent.click(screen.getByRole("button", { name: "Start voice call" }));
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("start_call", {
        peerId: "peer-1",
        kind: "voice",
      }),
    );
  });
  it("offers accept/reject actions for an incoming invitation", async () => {
    invoke.mockResolvedValue({
      ...idle,
      phase: "incoming",
      call_id: "c1",
      peer_name: "Ada",
      kind: "voice",
    });
    render(<CallControls />);
    expect(await screen.findByText("Incoming call from Ada")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Accept" }));
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("accept_call", { callId: "c1" }),
    );
  });
  it("provides mute/deafen/device selection and actionable permission errors", async () => {
    invoke.mockImplementation(async (name: string) =>
      name === "get_call_state"
        ? {
            ...idle,
            phase: "active",
            call_id: "c2",
            kind: "voice",
            input_devices: [{ id: "mic", name: "Microphone", available: true }],
            output_devices: [],
            error: null,
          }
        : Promise.reject("permission denied"),
    );
    render(<CallControls />);
    fireEvent.click(await screen.findByRole("button", { name: "Mute" }));
    expect((await screen.findByRole("alert")).textContent).toContain(
      "permission was denied",
    );
    expect(screen.getByRole("combobox", { name: "Microphone" })).toBeTruthy();
  });
});
