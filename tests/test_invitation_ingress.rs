//! Public integration coverage for staged managed-room invitations.
use boru_core::{
    authorization::{AuthorizationAction, AuthorizationBootstrap, AuthorizationEvent, Role},
    chat_core::protocol::{ManagedRoomInvitationV2, Ticket},
    invitation_ingress::{stage_invitation_text, stage_invitation_uri},
    TopicId,
};

fn invitation_fixture() -> (String, iroh::SecretKey, iroh::SecretKey) {
    let owner = iroh::SecretKey::generate();
    let recipient = iroh::SecretKey::generate();
    let other = iroh::SecretKey::generate();
    let topic = TopicId::from_bytes(iroh::SecretKey::generate().public().as_bytes().to_owned());
    let bootstrap = AuthorizationBootstrap::sign(&owner, topic).unwrap();
    let prior = AuthorizationEvent::sign(
        &owner,
        topic,
        1,
        other.public(),
        AuthorizationAction::Admit { role: Role::Member },
    )
    .unwrap();
    let admit = AuthorizationEvent::sign(
        &owner,
        topic,
        2,
        recipient.public(),
        AuthorizationAction::Admit { role: Role::Member },
    )
    .unwrap();
    let invitation = ManagedRoomInvitationV2 {
        version: 2,
        ticket: Ticket::new(topic, Vec::new()),
        bootstrap,
        recipient: recipient.public(),
        events: vec![prior, admit],
    };
    (invitation.encode().unwrap(), recipient, other)
}

#[test]
fn public_staging_validates_selected_identity_without_exposing_invitation() {
    let (encoded, recipient, other) = invitation_fixture();
    let staged = stage_invitation_text(&encoded, recipient.public()).unwrap();
    let details = staged.details();
    assert_eq!(
        details.recipient,
        recipient.public().fmt_short().to_string()
    );
    assert!(!format!("{details:?}").contains(&encoded));
    assert!(!format!("{staged:?}").contains(&encoded));
    assert!(!format!("{details:?}").contains("discovery"));

    // Staging has no join or membership side effect; only explicit consumption
    // yields the invitation consumed by the existing join path.
    let confirmed = staged.confirm();
    assert_eq!(confirmed, ManagedRoomInvitationV2::parse(&encoded).unwrap());
    assert!(stage_invitation_text(&encoded, other.public()).is_err());
}

#[test]
fn public_cancellation_and_uri_rejection_discard_without_joining() {
    let (encoded, recipient, _) = invitation_fixture();
    let staged = stage_invitation_text(&encoded, recipient.public()).unwrap();
    staged.cancel();

    let uri = format!("boru://invite?ticket={}", encoded.replace(':', "%3A"));
    let staged = stage_invitation_uri(&uri, recipient.public()).unwrap();
    staged.cancel();
}
