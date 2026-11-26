import { privacyCopy } from "./privacy-copy";

export function PrivacyInformation({ onContinue }: { onContinue?: () => void }) {
  return <section className="privacy-onboarding" aria-labelledby="privacy-onboarding-title">
    <h2 id="privacy-onboarding-title">{privacyCopy.title()}</h2>
    <p>{privacyCopy.intro()}</p>
    <ul>
      <li>{privacyCopy.network()}</li>
      <li>{privacyCopy.storage()}</li>
      <li>{privacyCopy.relay()}</li>
    </ul>
    {onContinue && <button onClick={onContinue}>{privacyCopy.continue()}</button>}
  </section>;
}
