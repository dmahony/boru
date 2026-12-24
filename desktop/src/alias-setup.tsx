import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { exitOnboarding } from "./onboardingFlow";
import { ALIAS_ERROR_COPY, aliasErrorCode, normalizeAlias, onboardingStore, useOnboardingStore, validateAlias, type AliasErrorCode } from "./onboardingStore";
export { normalizeAlias, validateAlias } from "./onboardingStore";

export function AliasSetup({ onExit = () => {}, onContinue }: { onExit?: () => void; onContinue?: () => void } = {}) {
  const input = useOnboardingStore(state => state.alias);
  const [error, setError] = useState<AliasErrorCode | null>(null);
  const [saved, setSaved] = useState(false);
  const [busy, setBusy] = useState(false);
  function updateInput(value: string) {
    onboardingStore.setAlias(value);
    setError(null);
    setSaved(false);
  }
  function cancel() {
    void exitOnboarding(onExit);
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
      onboardingStore.setAlias(alias); onboardingStore.setValidation("alias", "valid"); setSaved(true); onContinue?.();
    } catch (cause) {
      // Only stable, allow-listed backend codes are rendered; raw IPC errors may contain sensitive details.
      setError(aliasErrorCode(cause));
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
      <p id="alias-feedback" role={error || validation ? "alert" : "status"} aria-live="polite">{error ? ALIAS_ERROR_COPY[error] : saved ? "Alias saved." : validation ? ALIAS_ERROR_COPY[validation] : ""}</p>
    </form>
  </section>;
}
