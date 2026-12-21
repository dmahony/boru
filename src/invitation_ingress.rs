//! Strict ingress for managed room invitations received from external links/files.
use crate::chat_core::protocol::ManagedRoomInvitationV2;
use anyhow::{anyhow, Result};

/// Maximum encoded invitation URI length.
pub const MAX_INVITATION_URI_LEN: usize = 1_100_000;
/// Maximum UTF-8 invitation file length.
pub const MAX_INVITATION_FILE_LEN: usize = 1_100_000;

/// Return one verified invitation's display-only metadata. This does not contain ticket or secret data.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifiedInvitation {
    /// Room owner public-key display string.
    pub owner: String,
    /// Invitation recipient public-key display string.
    pub recipient: String,
    invitation: ManagedRoomInvitationV2,
}

impl VerifiedInvitation {
    /// Consume the verified staged value to obtain the typed invitation for acceptance.
    /// The invitation was cryptographically verified and bound to the selected identity.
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

/// Parse an exact managed invitation payload held in memory and verify it for the selected identity.
///
/// This ingress is intended for bounded stdin handoff; it does not read or create files.
pub fn parse_invitation_payload(
    payload: &str,
    selected_identity: iroh::PublicKey,
) -> Result<VerifiedInvitation> {
    if payload.is_empty() || payload.len() > MAX_INVITATION_FILE_LEN {
        return Err(anyhow!("invitation payload is empty or too large"));
    }
    if payload.contains('\n') || payload.contains('\r') || payload.trim() != payload {
        return Err(anyhow!("invalid invitation payload"));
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
    fn signed_invitation() -> (String, iroh::PublicKey) {
        use crate::authorization::AuthorizationBootstrap;
        use crate::authorization::{AuthorizationAction, AuthorizationEvent, Role};
        use crate::chat_core::protocol::Ticket;
        use crate::TopicId;
        let owner = iroh::SecretKey::from_bytes(&[0x71; 32]);
        let recipient = iroh::SecretKey::from_bytes(&[0x72; 32]);
        let topic = TopicId::from_bytes([0x29; 32]);
        let admission = AuthorizationEvent::sign(
            &owner,
            topic,
            1,
            recipient.public(),
            AuthorizationAction::Admit { role: Role::Member },
        )
        .unwrap();
        let invitation = ManagedRoomInvitationV2 {
            version: 2,
            ticket: Ticket::new(topic, Vec::new()),
            bootstrap: AuthorizationBootstrap::sign(&owner, topic).unwrap(),
            recipient: recipient.public(),
            events: vec![admission],
        }
        .encode()
        .unwrap();
        (invitation, recipient.public())
    }

    #[test]
    fn accepts_verified_v2_and_returns_opaque_staged_value() {
        let (payload, recipient) = signed_invitation();
        let from_payload = parse_invitation_payload(&payload, recipient).unwrap();
        assert_eq!(from_payload.recipient, recipient.fmt_short().to_string());
        assert_eq!(from_payload.into_invitation().recipient, recipient);

        let (payload, recipient) = signed_invitation();
        let encoded = payload.replace(":", "%3A");
        let verified =
            parse_invitation_uri(&format!("boru://invite?ticket={encoded}"), recipient).unwrap();
        assert_eq!(verified.recipient, recipient.fmt_short().to_string());
        assert_eq!(verified.into_invitation().recipient, recipient);
        let (payload, recipient) = signed_invitation();
        let verified = parse_invitation_file("boru-invite", payload.as_bytes(), recipient).unwrap();
        assert_eq!(verified.into_invitation().recipient, recipient);
    }

    #[test]
    fn raw_payload_ingress_rejects_wrong_identity_and_invalid_envelope() {
        let (payload, recipient) = signed_invitation();
        let other = iroh::SecretKey::generate().public();
        assert!(parse_invitation_payload(&payload, other).is_err());
        assert!(parse_invitation_payload("boru-managed2:invalid", recipient).is_err());
        assert!(parse_invitation_payload(&format!(" {payload}"), recipient).is_err());
        assert!(parse_invitation_payload(&format!("{payload}\n"), recipient).is_err());
    }

    #[test]
    fn rejects_legacy_unsigned_and_wrong_identity_payloads() {
        let (payload, recipient) = signed_invitation();
        let other = iroh::SecretKey::generate().public();
        assert!(validate_payload(&payload, other).is_err());
        assert!(validate_payload("boru-managed1:legacy", recipient).is_err());
        assert!(validate_payload("boru1:legacy", recipient).is_err());
        let unsigned_payload = format!("{}AA", ManagedRoomInvitationV2::PREFIX);
        assert!(validate_payload(&unsigned_payload, recipient).is_err());
    }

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
