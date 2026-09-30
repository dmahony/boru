//! Stable domain types for Boru's friends-only social features.

#![allow(missing_docs)]

use serde::{Deserialize, Serialize};
use std::{error::Error, fmt};

/// Domain separation for signed social events.
pub const SOCIAL_EVENT_DOMAIN: &str = "boru/social-event/v2";
/// Domain separation for signed social acknowledgements.
pub const SOCIAL_ACK_DOMAIN: &str = "boru/social-ack/v2";
/// The only social object version currently accepted.
pub const SOCIAL_OBJECT_VERSION: u16 = 2;

/// SQLite's largest positive signed integer; persisted social counters/times must not exceed it.
pub const MAX_SOCIAL_INTEGER: u64 = i64::MAX as u64;
/// Maximum UTF-8 bytes in a post body.
pub const MAX_SOCIAL_POST_BYTES: usize = 10_000;
/// Maximum signed attachment descriptors per post.
pub const MAX_SOCIAL_ATTACHMENTS: usize = 8;
/// Maximum filename and media-type UTF-8 byte lengths.
pub const MAX_SOCIAL_FILENAME_BYTES: usize = 255;
pub const MAX_SOCIAL_MEDIA_TYPE_BYTES: usize = 127;
/// Maximum declared attachment bytes per post.
pub const MAX_SOCIAL_ATTACHMENT_BYTES: u64 = 64 * 1024 * 1024;
/// Maximum page/record count in social storage and protocol APIs.
pub const MAX_SOCIAL_PAGE_SIZE: usize = 100;

/// Reject social content whose encoded payload or declared attachments exceed quotas.
pub fn validate_social_content(
    body: &str,
    attachments: &[AttachmentManifest],
) -> Result<(), &'static str> {
    if body.len() > MAX_SOCIAL_POST_BYTES {
        return Err("social post exceeds the size limit");
    }
    if attachments.len() > MAX_SOCIAL_ATTACHMENTS {
        return Err("social post has too many attachments");
    }
    let mut total = 0u64;
    for attachment in attachments {
        if attachment.file_name.is_empty()
            || attachment.file_name.len() > MAX_SOCIAL_FILENAME_BYTES
            || attachment.file_name.chars().any(char::is_control)
        {
            return Err("social attachment filename is invalid");
        }
        if attachment.media_type.is_empty()
            || attachment.media_type.len() > MAX_SOCIAL_MEDIA_TYPE_BYTES
            || !attachment.media_type.contains('/')
            || attachment.media_type.chars().any(char::is_control)
        {
            return Err("social attachment media type is invalid");
        }
        total = total
            .checked_add(attachment.size_bytes)
            .ok_or("social attachment size overflow")?;
        if attachment.size_bytes > MAX_SOCIAL_ATTACHMENT_BYTES
            || total > MAX_SOCIAL_ATTACHMENT_BYTES
        {
            return Err("social attachments exceed the size limit");
        }
    }
    Ok(())
}

/// The exact signed and hashed event payload, deliberately excluding `event_id`.
/// Variant fields are serialized in declaration order; postcard tuple/struct
/// framing length-delimits variable fields.
#[derive(Serialize)]
enum CanonicalSocialEvent<'a> {
    Create {
        post_id: PostId,
        author_id: AuthorId,
        author_seq: u64,
        created_at_ms: u64,
        audience: Audience,
        body: &'a str,
        attachments: &'a [AttachmentManifest],
    },
    Delete {
        post_id: PostId,
        author_id: AuthorId,
        author_seq: u64,
        deleted_at_ms: u64,
    },
    DeleteV2 {
        post_id: PostId,
        author_id: AuthorId,
        author_seq: u64,
        deleted_at_ms: u64,
        create_author_seq: u64,
        create_event_id: EventId,
    },
}

fn canonical_event(event: &SocialEventModel) -> CanonicalSocialEvent<'_> {
    match event {
        SocialEventModel::Create {
            post_id,
            author_id,
            author_seq,
            created_at_ms,
            audience,
            body,
            attachments,
            ..
        } => CanonicalSocialEvent::Create {
            post_id: *post_id,
            author_id: *author_id,
            author_seq: *author_seq,
            created_at_ms: *created_at_ms,
            audience: *audience,
            body,
            attachments,
        },
        SocialEventModel::Delete {
            post_id,
            author_id,
            author_seq,
            deleted_at_ms,
            ..
        } => CanonicalSocialEvent::Delete {
            post_id: *post_id,
            author_id: *author_id,
            author_seq: *author_seq,
            deleted_at_ms: *deleted_at_ms,
        },
        SocialEventModel::DeleteV2 {
            post_id,
            author_id,
            author_seq,
            deleted_at_ms,
            create_author_seq,
            create_event_id,
            ..
        } => CanonicalSocialEvent::DeleteV2 {
            post_id: *post_id,
            author_id: *author_id,
            author_seq: *author_seq,
            deleted_at_ms: *deleted_at_ms,
            create_author_seq: *create_author_seq,
            create_event_id: *create_event_id,
        },
    }
}

/// Return the exact versioned, fixed-order bytes signed for a social event.
pub fn canonical_signing_bytes(
    version: u16,
    event: &SocialEventModel,
) -> postcard::Result<Vec<u8>> {
    crate::protocol_signing::canonical_signed_bytes(
        SOCIAL_EVENT_DOMAIN,
        version,
        &canonical_event(event),
    )
}

macro_rules! id_type {
    ($name:ident, $doc:literal) => {
        #[doc = $doc]
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub struct $name(pub [u8; 32]);
        impl From<[u8; 32]> for $name {
            fn from(value: [u8; 32]) -> Self {
                Self(value)
            }
        }
    };
}

id_type!(AuthorId, "Stable author public-key identifier.");
id_type!(PostId, "Stable post identifier.");
id_type!(EventId, "Stable social event identifier.");
id_type!(
    RequestId,
    "Caller-provided idempotency key for a social command."
);

/// Audience policy for a post; v1 only permits accepted friends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Audience {
    Friends,
}

/// Content-addressed image descriptor carried with a post.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachmentManifest {
    /// BLAKE3 content digest.
    pub content_hash: [u8; 32],
    /// Byte length, bounded by the receiving service.
    pub size_bytes: u64,
    /// Safe display filename.
    pub file_name: String,
    /// Media type hint.
    pub media_type: String,
}

/// Typed create/delete command accepted by the social service.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SocialCommand {
    Create {
        request_id: RequestId,
        body: String,
        audience: Audience,
        attachments: Vec<AttachmentManifest>,
    },
    Delete {
        request_id: RequestId,
        post_id: PostId,
    },
}

/// Author-issued social event. Deletion is terminal and retains its sequence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SocialEventModel {
    Create {
        event_id: EventId,
        post_id: PostId,
        author_id: AuthorId,
        author_seq: u64,
        created_at_ms: u64,
        audience: Audience,
        body: String,
        attachments: Vec<AttachmentManifest>,
    },
    Delete {
        event_id: EventId,
        post_id: PostId,
        author_id: AuthorId,
        author_seq: u64,
        deleted_at_ms: u64,
    },
    DeleteV2 {
        event_id: EventId,
        post_id: PostId,
        author_id: AuthorId,
        author_seq: u64,
        deleted_at_ms: u64,
        create_author_seq: u64,
        create_event_id: EventId,
    },
}

/// Domain-level failures surfaced by social operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SocialServiceError {
    InvalidInput,
    IntegerOutOfRange,
    SequenceExhausted,
    RequestIdConflict,
    NotFound,
    Storage(String),
}
impl fmt::Display for SocialServiceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}
impl Error for SocialServiceError {}

/// Canonically signed event envelope. Event ID is BLAKE3 of the same
/// domain-separated/versioned canonical authored payload signed below; neither
/// event_id nor signature participates in that input.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedSocialEventModel {
    pub version: u16,
    pub event: SocialEventModel,
    pub event_id: EventId,
    pub signature: Vec<u8>,
}

/// A signed acknowledgement proving the recipient stored a specific event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedSocialAcknowledgement {
    pub version: u16,
    pub author_id: AuthorId,
    pub recipient_id: AuthorId,
    pub event_id: EventId,
    pub author_seq: u64,
    pub signature: Vec<u8>,
}

impl SignedSocialEventModel {
    /// Derive the event identifier from the same versioned canonical payload
    /// used by the event signature. The embedded event_id is excluded.
    pub fn canonical_event_id(event: &SocialEventModel) -> postcard::Result<EventId> {
        let bytes = canonical_signing_bytes(SOCIAL_OBJECT_VERSION, event)?;
        Ok(EventId(*blake3::hash(&bytes).as_bytes()))
    }

    /// Verify a canonical event signature when adapting a transport envelope.
    pub fn verify_parts(event: SocialEventModel, signature: &[u8]) -> bool {
        let version = SOCIAL_OBJECT_VERSION;
        let Ok(bytes) = canonical_signing_bytes(version, &event) else {
            return false;
        };
        let id = EventId(*blake3::hash(&bytes).as_bytes());
        let mut event = event;
        set_event_id(&mut event, id);
        let envelope = Self {
            version,
            event,
            event_id: id,
            signature: signature.to_vec(),
        };
        envelope.verify()
    }

    pub fn sign(secret: &iroh::SecretKey, mut event: SocialEventModel) -> postcard::Result<Self> {
        let version = SOCIAL_OBJECT_VERSION;
        let author_id = event_author(&event);
        if author_id.0 != *secret.public().as_bytes() {
            return Err(postcard::Error::SerializeBufferFull);
        }
        let bytes = canonical_signing_bytes(version, &event)?;
        let event_id = EventId(*blake3::hash(&bytes).as_bytes());
        set_event_id(&mut event, event_id);
        Ok(Self {
            version,
            event,
            event_id,
            signature: secret.sign(&bytes).to_bytes().to_vec(),
        })
    }

    pub fn verify(&self) -> bool {
        if self.version != SOCIAL_OBJECT_VERSION {
            return false;
        }
        let bytes = match canonical_signing_bytes(self.version, &self.event) {
            Ok(bytes) => bytes,
            Err(_) => return false,
        };
        let Ok(author) = iroh::PublicKey::from_bytes(&event_author(&self.event).0) else {
            return false;
        };
        self.event_id.0 == *blake3::hash(&bytes).as_bytes()
            && embedded_event_id(&self.event) == self.event_id
            && crate::protocol_signing::verify(&author, &self.signature, &bytes)
    }
}

impl SignedSocialAcknowledgement {
    pub fn sign(
        secret: &iroh::SecretKey,
        recipient_id: AuthorId,
        event_id: EventId,
        author_seq: u64,
    ) -> postcard::Result<Self> {
        let value = Self {
            version: SOCIAL_OBJECT_VERSION,
            author_id: AuthorId(*secret.public().as_bytes()),
            recipient_id,
            event_id,
            author_seq,
            signature: Vec::new(),
        };
        let bytes = value.signing_bytes()?;
        Ok(Self {
            signature: secret.sign(&bytes).to_bytes().to_vec(),
            ..value
        })
    }

    fn signing_bytes(&self) -> postcard::Result<Vec<u8>> {
        crate::protocol_signing::canonical_signed_bytes(
            SOCIAL_ACK_DOMAIN,
            self.version,
            &(
                self.author_id,
                self.recipient_id,
                self.event_id,
                self.author_seq,
            ),
        )
    }

    pub fn verify(&self) -> bool {
        self.version == SOCIAL_OBJECT_VERSION
            && self.signing_bytes().is_ok_and(|bytes| {
                iroh::PublicKey::from_bytes(&self.author_id.0).is_ok_and(|author| {
                    crate::protocol_signing::verify(&author, &self.signature, &bytes)
                })
            })
    }

    pub fn verifies_event(
        &self,
        event: &crate::social_protocol::SignedSocialEvent,
        expected_author: iroh::PublicKey,
        expected_recipient: iroh::PublicKey,
    ) -> bool {
        if !self.verify()
            || !event.verify()
            || event.author != expected_recipient
            || self.author_id.0 != *expected_author.as_bytes()
            || self.recipient_id.0 != *expected_recipient.as_bytes()
        {
            return false;
        }
        let Ok(model) = crate::social_protocol::model_event(event.author, &event.event) else {
            return false;
        };
        let expected_event_id = match SignedSocialEventModel::canonical_event_id(&model) {
            Ok(id) => id,
            Err(_) => return false,
        };
        let author_seq = match model {
            SocialEventModel::Create { author_seq, .. }
            | SocialEventModel::Delete { author_seq, .. }
            | SocialEventModel::DeleteV2 { author_seq, .. } => author_seq,
        };
        self.event_id == expected_event_id && self.author_seq == author_seq
    }
}

fn embedded_event_id(event: &SocialEventModel) -> EventId {
    match event {
        SocialEventModel::Create { event_id, .. }
        | SocialEventModel::Delete { event_id, .. }
        | SocialEventModel::DeleteV2 { event_id, .. } => *event_id,
    }
}

fn set_event_id(event: &mut SocialEventModel, id: EventId) {
    match event {
        SocialEventModel::Create { event_id, .. }
        | SocialEventModel::Delete { event_id, .. }
        | SocialEventModel::DeleteV2 { event_id, .. } => *event_id = id,
    }
}

fn event_author(event: &SocialEventModel) -> AuthorId {
    match event {
        SocialEventModel::Create { author_id, .. }
        | SocialEventModel::Delete { author_id, .. }
        | SocialEventModel::DeleteV2 { author_id, .. } => *author_id,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn domain_models_round_trip_postcard() {
        let command = SocialCommand::Create {
            request_id: RequestId([1; 32]),
            body: "hello".into(),
            audience: Audience::Friends,
            attachments: vec![AttachmentManifest {
                content_hash: [2; 32],
                size_bytes: 3,
                file_name: "a.png".into(),
                media_type: "image/png".into(),
            }],
        };
        assert_eq!(
            postcard::from_bytes::<SocialCommand>(&postcard::to_stdvec(&command).unwrap()).unwrap(),
            command
        );
        let event = SocialEventModel::Delete {
            event_id: EventId([3; 32]),
            post_id: PostId([4; 32]),
            author_id: AuthorId([5; 32]),
            author_seq: 7,
            deleted_at_ms: 8,
        };
        assert_eq!(
            postcard::from_bytes::<SocialEventModel>(&postcard::to_stdvec(&event).unwrap())
                .unwrap(),
            event
        );
    }

    #[test]
    fn signed_social_event_and_ack_are_domain_separated_and_strict() {
        let secret = iroh::SecretKey::from_bytes(&[9; 32]);
        let author_id = AuthorId(*secret.public().as_bytes());
        let event = SocialEventModel::Create {
            event_id: EventId([0; 32]),
            post_id: PostId([1; 32]),
            author_id,
            author_seq: 2,
            created_at_ms: 3,
            audience: Audience::Friends,
            body: "hello".into(),
            attachments: vec![AttachmentManifest {
                content_hash: [4; 32],
                size_bytes: 5,
                file_name: "x.png".into(),
                media_type: "image/png".into(),
            }],
        };
        let signed = SignedSocialEventModel::sign(&secret, event.clone()).unwrap();
        assert!(signed.verify());
        assert!(SignedSocialEventModel::verify_parts(
            signed.event.clone(),
            &signed.signature
        ));
        assert_eq!(
            signed.event_id,
            SignedSocialEventModel::sign(&secret, event.clone())
                .unwrap()
                .event_id
        );
        for mutated in [
            {
                let mut e = event.clone();
                if let SocialEventModel::Create { author_id, .. } = &mut e {
                    author_id.0[0] ^= 1;
                }
                e
            },
            {
                let mut e = event.clone();
                if let SocialEventModel::Create { author_seq, .. } = &mut e {
                    *author_seq += 1;
                }
                e
            },
            {
                let mut e = event.clone();
                if let SocialEventModel::Create { created_at_ms, .. } = &mut e {
                    *created_at_ms += 1;
                }
                e
            },
            {
                let mut e = event.clone();
                if let SocialEventModel::Create { body, .. } = &mut e {
                    body.push('!');
                }
                e
            },
            {
                let mut e = event.clone();
                if let SocialEventModel::Create { attachments, .. } = &mut e {
                    attachments[0].size_bytes += 1;
                }
                e
            },
            {
                let mut e = event.clone();
                if let SocialEventModel::Create { attachments, .. } = &mut e {
                    attachments[0].content_hash[0] ^= 1;
                }
                e
            },
            {
                let mut e = event.clone();
                if let SocialEventModel::Create { attachments, .. } = &mut e {
                    attachments[0].file_name.push('!');
                }
                e
            },
            {
                let mut e = event.clone();
                if let SocialEventModel::Create { attachments, .. } = &mut e {
                    attachments[0].media_type.push_str(";x=y");
                }
                e
            },
            {
                let mut e = event.clone();
                if let SocialEventModel::Create { post_id, .. } = &mut e {
                    post_id.0[0] ^= 1;
                }
                e
            },
            {
                let mut e = event.clone();
                if let SocialEventModel::Create { event_id, .. } = &mut e {
                    event_id.0[0] ^= 1;
                }
                e
            },
        ] {
            let mut changed = signed.clone();
            changed.event = mutated;
            assert!(!changed.verify());
        }
        let mut wrong_version = signed.clone();
        wrong_version.version += 1;
        assert!(!wrong_version.verify());
        let wrong_version_bytes = crate::protocol_signing::canonical_signed_bytes(
            SOCIAL_EVENT_DOMAIN,
            signed.version + 1,
            &canonical_event(&signed.event),
        )
        .unwrap();
        assert!(!crate::protocol_signing::verify(
            &secret.public(),
            &signed.signature,
            &wrong_version_bytes
        ));
        let mut bad_length = signed.clone();
        bad_length.signature.pop();
        assert!(!bad_length.verify());
        let wrong_key = iroh::SecretKey::from_bytes(&[10; 32]);
        let signed_bytes = crate::protocol_signing::canonical_signed_bytes(
            SOCIAL_EVENT_DOMAIN,
            signed.version,
            &signed.event,
        )
        .unwrap();
        assert!(!crate::protocol_signing::verify(
            &wrong_key.public(),
            &signed.signature,
            &signed_bytes
        ));
        let wrong_domain_bytes = crate::protocol_signing::canonical_signed_bytes(
            "boru/social/v1",
            signed.version,
            &canonical_event(&signed.event),
        )
        .unwrap();
        assert!(!crate::protocol_signing::verify(
            &secret.public(),
            &signed.signature,
            &wrong_domain_bytes
        ));
        let ack = SignedSocialAcknowledgement::sign(&secret, AuthorId([7; 32]), signed.event_id, 2)
            .unwrap();
        assert!(ack.verify());
        let wrong_domain = ack.clone();
        let bytes = crate::protocol_signing::canonical_signed_bytes(
            SOCIAL_EVENT_DOMAIN,
            wrong_domain.version,
            &(
                wrong_domain.author_id,
                wrong_domain.recipient_id,
                wrong_domain.event_id,
                wrong_domain.author_seq,
            ),
        )
        .unwrap();
        assert!(!crate::protocol_signing::verify(
            &secret.public(),
            &wrong_domain.signature,
            &bytes
        ));
        for field in 0..4 {
            let mut changed = ack.clone();
            match field {
                0 => changed.author_id.0[0] ^= 1,
                1 => changed.recipient_id.0[0] ^= 1,
                2 => changed.event_id.0[0] ^= 1,
                _ => changed.author_seq += 1,
            }
            assert!(!changed.verify(), "acknowledgement field {field}");
        }
        let mut ack_version = ack.clone();
        ack_version.version += 1;
        assert!(!ack_version.verify());
        let mut ack_bad_length = ack.clone();
        ack_bad_length.signature.pop();
        assert!(!ack_bad_length.verify());
    }
}
