use serde::Serialize;

#[derive(Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct OnboardingPrivacyInfo {
    pub title: &'static str,
    pub body: &'static str,
}

/// Returns the approved static onboarding copy without initializing networking.
#[tauri::command]
pub fn get_onboarding_privacy_info() -> OnboardingPrivacyInfo {
    OnboardingPrivacyInfo {
        title: "Welcome to Boru Chat",
        body: "This app connects you directly to other people — no central servers involved. Messages are private and peer-to-peer.",
    }
}

#[cfg(test)]
mod tests {
    use super::get_onboarding_privacy_info;

    #[test]
    fn returns_approved_copy_verbatim() {
        let value = serde_json::to_value(get_onboarding_privacy_info()).unwrap();
        assert_eq!(value["title"], "Welcome to Boru Chat");
        assert_eq!(value["body"], "This app connects you directly to other people — no central servers involved. Messages are private and peer-to-peer.");
    }
}
