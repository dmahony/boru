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

fn signed_invitation_for(
    recipient: iroh::PublicKey,
    topic: boru_core::TopicId,
    bootstrap_peers: Vec<iroh::EndpointAddr>,
) -> VerifiedInvitation {
    use boru_core::authorization::{AuthorizationAction, AuthorizationBootstrap, AuthorizationEvent, Role};
    use boru_core::chat_core::protocol::{ManagedRoomInvitationV2, Ticket};

    let owner = iroh::SecretKey::from_bytes(&[0x71; 32]);
    let admission = AuthorizationEvent::sign(
        &owner,
        topic,
        1,
        recipient,
        AuthorizationAction::Admit { role: Role::Member },
    )
    .expect("sign admission event");
    let encoded = ManagedRoomInvitationV2 {
        version: 2,
        ticket: Ticket::new(topic, bootstrap_peers),
        bootstrap: AuthorizationBootstrap::sign(&owner, topic).expect("sign bootstrap"),
        recipient,
        events: vec![admission],
    }
    .encode()
    .expect("encode valid invitation");
    parse_invitation_uri(
        &format!("boru://invite?ticket={}", encoded.replace(':', "%3A")),
        recipient,
    )
    .expect("shared ingress verifies fixture")
}

#[tokio::test]
async fn cancel_and_accept_room_invitation_enforce_side_effect_invariants() {
    let harness = crate::tests::common::Harness::new().await;
    let topic = boru_core::TopicId::from_bytes([0x3b; 32]);
    let peer_a = iroh::SecretKey::from_bytes(&[0x81; 32]).public();
    let peer_b = iroh::SecretKey::from_bytes(&[0x82; 32]).public();
    let bootstrap_addrs = vec![
        iroh::EndpointAddr::new(peer_a),
        iroh::EndpointAddr::new(peer_b),
    ];

    let (local_id, session, storage) = {
        let rt = harness.runtime();
        let rt = rt.as_ref().expect("runtime active");
        rt.invitation_acceptance_context()
    };
    let join_recorder = session.recorded_join_bootstraps();

    // 1. Cancel/reject consumes the staged token once and leaves SQLite authorization
    //    and room subscriptions completely untouched.
    let cancel_meta = crate::stage_invitation(
        &harness._fixture.state,
        signed_invitation_for(local_id, topic, bootstrap_addrs.clone()),
    )
    .expect("stage invitation for cancel");
    assert!(
        harness
            .invoke(
                "cancel_room_invitation",
                serde_json::json!({ "id": "stale-or-unknown-id" }),
            )
            .is_err(),
        "cancelling an unknown ID must fail closed"
    );
    harness
        .invoke(
            "cancel_room_invitation",
            serde_json::json!({ "id": cancel_meta.id }),
        )
        .expect("cancelling staged invitation succeeds once");
    assert!(
        harness
            .invoke(
                "cancel_room_invitation",
                serde_json::json!({ "id": cancel_meta.id }),
            )
            .is_err(),
        "duplicate cancel must fail closed"
    );
    assert!(
        crate::accept_staged_invitation(&harness._fixture.state, &cancel_meta.id)
            .await
            .is_err(),
        "cancelled invitation ID must not be accepted later"
    );
    assert_eq!(
        storage.room_authorization_status(&topic).expect("auth status query"),
        None,
        "cancel/reject must leave SQLite room authorization untouched"
    );
    assert!(
        storage
            .load_room_authorization(&topic)
            .expect("load auth")
            .is_none(),
        "cancel/reject must not persist authorization state"
    );
    assert!(
        join_recorder.lock().unwrap().is_empty(),
        "cancel/reject must not subscribe to any room"
    );

    // 2. Valid acceptance consumes once, joins the room with the verified typed bootstrap
    //    peers, and persists SQLite room authorization; duplicate/stale acceptance fails closed.
    let accept_meta = crate::stage_invitation(
        &harness._fixture.state,
        signed_invitation_for(local_id, topic, bootstrap_addrs),
    )
    .expect("stage invitation for accept");
    assert!(
        crate::accept_staged_invitation(&harness._fixture.state, "mismatched-id")
            .await
            .is_err(),
        "mismatched ID must fail closed without consuming valid staged invite"
    );
    assert_eq!(
        storage.room_authorization_status(&topic).expect("auth status"),
        None
    );
    assert!(join_recorder.lock().unwrap().is_empty());

    crate::accept_staged_invitation(&harness._fixture.state, &accept_meta.id)
        .await
        .expect("valid staged invitation is accepted");
    assert_eq!(
        storage
            .room_authorization_status(&topic)
            .expect("auth status")
            .as_deref(),
        Some("ready"),
        "acceptance must persist verified SQLite room authorization"
    );
    let recorded_joins = join_recorder.lock().unwrap().clone();
    assert_eq!(
        recorded_joins,
        vec![(topic, vec![peer_a, peer_b])],
        "acceptance must join the room once using the verified typed bootstrap peers"
    );

    assert!(
        crate::accept_staged_invitation(&harness._fixture.state, &accept_meta.id)
            .await
            .is_err(),
        "consumed invitation ID must fail closed on replay"
    );
    assert_eq!(
        join_recorder.lock().unwrap().len(),
        1,
        "replayed acceptance must not trigger another room join"
    );
}
