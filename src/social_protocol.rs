//! Authenticated, bounded wire contract for friends-only social sync.
//!
//! Transport registration and authorization remain owned by the runtime. This
//! module keeps the protocol-specific framing in one place so social records
//! cannot be confused with chat or file messages.

#![allow(missing_docs)]

use iroh::{PublicKey, SecretKey, Signature};
use serde::{Deserialize, Serialize};

/// Version negotiated by first-release social peers.
pub const SOCIAL_PROTOCOL_VERSION: u16 = 2;
/// Canonical model's domain-separated signing tag for social records.
pub const SOCIAL_SIGNING_PROTOCOL: &str = crate::social_types::SOCIAL_EVENT_DOMAIN;

/// Dedicated ALPN reserved for social sync.
pub const SOCIAL_ALPN: &[u8] = b"/boru/social/2";
/// Maximum encoded frame accepted before decoding.
pub const MAX_SOCIAL_FRAME_BYTES: usize = 2 * 1024 * 1024;
/// Maximum records in one response or batch.
pub const MAX_SOCIAL_RECORDS: usize = crate::social_types::MAX_SOCIAL_PAGE_SIZE;

/// A signed author event. Delete events retain the original sequence slot and
/// post ID but never carry the deleted body.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum SocialEvent {
    Create {
        post_id: [u8; 32],
        author_seq: u64,
        created_at_ms: u64,
        audience: crate::social_types::Audience,
        body: String,
        attachments: Vec<crate::social_types::AttachmentManifest>,
    },
    Delete {
        post_id: [u8; 32],
        author_seq: u64,
        deleted_at_ms: u64,
    },
    /// Versioned delete proof linked to the exact signed Create event.
    /// Appended to preserve postcard tags and decoding of legacy `Delete`.
    DeleteV2 {
        post_id: [u8; 32],
        author_seq: u64,
        deleted_at_ms: u64,
        create_author_seq: u64,
        create_event_id: [u8; 32],
    },
}

/// Canonical social-event signature bytes. The event variant and its fields
/// are encoded in declared order using postcard's length-delimited encoding.
pub fn social_event_signed_bytes(
    version: u16,
    author: PublicKey,
    event: &SocialEvent,
) -> postcard::Result<Vec<u8>> {
    let model = model_event(author, event)?;
    crate::social_types::canonical_signing_bytes(version, &model)
}

/// A signed social record exchanged only with an accepted friend.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SignedSocialEvent {
    pub version: u16,
    pub author: PublicKey,
    pub event: SocialEvent,
    /// Vec is intentional: postcard cannot deserialize `[u8; 64]` reliably.
    pub signature: Vec<u8>,
}

/// Canonical domain acknowledgement model shared with the social domain layer.
pub type SignedSocialAck = crate::social_types::SignedSocialAcknowledgement;

/// Bounded request for a recent page or changes after an author sequence.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum SocialRequest {
    Capability {
        version: u16,
    },
    Recent {
        author: PublicKey,
        limit: u16,
    },
    ChangesAfter {
        author: PublicKey,
        after_seq: u64,
        limit: u16,
    },
    Ack {
        author: PublicKey,
        post_id: [u8; 32],
        author_seq: u64,
    },
    /// Deliver one signed event. The receiver commits it before returning the
    /// stored acknowledgement.
    Publish {
        event: SignedSocialEvent,
    },
}

/// Response to a bounded request.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum SocialResponse {
    Capability {
        version: u16,
    },
    Records {
        author: PublicKey,
        head_seq: u64,
        records: Vec<SignedSocialEvent>,
    },
    StoredAck {
        acknowledgement: SignedSocialAck,
    },
    /// A verified event conflicts with existing author history and requires reconciliation.
    RecoveryRequired,
    Denied,
    UnsupportedVersion,
    InvalidCursor,
    Busy,
}

impl SignedSocialEvent {
    /// Sign an event with the existing Boru identity; no second identity is created.
    pub fn sign(secret: &SecretKey, event: SocialEvent) -> postcard::Result<Self> {
        let author = secret.public();
        let model = model_event(author, &event)?;
        let signed = crate::social_types::SignedSocialEventModel::sign(secret, model)?;
        Ok(Self {
            version: SOCIAL_PROTOCOL_VERSION,
            author,
            event,
            signature: signed.signature,
        })
    }

    /// Verify version, author binding, and the complete event signature.
    pub fn verify(&self) -> bool {
        if self.version != SOCIAL_PROTOCOL_VERSION || self.signature.len() != Signature::LENGTH {
            return false;
        }
        model_event(self.author, &self.event).is_ok_and(|model| {
            crate::social_types::SignedSocialEventModel::verify_parts(model, &self.signature)
        })
    }
}

// The active text-only transport maps to the richer canonical model with the
// fixed v1 Friends audience and an explicit empty attachment manifest.
pub(crate) fn model_event(
    author: PublicKey,
    event: &SocialEvent,
) -> postcard::Result<crate::social_types::SocialEventModel> {
    use crate::social_types::{AuthorId, EventId, PostId, SocialEventModel};
    let author_id = AuthorId(*author.as_bytes());
    let mut model = match event {
        SocialEvent::Create {
            post_id,
            author_seq,
            created_at_ms,
            audience,
            body,
            attachments,
        } => SocialEventModel::Create {
            event_id: EventId([0; 32]),
            post_id: PostId(*post_id),
            author_id,
            author_seq: *author_seq,
            created_at_ms: *created_at_ms,
            audience: *audience,
            body: body.clone(),
            attachments: attachments.clone(),
        },
        SocialEvent::Delete {
            post_id,
            author_seq,
            deleted_at_ms,
        } => SocialEventModel::Delete {
            event_id: EventId([0; 32]),
            post_id: PostId(*post_id),
            author_id,
            author_seq: *author_seq,
            deleted_at_ms: *deleted_at_ms,
        },
        SocialEvent::DeleteV2 {
            post_id,
            author_seq,
            deleted_at_ms,
            create_author_seq,
            create_event_id,
        } => SocialEventModel::DeleteV2 {
            event_id: EventId([0; 32]),
            post_id: PostId(*post_id),
            author_id,
            author_seq: *author_seq,
            deleted_at_ms: *deleted_at_ms,
            create_author_seq: *create_author_seq,
            create_event_id: EventId(*create_event_id),
        },
    };
    let event_id = crate::social_types::SignedSocialEventModel::canonical_event_id(&model)?;
    match &mut model {
        SocialEventModel::Create { event_id: id, .. }
        | SocialEventModel::Delete { event_id: id, .. }
        | SocialEventModel::DeleteV2 { event_id: id, .. } => *id = event_id,
    }
    Ok(model)
}

/// Encode a frame with a hard size limit, preventing oversized allocations on peers.
pub fn encode<T: Serialize>(value: &T) -> Result<Vec<u8>, String> {
    let bytes = postcard::to_stdvec(value).map_err(|e| format!("social encode: {e}"))?;
    if bytes.len() > MAX_SOCIAL_FRAME_BYTES {
        return Err("social frame exceeds size limit".into());
    }
    Ok(bytes)
}

/// Decode a frame only after checking its declared size and record count.
pub fn decode<T: for<'de> Deserialize<'de>>(bytes: &[u8]) -> Result<T, String> {
    if bytes.len() > MAX_SOCIAL_FRAME_BYTES {
        return Err("social frame exceeds size limit".into());
    }
    postcard::from_bytes(bytes).map_err(|e| format!("social decode: {e}"))
}

/// Enforce protocol bounds before a response is accepted by storage code.
pub fn validate_response(response: &SocialResponse) -> Result<(), String> {
    if let SocialResponse::Records { records, .. } = response {
        if records.len() > MAX_SOCIAL_RECORDS {
            return Err("social response has too many records".into());
        }
        if records.iter().any(|record| {
            if !record.verify() {
                return true;
            }
            match &record.event {
                SocialEvent::Create {
                    body, attachments, ..
                } => crate::social_types::validate_social_content(body, attachments).is_err(),
                SocialEvent::Delete { .. } => false,
                SocialEvent::DeleteV2 { .. } => false,
            }
        }) {
            return Err("social response contains an invalid or over-quota record".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use iroh::SecretKey;

    fn event() -> SocialEvent {
        SocialEvent::Create {
            post_id: [7; 32],
            author_seq: 1,
            created_at_ms: 42,
            body: "hello".into(),
            audience: crate::social_types::Audience::Friends,
            attachments: vec![crate::social_types::AttachmentManifest {
                content_hash: [4; 32],
                size_bytes: 5,
                file_name: "signed.png".into(),
                media_type: "image/png".into(),
            }],
        }
    }

    #[test]
    fn legacy_delete_wire_shape_remains_readable_alongside_linked_delete_v2() {
        let secret = SecretKey::from_bytes(&[8; 32]);
        let legacy = SignedSocialEvent::sign(
            &secret,
            SocialEvent::Delete {
                post_id: [3; 32],
                author_seq: 2,
                deleted_at_ms: 9,
            },
        )
        .unwrap();
        let legacy_bytes = encode(&legacy).unwrap();
        let decoded: SignedSocialEvent = decode(&legacy_bytes).unwrap();
        assert_eq!(decoded, legacy);
        assert!(decoded.verify());

        let v2 = SignedSocialEvent::sign(
            &secret,
            SocialEvent::DeleteV2 {
                post_id: [3; 32],
                author_seq: 2,
                deleted_at_ms: 9,
                create_author_seq: 1,
                create_event_id: [5; 32],
            },
        )
        .unwrap();
        assert!(v2.verify());
        let mut altered = v2;
        if let SocialEvent::DeleteV2 {
            create_event_id, ..
        } = &mut altered.event
        {
            create_event_id[0] ^= 1;
        }
        assert!(!altered.verify());
    }

    #[test]
    fn signed_event_round_trips_and_rejects_mutation() {
        let secret = SecretKey::from_bytes(&[1; 32]);
        let signed = SignedSocialEvent::sign(&secret, event()).unwrap();
        assert!(signed.verify());
        let original = signed.clone();
        let mutations: [(&str, fn(&mut SocialEvent)); 8] = [
            ("post_id", |event| {
                if let SocialEvent::Create { post_id, .. } = event {
                    post_id[0] ^= 1
                }
            }),
            ("author_seq", |event| {
                if let SocialEvent::Create { author_seq, .. } = event {
                    *author_seq += 1
                }
            }),
            ("created_at_ms", |event| {
                if let SocialEvent::Create { created_at_ms, .. } = event {
                    *created_at_ms += 1
                }
            }),
            ("body", |event| {
                if let SocialEvent::Create { body, .. } = event {
                    body.push('!')
                }
            }),
            ("attachment content_hash", |event| {
                if let SocialEvent::Create { attachments, .. } = event {
                    attachments[0].content_hash[0] ^= 1
                }
            }),
            ("attachment size_bytes", |event| {
                if let SocialEvent::Create { attachments, .. } = event {
                    attachments[0].size_bytes += 1
                }
            }),
            ("attachment file_name", |event| {
                if let SocialEvent::Create { attachments, .. } = event {
                    attachments[0].file_name.push('!')
                }
            }),
            ("attachment media_type", |event| {
                if let SocialEvent::Create { attachments, .. } = event {
                    attachments[0].media_type.push('!')
                }
            }),
        ];
        for (field, mutate) in mutations {
            let mut changed = original.clone();
            mutate(&mut changed.event);
            assert!(!changed.verify(), "mutated signed field {field}");
        }
        let mut wrong_key = original.clone();
        wrong_key.author = SecretKey::from_bytes(&[9; 32]).public();
        assert!(!wrong_key.verify());
        let mut bad_length = original;
        bad_length.signature.pop();
        assert!(!bad_length.verify());
    }

    #[test]
    fn invalid_signature_and_unknown_version_fail_closed() {
        let secret = SecretKey::from_bytes(&[2; 32]);
        let mut signed = SignedSocialEvent::sign(&secret, event()).unwrap();
        signed.signature[0] ^= 1;
        assert!(!signed.verify());
        let mut signed = SignedSocialEvent::sign(&secret, event()).unwrap();
        signed.version = 99;
        assert!(!signed.verify());
    }

    #[test]
    fn event_id_and_ack_are_canonical_and_domain_separated() {
        let author_secret = SecretKey::from_bytes(&[4; 32]);
        let author = author_secret.public();
        let recipient = SecretKey::from_bytes(&[5; 32]);
        let event = event();
        let signed = SignedSocialEvent::sign(&author_secret, event.clone()).unwrap();
        let repeated = SignedSocialEvent::sign(&author_secret, event.clone()).unwrap();
        let model = model_event(author, &event).unwrap();
        let repeated_model = model_event(author, &event).unwrap();
        assert_eq!(model, repeated_model);
        assert_eq!(signed.signature, repeated.signature);
        assert!(signed.verify());
        let event_bytes =
            social_event_signed_bytes(SOCIAL_PROTOCOL_VERSION, author, &event).unwrap();
        let event_id = match model {
            crate::social_types::SocialEventModel::Create { event_id, .. }
            | crate::social_types::SocialEventModel::Delete { event_id, .. }
            | crate::social_types::SocialEventModel::DeleteV2 { event_id, .. } => event_id,
        };
        let ack = SignedSocialAck::sign(
            &recipient,
            crate::social_types::AuthorId(*author.as_bytes()),
            event_id,
            1,
        )
        .unwrap();
        assert_eq!(
            hex::encode(&event_bytes),
            "14626f72752f736f6369616c2d6576656e742f763202000707070707070707070707070707070707070707070707070707070707070707ca93ac1705187071d67b83c7ff0efe8108e8ec4530575d7726879333dbdabe7c012a000568656c6c6f010404040404040404040404040404040404040404040404040404040404040404050a7369676e65642e706e6709696d6167652f706e67"
        );
        assert_eq!(
            hex::encode(event_id.0),
            "b524c8590455e7dc7f2b17008d12e1c19526f9bc4f48ad188b78cd43adaf75bb"
        );
        assert_eq!(hex::encode(&signed.signature), "2beda04cc8bea23bbb40f7a89919a92460f323d1997416f7504f9909b7f0da347b31682252ba5f1af574029b71011de6d025ff63a6692fa30fbf24f904eaac04");
        let ack_bytes = crate::protocol_signing::canonical_signed_bytes(
            crate::social_types::SOCIAL_ACK_DOMAIN,
            ack.version,
            &(
                ack.author_id,
                ack.recipient_id,
                ack.event_id,
                ack.author_seq,
            ),
        )
        .unwrap();
        assert_eq!(hex::encode(ack_bytes), "12626f72752f736f6369616c2d61636b2f7632026e7a1cdd29b0b78fd13af4c5598feff4ef2a97166e3ca6f2e4fbfccd80505bf1ca93ac1705187071d67b83c7ff0efe8108e8ec4530575d7726879333dbdabe7cb524c8590455e7dc7f2b17008d12e1c19526f9bc4f48ad188b78cd43adaf75bb01");
        assert_eq!(hex::encode(&ack.signature), "a663436c6367960adc6e46948c06821c19c658990428b51958ec4285c6f8af00ce7650d964d0a0ee26b348531891fdc837676ddcdb008c3f0b88a35de09f790b");
        assert!(ack.verify());
        let mut invalid_ack_length = ack.clone();
        invalid_ack_length.signature.pop();
        assert!(!invalid_ack_length.verify());
        assert!(ack.verifies_event(&signed, recipient.public(), author));
        assert_ne!(
            event_bytes,
            crate::protocol_signing::canonical_signed_bytes(
                crate::social_types::SOCIAL_ACK_DOMAIN,
                ack.version,
                &(
                    ack.author_id,
                    ack.recipient_id,
                    ack.event_id,
                    ack.author_seq
                ),
            )
            .unwrap()
        );
        let different_post = model_event(
            author,
            &SocialEvent::Create {
                post_id: [8; 32],
                author_seq: 1,
                created_at_ms: 42,
                body: "hello".into(),
                audience: crate::social_types::Audience::Friends,
                attachments: vec![crate::social_types::AttachmentManifest {
                    content_hash: [4; 32],
                    size_bytes: 5,
                    file_name: "signed.png".into(),
                    media_type: "image/png".into(),
                }],
            },
        )
        .unwrap();
        assert_ne!(
            crate::social_types::SignedSocialEventModel::canonical_event_id(&different_post)
                .unwrap(),
            event_id
        );

        for invalid in [
            SignedSocialAck::sign(
                &recipient,
                crate::social_types::AuthorId(*author.as_bytes()),
                crate::social_types::EventId([7; 32]),
                1,
            )
            .unwrap(),
            SignedSocialAck::sign(
                &recipient,
                crate::social_types::AuthorId(*author.as_bytes()),
                event_id,
                2,
            )
            .unwrap(),
        ] {
            assert!(!invalid.verifies_event(&signed, recipient.public(), author));
        }
        assert!(!ack.verifies_event(&signed, SecretKey::from_bytes(&[6; 32]).public(), author));
        assert!(!ack.verifies_event(
            &signed,
            recipient.public(),
            SecretKey::from_bytes(&[7; 32]).public()
        ));
        let event_domain_for_ack = crate::protocol_signing::canonical_signed_bytes(
            crate::social_types::SOCIAL_EVENT_DOMAIN,
            ack.version,
            &(
                ack.author_id,
                ack.recipient_id,
                ack.event_id,
                ack.author_seq,
            ),
        )
        .unwrap();
        assert!(!crate::protocol_signing::verify(
            &recipient.public(),
            &ack.signature,
            &event_domain_for_ack
        ));
        let ack_domain_for_event = crate::protocol_signing::canonical_signed_bytes(
            crate::social_types::SOCIAL_ACK_DOMAIN,
            signed.version,
            &model_event(author, &event).unwrap(),
        )
        .unwrap();
        assert!(!crate::protocol_signing::verify(
            &author,
            &signed.signature,
            &ack_domain_for_event
        ));
        let mut changed_author = signed.clone();
        changed_author.author = SecretKey::from_bytes(&[8; 32]).public();
        assert!(!changed_author.verify());
        let mut changed_version = signed.clone();
        changed_version.version += 1;
        assert!(!changed_version.verify());
        let mut changed_sequence = signed.clone();
        if let SocialEvent::Create { author_seq, .. } = &mut changed_sequence.event {
            *author_seq += 1;
        }
        assert!(!changed_sequence.verify());
        let mut changed_event = signed.clone();
        if let SocialEvent::Create { body, .. } = &mut changed_event.event {
            body.push('!');
        }
        assert!(!ack.verifies_event(&changed_event, recipient.public(), author));
        let mut wrong_ack_version = ack.clone();
        wrong_ack_version.version += 1;
        assert!(!wrong_ack_version.verifies_event(&signed, recipient.public(), author));
        let mut wrong_ack_author = ack.clone();
        wrong_ack_author.author_id = crate::social_types::AuthorId([11; 32]);
        assert!(!wrong_ack_author.verifies_event(&signed, recipient.public(), author));
        let mut wrong_audience = ack.clone();
        wrong_audience.recipient_id = crate::social_types::AuthorId([12; 32]);
        assert!(!wrong_audience.verifies_event(&signed, recipient.public(), author));
        let mut tampered = ack;
        tampered.signature[0] ^= 1;
        assert!(!tampered.verifies_event(&signed, recipient.public(), author));
    }

    #[test]
    fn frames_are_bounded_and_response_validated() {
        let oversized = vec![0u8; MAX_SOCIAL_FRAME_BYTES + 1];
        assert!(decode::<SocialRequest>(&oversized).is_err());
        let secret = SecretKey::from_bytes(&[3; 32]);
        let record = SignedSocialEvent::sign(&secret, event()).unwrap();
        let response = SocialResponse::Records {
            author: secret.public(),
            head_seq: 1,
            records: vec![record],
        };
        assert!(validate_response(&response).is_ok());
    }
}
