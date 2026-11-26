import { useRef } from "react";
import { onboardingFlow } from "./onboardingFlow";
import { t } from "./i18n";

export function PrivacyInformation({ onContinue }: { onContinue?: () => void } = {}) {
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
      <button onClick={complete}>{t("onboarding.privacy.continue")}</button>
    </section>
  </main>;
}
