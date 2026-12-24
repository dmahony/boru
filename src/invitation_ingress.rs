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

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "writes protected disposable fixtures for native BRT-057 acceptance"]
    fn write_native_acceptance_fixtures_for_selected_public_key() {
        use crate::authorization::{
            AuthorizationAction, AuthorizationBootstrap, AuthorizationEvent, Role,
        };
        use crate::chat_core::protocol::{
            ManagedRoomInvitation, ManagedRoomInvitationV2, RoomInviteV2, Ticket,
        };
        use crate::discovery_secret::DiscoverySecret;
        use crate::TopicId;
        use std::io::Write;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        use std::path::{Path, PathBuf};

        fn write_private(path: &Path, bytes: &[u8]) {
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(path)
                .expect("create new protected acceptance fixture");
            file.write_all(bytes)
                .expect("write protected acceptance fixture");
            file.sync_all().expect("sync protected acceptance fixture");
            assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        }

        fn signed_v2(
            owner: &iroh::SecretKey,
            topic: TopicId,
            recipient: iroh::PublicKey,
        ) -> String {
            let admission = AuthorizationEvent::sign(
                owner,
                topic,
                1,
                recipient,
                AuthorizationAction::Admit { role: Role::Member },
            )
            .expect("sign test-only admission");
            ManagedRoomInvitationV2 {
                version: 2,
                ticket: Ticket::new(topic, Vec::new()),
                bootstrap: AuthorizationBootstrap::sign(owner, topic)
                    .expect("sign test-only bootstrap"),
                recipient,
                events: vec![admission],
            }
            .encode()
            .expect("encode recipient-bound test invitation")
        }

        fn write_pair(directory: &Path, name: &str, payload: &str) {
            write_private(
                &directory.join(format!("{name}.boru-invite")),
                payload.as_bytes(),
            );
            let uri = format!("boru://invite?ticket={}", payload.replace(':', "%3A"));
            write_private(&directory.join(format!("{name}.uri")), uri.as_bytes());
        }

        let recipient_file = std::env::var_os("BORU_TEST_RECIPIENT_FILE")
            .expect("BORU_TEST_RECIPIENT_FILE must name a protected public-key file");
        let output_directory = PathBuf::from(
            std::env::var_os("BORU_TEST_FIXTURE_DIR")
                .expect("BORU_TEST_FIXTURE_DIR must name the isolated fixture directory"),
        );
        assert!(output_directory.is_absolute());
        assert!(output_directory
            .to_string_lossy()
            .starts_with("/media/4TBA/boru-build/brt057-run"));
        std::fs::create_dir_all(&output_directory).expect("create isolated fixture directory");
        std::fs::set_permissions(&output_directory, std::fs::Permissions::from_mode(0o700))
            .expect("restrict isolated fixture directory");

        let recipient_text =
            std::fs::read_to_string(recipient_file).expect("read recipient public key only");
        let recipient = recipient_text
            .trim()
            .parse::<iroh::PublicKey>()
            .expect("parse selected public key");
        let mut owner_bytes = [0u8; 32];
        let mut topic_bytes = [0u8; 32];
        getrandom::fill(&mut owner_bytes).expect("obtain ephemeral owner key bytes");
        getrandom::fill(&mut topic_bytes).expect("obtain test-only topic bytes");
        let owner = iroh::SecretKey::from_bytes(&owner_bytes);
        owner_bytes.fill(0);
        let topic = TopicId::from_bytes(topic_bytes);
        write_private(&output_directory.join("test-topic.bin"), topic.as_bytes());

        let valid = signed_v2(&owner, topic, recipient);
        assert!(parse_invitation_file("boru-invite", valid.as_bytes(), recipient).is_ok());
        let valid_uri = format!("boru://invite?ticket={}", valid.replace(':', "%3A"));
        assert!(parse_invitation_uri(&valid_uri, recipient).is_ok());
        write_pair(&output_directory, "valid", &valid);

        let mut other_bytes = [0u8; 32];
        getrandom::fill(&mut other_bytes).expect("obtain wrong-recipient test key bytes");
        let other_recipient = iroh::SecretKey::from_bytes(&other_bytes).public();
        other_bytes.fill(0);
        assert_ne!(other_recipient, recipient);
        let wrong_recipient = signed_v2(&owner, topic, other_recipient);
        assert!(
            parse_invitation_file("boru-invite", wrong_recipient.as_bytes(), recipient).is_err()
        );
        let wrong_uri = format!(
            "boru://invite?ticket={}",
            wrong_recipient.replace(':', "%3A")
        );
        assert!(parse_invitation_uri(&wrong_uri, recipient).is_err());
        write_pair(&output_directory, "wrong-recipient", &wrong_recipient);

        let legacy_managed = ManagedRoomInvitation {
            version: 1,
            ticket: Ticket::new(topic, Vec::new()),
            bootstrap: AuthorizationBootstrap::sign(&owner, topic)
                .expect("sign legacy test bootstrap"),
        }
        .encode()
        .expect("encode legacy managed test invitation");
        assert!(
            parse_invitation_file("boru-invite", legacy_managed.as_bytes(), recipient).is_err()
        );
        write_pair(&output_directory, "legacy-managed1", &legacy_managed);

        let legacy_boru1 =
            RoomInviteV2::new(topic, DiscoverySecret::from_bytes([0u8; 32])).encode();
        assert!(parse_invitation_file("boru-invite", legacy_boru1.as_bytes(), recipient).is_err());
        write_pair(&output_directory, "legacy-boru1", &legacy_boru1);

        let unsigned_ticket = Ticket::new(topic, Vec::new()).to_string();
        assert!(
            parse_invitation_file("boru-invite", unsigned_ticket.as_bytes(), recipient).is_err()
        );
        write_pair(&output_directory, "unsigned-ticket", &unsigned_ticket);

        println!(
            "fixture_count=11 recipient_short={} directory={}",
            recipient.fmt_short(),
            output_directory.display()
        );
    }

    #[test]
    fn accepts_verified_v2_and_returns_opaque_staged_value() {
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
            "boru://invite?ticket=x=extra",
            "boru://invite?ticket=%",
            "boru://invite?ticket=%00",
            "boru://invite?ticket=x&",
            "boru://invite?ticket=x&ticket=y",
        ] {
            assert!(
                parse_invitation_uri(uri, key).is_err(),
                "accepted malformed URI: {uri}"
            );
        }
        assert!(parse_invitation_uri(
            &format!(
                "boru://invite?ticket={}",
                "A".repeat(MAX_INVITATION_URI_LEN)
            ),
            key
        )
        .is_err());
    }
    #[test]
    fn rejects_file_format_and_extension() {
        let key = iroh::SecretKey::generate().public();
        assert!(parse_invitation_file("txt", b"boru-managed2:abc", key).is_err());
        assert!(parse_invitation_file("boru-invite", b"boru-managed2:abc\n\n", key).is_err());
        assert!(parse_invitation_file("boru-invite", b"boru-managed2:\xff", key).is_err());
        assert!(parse_invitation_file("boru-invite", b" boru-managed2:abc", key).is_err());
        assert!(parse_invitation_file("boru-invite", b"boru-managed2:abc\r\n", key).is_err());
        assert!(
            parse_invitation_file("boru-invite", b"boru-managed2:a\nboru-managed2:b", key).is_err()
        );
        assert!(parse_invitation_file(
            "boru-invite",
            &vec![b'A'; MAX_INVITATION_FILE_LEN + 1],
            key
        )
        .is_err());
    }
}
