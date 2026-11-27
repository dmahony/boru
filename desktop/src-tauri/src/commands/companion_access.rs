//! Stable IPC contract for companion invitation and claim operations.
//!
//! These DTOs deliberately contain no credentials, claim secrets, or raw
//! manager/store error strings. The encoded invitation is the sole approved
//! secret-bearing field and is returned only by invitation creation.

use serde::{Deserialize, Serialize};

/// Request to create an invitation for a companion device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateInvitationRequest {
    /// Requested invitation lifetime in seconds.
    pub expires_in_seconds: u64,
}

/// Newly created invitation. `invitation_payload` is an opaque secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateInvitationResponse {
    /// Opaque encoded invitation payload; treat as a bearer secret.
    pub invitation_payload: String,
    /// Expiry timestamp in Unix milliseconds.
    pub expires_at_ms: u64,
}

/// Request to inspect the status of a claim for an invitation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClaimStatusRequest {
    /// Non-secret invitation identifier, represented as lowercase hex.
    pub invitation_id: String,
}

/// Current state of an invitation claim; contains no claim credential.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClaimStatusResponse {
    /// Whether a device is awaiting approval.
    pub pending: bool,
    /// User-facing device label when a claim is pending.
    pub device_name: Option<String>,
}

/// Request to approve a pending device claim.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApproveCompanionRequest {
    /// Non-secret invitation identifier, represented as lowercase hex.
    pub invitation_id: String,
    /// Authenticated device identifier, represented as lowercase hex.
    pub device_id: String,
}

/// Result of approving and durably registering a companion device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApproveCompanionResponse {
    /// Durable registration identifier, represented as lowercase hex.
    pub registration_id: String,
}

/// Request to deny a pending device claim.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DenyCompanionRequest {
    /// Non-secret invitation identifier, represented as lowercase hex.
    pub invitation_id: String,
    /// Authenticated device identifier, represented as lowercase hex.
    pub device_id: String,
}

/// Result of denying a pending claim.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DenyCompanionResponse {
    /// True when the pending claim was removed.
    pub denied: bool,
}

/// Safe, stable error categories for companion access commands.
///
/// Variants intentionally carry no underlying error text, identifiers, or
/// secret material, making serialization deterministic and suitable for IPC.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompanionAccessErrorCode {
    InvalidRequest,
    InvitationUnavailable,
    ClaimUnavailable,
    NotAuthorized,
    PolicyRejected,
    PersistenceFailed,
    ManagerUnavailable,
    Internal,
}

/// Typed error returned by companion access handlers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompanionAccessError {
    pub code: CompanionAccessErrorCode,
}

impl CompanionAccessError {
    /// Construct a safe error from its stable public category.
    pub const fn new(code: CompanionAccessErrorCode) -> Self {
        Self { code }
    }

    /// Map manager failures without retaining implementation messages.
    pub fn from_manager(error: &boru_core::companion_protocol::CompanionLinkError) -> Self {
        use boru_core::companion_protocol::CompanionLinkError as ManagerError;
        let code = match error {
            ManagerError::Disabled => CompanionAccessErrorCode::ManagerUnavailable,
            ManagerError::Expired | ManagerError::InvalidInvitation => {
                CompanionAccessErrorCode::InvitationUnavailable
            }
            ManagerError::Rejected => CompanionAccessErrorCode::PolicyRejected,
            ManagerError::UnknownClaim => CompanionAccessErrorCode::ClaimUnavailable,
            ManagerError::Persistence => CompanionAccessErrorCode::PersistenceFailed,
        };
        Self { code }
    }

    /// Map policy denials without exposing internal policy or identity details.
    pub const fn policy_rejected() -> Self {
        Self::new(CompanionAccessErrorCode::PolicyRejected)
    }

    /// Map store failures without retaining SQL or database error text.
    pub const fn persistence_failed() -> Self {
        Self::new(CompanionAccessErrorCode::PersistenceFailed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_json_is_stable_and_contains_no_error_details() {
        let error = CompanionAccessError::from_manager(
            &boru_core::companion_protocol::CompanionLinkError::Persistence,
        );
        assert_eq!(
            serde_json::to_string(&error).unwrap(),
            r#"{"code":"persistence_failed"}"#
        );
        let decoded: CompanionAccessError =
            serde_json::from_str(r#"{"code":"persistence_failed"}"#).unwrap();
        assert_eq!(decoded, error);
    }

    #[test]
    fn only_invitation_creation_response_contains_payload_field() {
        let response = CreateInvitationResponse {
            invitation_payload: "opaque-secret".into(),
            expires_at_ms: 123,
        };
        let json = serde_json::to_value(response).unwrap();
        assert_eq!(json["invitationPayload"], "opaque-secret");
        assert!(json.get("secret").is_none());
    }
}
