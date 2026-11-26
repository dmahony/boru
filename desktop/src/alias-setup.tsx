import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { onboardingFlow } from "./onboardingFlow";
import { onboardingStore, useOnboardingStore } from "./onboardingStore";

export type AliasErrorCode = "alias_invalid_chars" | "alias_too_long" | "alias_too_short" | "alias_reserved" | "alias_taken" | "internal";

export function normalizeAlias(input: string): string {
  return input.trim().split(/\s+/u).filter(Boolean).join(" ");
}

export function validateAlias(input: string): AliasErrorCode | null {
  const alias = normalizeAlias(input);
  const length = [...alias].length;
  if (!length) return "alias_too_short";
  if (length > 32) return "alias_too_long";
  if (![...alias].some(char => /[\p{L}\p{N}]/u.test(char)) || [...alias].some(char => !/[\p{L}\p{N} ._-]/u.test(char))) return "alias_invalid_chars";
  if (["system", "admin", "administrator", "boru", "root", "support", "security", "moderation", "moderator", "official", "help", "me", "you", "everyone", "all", "here", "channel", "group", "server", "relay"].some(word => alias.toLowerCase() === word)) return "alias_reserved";
  return null;
}

const errorCopy: Record<AliasErrorCode, string> = {
  alias_invalid_chars: "Use letters, numbers, spaces, hyphens, underscores, or periods.",
  alias_too_long: "Alias must be 32 characters or fewer.",
  alias_too_short: "Enter an alias to continue.",
  alias_reserved: "That alias is reserved. Choose another.",
  alias_taken: "That alias is already in use. Choose another.",
  internal: "Unable to save alias. Please try again.",
};
function knownError(cause: unknown): AliasErrorCode {
  if (typeof cause === "object" && cause !== null && "code" in cause) {
    const code = (cause as { code?: unknown }).code;
    if (typeof code === "string" && code in errorCopy) return code as AliasErrorCode;
  }
  return "internal";
}

export function AliasSetup({ onExit = () => {} }: { onExit?: () => void } = {}) {
  const draft = useOnboardingStore(state => state.alias);
  const [input, setInput] = useState(draft);
  const [error, setError] = useState<AliasErrorCode | null>(null);
  const [saved, setSaved] = useState(false);
  const [busy, setBusy] = useState(false);
  function updateInput(value: string) {
    setInput(value);
    onboardingStore.setAlias(value);
    setError(null);
    setSaved(false);
  }
  function cancel() {
    void onboardingFlow.cancel(() => window.confirm("Discard your onboarding progress and exit?"), onExit);
  }
  async function submit(event: React.FormEvent) {
    event.preventDefault();
    const alias = normalizeAlias(input);
    const invalid = validateAlias(alias);
    setSaved(false);
    if (invalid) { setError(invalid); return; }
    setBusy(true); setError(null);
    try {
      await invoke<string>("set_alias", { alias });
      setInput(alias); setSaved(true);
    } catch (cause) {
      // Only stable, allow-listed backend codes are rendered; raw IPC errors may contain sensitive details.
      setError(knownError(cause));
    } finally { setBusy(false); }
  }
  const validation = input ? validateAlias(input) : null;
  return <section className="alias-setup" aria-labelledby="alias-heading">
    <h2 id="alias-heading">Choose your alias</h2>
    <p>Your alias is the name other people see in Boru. You can change it later.</p>
    <form onSubmit={submit} noValidate>
      <label htmlFor="identity-alias">Alias</label>
      <input id="identity-alias" name="alias" autoComplete="nickname" maxLength={128} value={input} onChange={event => updateInput(event.target.value)} aria-invalid={Boolean(error || validation)} aria-describedby="alias-guidance alias-feedback" />
      <small id="alias-guidance">1–32 characters. Letters and numbers may be combined with spaces, hyphens, underscores, and periods.</small>
      <button type="submit" disabled={busy || Boolean(validation)}>{busy ? "Saving…" : "Save alias"}</button>
      <button type="button" onClick={cancel}>Cancel</button>
      <p id="alias-feedback" role={error || validation ? "alert" : "status"} aria-live="polite">{error ? errorCopy[error] : saved ? "Alias saved." : validation ? errorCopy[validation] : ""}</p>
    </form>
  </section>;
}
