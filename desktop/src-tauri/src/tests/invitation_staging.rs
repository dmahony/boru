use crate::{
    parse_invitation_file, parse_invitation_uri, should_route_single_instance_argument,
    InvitationStaging,
};
use boru_core::invitation_ingress::VerifiedInvitation;
use serde_json::Value;

fn signed_invitation() -> (String, iroh::PublicKey) {
    use boru_core::authorization::{
        AuthorizationAction, AuthorizationBootstrap, AuthorizationEvent, Role,
    };
    use boru_core::chat_core::protocol::{ManagedRoomInvitationV2, Ticket};
    use boru_core::TopicId;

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
    .expect("sign admission event");
    let encoded = ManagedRoomInvitationV2 {
        version: 2,
        ticket: Ticket::new(topic, Vec::new()),
        bootstrap: AuthorizationBootstrap::sign(&owner, topic).expect("sign bootstrap"),
        recipient: recipient.public(),
        events: vec![admission],
    }
    .encode()
    .expect("encode valid invitation");
    (encoded, recipient.public())
}

fn sensitive_verified_value() -> VerifiedInvitation {
    let (payload, recipient) = signed_invitation();
    parse_invitation_uri(
        &format!("boru://invite?ticket={}", payload.replace(':', "%3A")),
        recipient,
    )
    .expect("shared ingress verifies fixture")
}

#[test]
fn staging_exposes_safe_metadata_and_consumes_verified_value_once() {
    let mut staging = InvitationStaging::default();
    let verified = sensitive_verified_value();
    let owner = verified.owner.clone();
    let metadata = staging.stage(verified);

    assert_eq!(metadata.owner, owner);
    assert_eq!(
        metadata.room_id,
        "2929292929292929292929292929292929292929292929292929292929292929"
    );
    assert!(!metadata.id.is_empty());

    let serialized = serde_json::to_value(&metadata).expect("serialize safe confirmation metadata");
    let Value::Object(fields) = serialized else {
        panic!("metadata is an object")
    };
    assert_eq!(fields.len(), 3);
    assert!(fields
        .keys()
        .all(|field| matches!(field.as_str(), "id" | "roomId" | "owner")));
    let rendered = fields.values().map(Value::to_string).collect::<String>();
    assert!(
        !rendered.contains("boru-managed2:"),
        "confirmation leaked ticket payload"
    );
    assert!(
        !rendered.contains("discovery"),
        "confirmation leaked discovery secret"
    );

    let consumed = staging
        .confirm(&metadata.id)
        .expect("first confirmation consumes value");
    assert_eq!(consumed.owner, owner);
    assert_eq!(
        consumed.into_invitation().recipient,
        iroh::SecretKey::from_bytes(&[0x72; 32]).public()
    );
    assert!(
        staging.confirm(&metadata.id).is_none(),
        "staged value must not be consumed twice"
    );
}

#[test]
fn accepted_uri_and_file_staging_paths_use_shared_ingress() {
    let (payload, recipient) = signed_invitation();
    let uri = format!("boru://invite?ticket={}", payload.replace(':', "%3A"));
    let from_uri = parse_invitation_uri(&uri, recipient).expect("valid URI through shared ingress");
    let from_file = parse_invitation_file("boru-invite", payload.as_bytes(), recipient)
        .expect("valid file through shared ingress");
    let mut staging = InvitationStaging::default();
    let uri_meta = staging.stage(from_uri);
    let file_meta = staging.stage(from_file);
    assert_ne!(uri_meta.id, file_meta.id);
    assert!(staging.confirm(&uri_meta.id).is_some());
    assert!(staging.confirm(&file_meta.id).is_some());
}

#[test]
fn rejected_uri_and_file_cases_never_create_staged_actions() {
    let (payload, recipient) = signed_invitation();
    let valid_uri = format!("boru://invite?ticket={}", payload.replace(':', "%3A"));
    let mut invalid_uris = vec![
        "boru://invite?ticket=x&ticket=y".to_string(),
        "boru://invite?ticket=x&unknown=y".to_string(),
        "boru://invite?ticket=%Q0".to_string(),
        "boru://invite?ticket=x#fragment".to_string(),
        "boru://invite?ticket=x".to_string(),
        "boru://invite?ticket=x".to_string() + &"A".repeat(1_100_000),
    ];
    invalid_uris.push(format!("boru://invite?ticket={}", "x".repeat(1_100_001)));

    let staging = InvitationStaging::default();
    for (index, uri) in invalid_uris.iter().enumerate() {
        assert!(
            parse_invitation_uri(uri, recipient).is_err(),
            "URI case {index} accepted"
        );
        assert!(
            staging.pending_metadata().is_empty(),
            "URI case {index} created an action"
        );
    }

    let other = iroh::SecretKey::generate().public();
    let file_cases: Vec<(&str, Vec<u8>)> = vec![
        ("boru-invite", b"boru-managed1:legacy".to_vec()),
        ("boru-invite", b"boru1:legacy".to_vec()),
        ("boru-invite", b"unsigned-ticket".to_vec()),
        ("boru-invite", vec![0xff, 0xfe]),
        (
            "boru-invite",
            b"boru-managed2:one\\nboru-managed2:two".to_vec(),
        ),
        ("boru-invite", vec![b'A'; 1_100_001]),
        ("txt", payload.as_bytes().to_vec()),
    ];
    for (index, (extension, bytes)) in file_cases.iter().enumerate() {
        assert!(
            parse_invitation_file(extension, bytes, recipient).is_err(),
            "file case {index} accepted"
        );
        assert!(
            staging.pending_metadata().is_empty(),
            "file case {index} created an action"
        );
    }
    assert!(
        parse_invitation_uri(&valid_uri, other).is_err(),
        "wrong-identity URI accepted"
    );
    assert!(
        parse_invitation_file("boru-invite", payload.as_bytes(), other).is_err(),
        "wrong-identity file accepted"
    );
    assert!(
        staging.pending_metadata().is_empty(),
        "wrong-identity inputs created an action"
    );
}

#[test]
fn consumed_staged_action_cannot_be_replayed() {
    let mut staging = InvitationStaging::default();
    let metadata = staging.stage(sensitive_verified_value());
    assert_eq!(staging.pending_metadata().len(), 1);
    assert!(staging.confirm(&metadata.id).is_some());
    assert!(staging.pending_metadata().is_empty());
    assert!(
        staging.confirm(&metadata.id).is_none(),
        "replay must not produce another action"
    );
    assert!(staging.pending_metadata().is_empty());
}

#[test]
fn single_instance_routes_files_but_leaves_urls_to_deep_link_plugin() {
    assert!(!should_route_single_instance_argument("boru://invite"));
    assert!(!should_route_single_instance_argument("BORU://invite"));
    assert!(should_route_single_instance_argument(
        "/run/test-room.boru-invite"
    ));
    assert!(should_route_single_instance_argument("/run/unrelated.txt"));
}
