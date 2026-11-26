import { useRef } from "react";
import { onboardingFlow } from "./onboardingFlow";
import { onboardingStore } from "./onboardingStore";
import { t } from "./i18n";

export function PrivacyInformation({ onContinue, onExit = () => window.close() }: { onContinue?: () => void; onExit?: () => void } = {}) {
  const completionStarted = useRef(false);
  const complete = () => {
    if (completionStarted.current) return;
    completionStarted.current = true;
    if (onContinue) onContinue();
    else onboardingFlow.complete();
  };

  return <main className="privacy-onboarding" aria-labelledby="privacy-onboarding-title">
    <section className="privacy-card">
      <h1 id="privacy-onboarding-title">{t("onboarding.privacy.title")}</h1>
      <p>{t("onboarding.privacy.intro")}</p>
      <ul>
        <li>{t("onboarding.privacy.network")}</li>
        <li>{t("onboarding.privacy.storage")}</li>
        <li>{t("onboarding.privacy.relay")}</li>
      </ul>
      <button onClick={() => { onboardingStore.acknowledgePrivacy(true); complete(); }}>{t("onboarding.privacy.continue")}</button>
      <button onClick={() => void onboardingFlow.cancel(
        () => window.confirm("Discard your onboarding progress and exit Boru?"),
        onExit,
      )}>Cancel</button>
    </section>
  </main>;
}
