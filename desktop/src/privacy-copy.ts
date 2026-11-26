import { t } from "./i18n";

/** Shared locale-backed copy consumed by IdentityGate and privacy onboarding. */
export const privacyCopy = {
  title: () => t("onboarding.privacy.title"),
  intro: () => t("onboarding.privacy.intro"),
  network: () => t("onboarding.privacy.network"),
  storage: () => t("onboarding.privacy.storage"),
  relay: () => t("onboarding.privacy.relay"),
  continue: () => t("onboarding.privacy.continue"),
  identity: () => t("onboarding.privacy.identity"),
  link: () => t("onboarding.privacy.privacy_link"),
  hide: () => t("onboarding.privacy.hide"),
};
