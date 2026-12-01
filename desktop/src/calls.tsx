import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

export type CallKind = "voice" | "video";
export type CallDevice = {
  id: string;
  name: string;
  available: boolean;
  suspended?: boolean;
};
export type CallSnapshot = {
  phase: "idle" | "outgoing" | "incoming" | "active";
  call_id: string | null;
  peer_id: string | null;
  peer_name: string | null;
  kind: CallKind | null;
  audio_muted: boolean;
  audio_deafened: boolean;
  camera_enabled: boolean;
  input_devices: CallDevice[];
  output_devices: CallDevice[];
  selected_input_id: string | null;
  selected_output_id: string | null;
  error: string | null;
};

const empty: CallSnapshot = {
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
const errorMessage = (error: unknown) => {
  const value = String(error).toLowerCase();
  if (value.includes("permission") || value.includes("denied"))
    return "Microphone or camera permission was denied. Allow access in your system privacy settings, then try again.";
  if (value.includes("suspend"))
    return "The selected audio device is suspended. Choose another device or resume it in system settings.";
  if (value.includes("device") || value.includes("unavailable"))
    return "The selected media device is unavailable. Connect or select another device.";
  return "The call could not be completed. Check your devices and connection, then try again.";
};

/** Call lifecycle controls use typed, low-frequency IPC; media streams never cross JSON. */
export function CallControls({
  peerId,
  peerName,
}: {
  peerId?: string;
  peerName?: string;
}) {
  const [call, setCall] = useState<CallSnapshot>(empty);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState("");
  const refresh = useCallback(async () => {
    try {
      setCall(await invoke<CallSnapshot>("get_call_state"));
    } catch {
      /* Tauri versions without calls support retain a usable, idle panel. */
    }
  }, []);
  useEffect(() => {
    void refresh();
    const timer = window.setInterval(() => void refresh(), 1200);
    return () => window.clearInterval(timer);
  }, [refresh]);
  async function command(name: string, args: Record<string, unknown> = {}) {
    setLoading(true);
    setError("");
    try {
      await invoke(name, args);
      await refresh();
    } catch (cause) {
      setError(errorMessage(cause));
    } finally {
      setLoading(false);
    }
  }
  const busy = loading;
  return (
    <section className="call-controls" aria-label="Call controls">
      <header>
        <div>
          <p className="eyebrow">VOICE & VIDEO</p>
          <h2>
            {call.phase === "active"
              ? `In call with ${call.peer_name || peerName || "peer"}`
              : call.phase === "incoming"
                ? `Incoming call${call.peer_name ? ` from ${call.peer_name}` : ""}`
                : call.phase === "outgoing"
                  ? `Calling ${call.peer_name || peerName || "peer"}…`
                  : "Calls"}
          </h2>
        </div>
        <span role="status" className={`call-status ${call.phase}`}>
          {call.phase === "idle" ? "Ready" : call.phase}
        </span>
      </header>
      {call.phase === "idle" ? (
        <div className="call-start-actions">
          <button
            disabled={busy || !peerId}
            onClick={() =>
              void command("start_call", { peerId, kind: "voice" })
            }
          >
            Start voice call
          </button>
          <button
            className="secondary"
            disabled={busy || !peerId}
            onClick={() =>
              void command("start_call", { peerId, kind: "video" })
            }
          >
            Start video call
          </button>
          {!peerId && <small>Select a peer to start a call.</small>}
        </div>
      ) : null}
      {call.phase === "incoming" && (
        <div className="call-start-actions">
          <button
            disabled={busy}
            onClick={() =>
              void command("accept_call", { callId: call.call_id })
            }
          >
            Accept
          </button>
          <button
            className="secondary"
            disabled={busy}
            onClick={() =>
              void command("reject_call", { callId: call.call_id })
            }
          >
            Decline
          </button>
        </div>
      )}
      {call.phase === "outgoing" && (
        <button
          className="danger"
          disabled={busy}
          onClick={() => void command("hang_up_call", { callId: call.call_id })}
        >
          Cancel call
        </button>
      )}
      {call.phase === "active" && (
        <>
          <div className="call-actions">
            <button
              disabled={busy}
              aria-pressed={call.audio_muted}
              onClick={() =>
                void command("set_call_muted", { muted: !call.audio_muted })
              }
            >
              {call.audio_muted ? "Unmute" : "Mute"}
            </button>
            <button
              disabled={busy}
              aria-pressed={call.audio_deafened}
              onClick={() =>
                void command("set_call_deafened", {
                  deafened: !call.audio_deafened,
                })
              }
            >
              {call.audio_deafened ? "Undeafen" : "Deafen"}
            </button>
            {call.kind === "video" && (
              <button
                disabled={busy}
                aria-pressed={call.camera_enabled}
                onClick={() =>
                  void command("set_call_camera", {
                    enabled: !call.camera_enabled,
                  })
                }
              >
                {call.camera_enabled ? "Stop camera" : "Start camera"}
              </button>
            )}
            <button
              className="danger"
              disabled={busy}
              onClick={() =>
                void command("hang_up_call", { callId: call.call_id })
              }
            >
              End call
            </button>
          </div>
          <div className="call-devices">
            <label>
              Microphone
              <select
                disabled={busy}
                value={call.selected_input_id ?? ""}
                onChange={(event) =>
                  void command("select_call_input", {
                    deviceId: event.target.value,
                  })
                }
              >
                <option value="">System default</option>
                {call.input_devices.map((device) => (
                  <option
                    key={device.id}
                    value={device.id}
                    disabled={!device.available || device.suspended}
                  >
                    {device.name}
                    {device.suspended
                      ? " (suspended)"
                      : !device.available
                        ? " (unavailable)"
                        : ""}
                  </option>
                ))}
              </select>
            </label>
            <label>
              Speaker
              <select
                disabled={busy}
                value={call.selected_output_id ?? ""}
                onChange={(event) =>
                  void command("select_call_output", {
                    deviceId: event.target.value,
                  })
                }
              >
                <option value="">System default</option>
                {call.output_devices.map((device) => (
                  <option
                    key={device.id}
                    value={device.id}
                    disabled={!device.available || device.suspended}
                  >
                    {device.name}
                    {device.suspended
                      ? " (suspended)"
                      : !device.available
                        ? " (unavailable)"
                        : ""}
                  </option>
                ))}
              </select>
            </label>
          </div>
        </>
      )}
      {(error || call.error) && (
        <p role="alert" className="error">
          {error || errorMessage(call.error)}
        </p>
      )}
      {call.phase !== "idle" && call.phase !== "active" && (
        <p className="call-hint">
          Chat remains available while the call is connecting.
        </p>
      )}
    </section>
  );
}
