use crate::{parse_invitation_file, parse_invitation_uri, InvitationStaging};
use boru_core::invitation_ingress::VerifiedInvitation;
use serde_json::Value;

fn signed_invitation() -> (String, iroh::PublicKey) {
    use boru_core::authorization::{AuthorizationAction, AuthorizationBootstrap, AuthorizationEvent, Role};
    use boru_core::chat_core::protocol::{ManagedRoomInvitationV2, Ticket};
    use boru_core::TopicId;

    let owner = iroh::SecretKey::from_bytes(&[0x71; 32]);
    let recipient = iroh::SecretKey::from_bytes(&[0x72; 32]);
    let topic = TopicId::from_bytes([0x29; 32]);
    let admission = AuthorizationEvent::sign(&owner, topic, 1, recipient.public(), AuthorizationAction::Admit { role: Role::Member }).expect("sign admission event");
    let encoded = ManagedRoomInvitationV2 {
        version: 2,
        ticket: Ticket::new(topic, Vec::new()),
        bootstrap: AuthorizationBootstrap::sign(&owner, topic).expect("sign bootstrap"),
        recipient: recipient.public(), events: vec![admission],
    }.encode().expect("encode valid invitation");
    (encoded, recipient.public())
}

fn sensitive_verified_value() -> VerifiedInvitation {
    let (payload, recipient) = signed_invitation();
    parse_invitation_uri(&format!("boru://invite?ticket={}", payload.replace(':', "%3A")), recipient).expect("shared ingress verifies fixture")
}

#[test]
fn staging_exposes_safe_metadata_and_consumes_verified_value_once() {
    let mut staging = InvitationStaging::default();
    let verified = sensitive_verified_value();
    let owner = verified.owner.clone();
    let metadata = staging.stage(verified);

    assert_eq!(metadata.owner, owner);
    assert_eq!(metadata.room_id, "2929292929292929292929292929292929292929292929292929292929292929");
    assert!(!metadata.id.is_empty());

    let serialized = serde_json::to_value(&metadata).expect("serialize safe confirmation metadata");
    let Value::Object(fields) = serialized else { panic!("metadata is an object") };
    assert_eq!(fields.len(), 3);
    assert!(fields.keys().all(|field| matches!(field.as_str(), "id" | "roomId" | "owner")));
    let rendered = fields.values().map(Value::to_string).collect::<String>();
    assert!(!rendered.contains("boru-managed2:"), "confirmation leaked ticket payload");
    assert!(!rendered.contains("discovery"), "confirmation leaked discovery secret");

    let consumed = staging.confirm(&metadata.id).expect("first confirmation consumes value");
    assert_eq!(consumed.owner, owner);
    assert_eq!(consumed.into_invitation().recipient, iroh::SecretKey::from_bytes(&[0x72; 32]).public());
    assert!(staging.confirm(&metadata.id).is_none(), "staged value must not be consumed twice");
}

#[test]
fn stale_and_mismatched_ids_fail_closed_without_consuming_other_invites() {
    let mut staging = InvitationStaging::default();
    let first = staging.stage(sensitive_verified_value());
    let second = staging.stage(sensitive_verified_value());

    assert!(staging.confirm("stale-or-unknown-id").is_none(), "unknown IDs must fail closed");
    assert!(staging.confirm(&format!("{}-mismatch", first.id)).is_none(), "mismatched IDs must fail closed");
    let pending = staging.pending_metadata();
    assert_eq!(pending.len(), 2, "failed ID lookups must not consume any staged invite");
    assert!(pending.iter().any(|item| item.id == first.id));
    assert!(pending.iter().any(|item| item.id == second.id));

    assert!(staging.confirm(&first.id).is_some());
    assert!(staging.confirm(&first.id).is_none(), "a consumed identifier cannot be reused");
    assert!(staging.confirm(&second.id).is_some(), "a different valid identifier remains usable");
}

#[test]
fn accepted_uri_and_file_staging_paths_use_shared_ingress() {
    let (payload, recipient) = signed_invitation();
    let uri = format!("boru://invite?ticket={}", payload.replace(':', "%3A"));
    let from_uri = parse_invitation_uri(&uri, recipient).expect("valid URI through shared ingress");
    let from_file = parse_invitation_file("boru-invite", payload.as_bytes(), recipient).expect("valid file through shared ingress");
    let mut staging = InvitationStaging::default();
    let uri_meta = staging.stage(from_uri);
    let file_meta = staging.stage(from_file);
    assert_ne!(uri_meta.id, file_meta.id);
    assert!(staging.confirm(&uri_meta.id).is_some());
    assert!(staging.confirm(&file_meta.id).is_some());
}
