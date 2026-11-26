use serde::Serialize;
use tauri::State;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AliasResponse {
    pub alias: String,
}

fn validated_alias(alias: &str) -> Result<&str, crate::ipc::error::CommandError> {
    let alias = alias.trim();
    if alias.is_empty() {
        return Err(crate::ipc::error::CommandError::ticket(
            "invalid_alias",
            "Alias must not be blank.",
        ));
    }
    if alias.chars().count() > 64 {
        return Err(crate::ipc::error::CommandError::ticket(
            crate::ipc::error::ALIAS_TOO_LONG,
            "Alias must be at most 64 characters.",
        ));
    }
    Ok(alias)
}

/// Trims surrounding whitespace and rejects all-blank input. Length is measured
/// in Unicode scalar values by Rust profile validation (maximum 64).
#[tauri::command]
pub fn set_alias(
    alias: String,
    state: State<'_, crate::identity::IdentityState>,
) -> Result<AliasResponse, crate::ipc::error::CommandError> {
    let alias = validated_alias(&alias)?;
    let result = crate::identity::update_alias(alias.to_owned(), state)
        .map_err(|_| crate::ipc::error::CommandError::internal())?;
    Ok(AliasResponse { alias: result })
}

#[cfg(test)]
mod tests {
    use super::{validated_alias, AliasResponse};

    #[test]
    fn alias_response_serializes_in_camel_case() {
        let response = AliasResponse { alias: "Boru".into() };
        assert_eq!(
            serde_json::to_value(response).unwrap(),
            serde_json::json!({"alias": "Boru"})
        );
    }

    #[test]
    fn alias_limit_counts_unicode_scalar_values() {
        let accepted = "é".repeat(64);
        assert_eq!(accepted.len(), 128, "sample must be multibyte");
        assert_eq!(validated_alias(&accepted).unwrap(), accepted);

        let rejected = "🙂".repeat(65);
        assert!(rejected.len() > 65, "sample must be multibyte");
        let error = validated_alias(&rejected).unwrap_err();
        assert_eq!(error.code, "alias_too_long");
    }

    #[test]
    fn alias_trims_surrounding_whitespace_and_rejects_blank() {
        assert_eq!(validated_alias("  hello  ").unwrap(), "hello");
        assert_eq!(validated_alias(" \t\n ").unwrap_err().code, "invalid_alias");
    }
}
