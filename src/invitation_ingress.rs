//! Strict ingress for managed room invitations received from external links/files.
use crate::chat_core::protocol::ManagedRoomInvitationV2;
use anyhow::{anyhow, Result};

/// Maximum encoded invitation URI length.
pub const MAX_INVITATION_URI_LEN: usize = 1_100_000;
/// Maximum UTF-8 invitation file length.
pub const MAX_INVITATION_FILE_LEN: usize = 1_100_000;

/// Return one verified invitation's display-only metadata. This does not contain ticket or secret data.
#[derive(Debug)]
pub struct VerifiedInvitation {
    /// Room owner public-key display string.
    pub owner: String,
    /// Invitation recipient public-key display string.
    pub recipient: String,
    // Kept private: callers can only consume the cryptographically verified
    // value returned by this module; external payloads are never re-parsed.
    invitation: ManagedRoomInvitationV2,
}

impl VerifiedInvitation {
    /// Consume the validated invitation after the caller's explicit approval.
    /// The typed value includes the already-verified bootstrap ticket.
    pub fn into_invitation(self) -> ManagedRoomInvitationV2 {
        self.invitation
    }
}

/// Parse and cryptographically verify a strict Boru invitation URI.
pub fn parse_invitation_uri(
    input: &str,
    selected_identity: iroh::PublicKey,
) -> Result<VerifiedInvitation> {
    if input.len() > MAX_INVITATION_URI_LEN {
        return Err(anyhow!("invitation URI is too large"));
    }
    let payload = input
        .strip_prefix("boru://invite?")
        .ok_or_else(|| anyhow!("unsupported invitation URI"))?;
    if payload.is_empty() || payload.contains('#') || payload.contains('&') {
        return Err(anyhow!("ambiguous invitation URI"));
    }
    let (key, value) = payload
        .split_once('=')
        .ok_or_else(|| anyhow!("missing invitation ticket"))?;
    if key != "ticket" || value.is_empty() {
        return Err(anyhow!("invalid invitation query"));
    }
    let decoded = strict_percent_decode(value)?;
    validate_payload(&decoded, selected_identity)
}

/// Parse a `.boru-invite` file body and cryptographically verify its payload.
pub fn parse_invitation_file(
    extension: &str,
    bytes: &[u8],
    selected_identity: iroh::PublicKey,
) -> Result<VerifiedInvitation> {
    if extension != "boru-invite" {
        return Err(anyhow!("unsupported invitation file type"));
    }
    if bytes.len() > MAX_INVITATION_FILE_LEN {
        return Err(anyhow!("invitation file is too large"));
    }
    let text = std::str::from_utf8(bytes).map_err(|_| anyhow!("invitation file is not UTF-8"))?;
    let payload = text.strip_suffix('\n').unwrap_or(text);
    if payload.contains('\n') || payload.contains('\r') || payload.trim() != payload {
        return Err(anyhow!("invalid invitation file contents"));
    }
    validate_payload(payload, selected_identity)
}

fn validate_payload(
    payload: &str,
    selected_identity: iroh::PublicKey,
) -> Result<VerifiedInvitation> {
    if !payload.starts_with(ManagedRoomInvitationV2::PREFIX) {
        return Err(anyhow!("unsupported invitation format"));
    }
    let invitation = ManagedRoomInvitationV2::parse(payload)
        .map_err(|_| anyhow!("invitation verification failed"))?;
    if invitation.recipient != selected_identity {
        return Err(anyhow!("invitation is for a different identity"));
    }
    Ok(VerifiedInvitation {
        owner: invitation.bootstrap.owner.fmt_short().to_string(),
        recipient: invitation.recipient.fmt_short().to_string(),
        invitation,
    })
}

fn strict_percent_decode(value: &str) -> Result<String> {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return Err(anyhow!("malformed percent encoding"));
            }
            let hi = hex(bytes[i + 1]).ok_or_else(|| anyhow!("malformed percent encoding"))?;
            let lo = hex(bytes[i + 2]).ok_or_else(|| anyhow!("malformed percent encoding"))?;
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            if bytes[i] == b'+' {
                return Err(anyhow!("ambiguous invitation encoding"));
            }
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| anyhow!("invitation payload is not UTF-8"))
}
fn hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_uri_shape_and_bad_encoding() {
        let key = iroh::SecretKey::generate().public();
        for uri in [
            "boru://other?ticket=x",
            "boru://invite/path?ticket=x",
            "boru://invite?ticket=x&ticket=y",
            "boru://invite?ticket=x&other=y",
            "boru://invite?ticket=%Q0",
            "boru://invite?ticket=x#frag",
        ] {
            assert!(
                parse_invitation_uri(uri, key).is_err(),
                "accepted malformed URI"
            );
        }
    }
    #[test]
    fn rejects_file_format_and_extension() {
        let key = iroh::SecretKey::generate().public();
        assert!(parse_invitation_file("txt", b"boru-managed2:abc", key).is_err());
        assert!(parse_invitation_file("boru-invite", b"boru-managed2:abc\n\n", key).is_err());
        assert!(parse_invitation_file("boru-invite", b"boru-managed2:\xff", key).is_err());
    }
}
