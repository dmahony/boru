//! Strict ingress and staged-confirmation lifecycle for managed room invitations.
use crate::chat_core::protocol::ManagedRoomInvitationV2;
use anyhow::{anyhow, Result};

/// Maximum encoded invitation input length.
pub const MAX_INVITATION_URI_LEN: usize = 1_100_000;
/// Maximum UTF-8 invitation file length.
pub const MAX_INVITATION_FILE_LEN: usize = 1_100_000;

/// Safe display details for a validated, staged invitation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InvitationDetails {
    /// Short room/topic identity (not a ticket or discovery secret).
    pub room: String,
    /// Room owner public-key display string.
    pub owner: String,
    /// Invitation recipient public-key display string.
    pub recipient: String,
}

/// A validated invitation held privately until explicit confirmation.
///
/// Its contents (including ticket and discovery data) are deliberately not
/// exposed. Dropping it is cancellation and has no room or membership effects.
pub struct StagedInvitation {
    invitation: ManagedRoomInvitationV2,
    details: InvitationDetails,
}

impl std::fmt::Debug for StagedInvitation {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("StagedInvitation")
            .field("details", &self.details)
            .finish_non_exhaustive()
    }
}

impl StagedInvitation {
    /// Safe metadata suitable for rendering in a confirmation UI.
    pub fn details(&self) -> &InvitationDetails {
        &self.details
    }

    /// Affirmatively confirm and obtain the verified invitation for the join path.
    pub fn confirm(self) -> ManagedRoomInvitationV2 {
        self.invitation
    }

    /// Reject/cancel the staged invitation. No room is joined or membership changed.
    pub fn cancel(self) {}
}

/// Parse and cryptographically verify a raw V2 invitation for the selected identity.
pub fn stage_invitation_text(
    input: &str,
    selected_identity: iroh::PublicKey,
) -> Result<StagedInvitation> {
    if input.len() > MAX_INVITATION_URI_LEN {
        return Err(anyhow!("invitation text is too large"));
    }
    stage_payload(input, selected_identity)
}

/// Parse and cryptographically verify a strict Boru invitation URI for the selected identity.
pub fn stage_invitation_uri(
    input: &str,
    selected_identity: iroh::PublicKey,
) -> Result<StagedInvitation> {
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
    stage_payload(&decoded, selected_identity)
}

/// Parse a `.boru-invite` file body for the currently selected identity.
pub fn stage_invitation_file(
    extension: &str,
    bytes: &[u8],
    selected_identity: iroh::PublicKey,
) -> Result<StagedInvitation> {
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
    stage_payload(payload, selected_identity)
}

fn stage_payload(payload: &str, selected_identity: iroh::PublicKey) -> Result<StagedInvitation> {
    if !payload.starts_with(ManagedRoomInvitationV2::PREFIX) {
        return Err(anyhow!("unsupported invitation format"));
    }
    let invitation = ManagedRoomInvitationV2::parse(payload)
        .map_err(|_| anyhow!("invitation verification failed"))?;
    if invitation.recipient != selected_identity {
        return Err(anyhow!("invitation is for a different identity"));
    }
    let details = InvitationDetails {
        room: invitation.ticket.topic.fmt_short().to_string(),
        owner: invitation.bootstrap.owner.fmt_short().to_string(),
        recipient: invitation.recipient.fmt_short().to_string(),
    };
    Ok(StagedInvitation {
        invitation,
        details,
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
    fn rejects_uri_shape_and_wrong_identity() {
        let key = iroh::SecretKey::generate().public();
        for uri in [
            "boru://other?ticket=x",
            "boru://invite/path?ticket=x",
            "boru://invite?ticket=x&y=z",
            "boru://invite?ticket=%Q0",
        ] {
            assert!(stage_invitation_uri(uri, key).is_err());
        }
    }
}
