use serde::Serialize;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OnboardingPrivacyInfo {
    pub title: &'static str,
    pub body: &'static str,
}

/// Static approved source wording; this command performs no I/O or side effects.
#[tauri::command]
pub fn get_onboarding_privacy_info() -> OnboardingPrivacyInfo {
    OnboardingPrivacyInfo {
        title: "Private. Peer-to-peer. No central servers.",
        body: "Private. Peer-to-peer. No central servers.",
    }
}
