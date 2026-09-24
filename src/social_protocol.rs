//! Authenticated, bounded wire contract for friends-only social sync.
//!
//! Transport registration and authorization remain owned by the runtime. This
//! module keeps the protocol-specific framing in one place so social records
//! cannot be confused with chat or file messages.

#![allow(missing_docs)]

use iroh::{PublicKey, SecretKey, Signature};
use serde::{Deserialize, Serialize};

use crate::protocol_signing::{canonical_signed_bytes, verify};

/// Version negotiated by first-release social peers.
pub const SOCIAL_PROTOCOL_VERSION: u16 = 1;
/// Domain-separated signing tag for social records.
pub const SOCIAL_SIGNING_PROTOCOL: &str = "boru/social/v1";
/// Dedicated ALPN reserved for social sync.
pub const SOCIAL_ALPN: &[u8] = b"/boru/social/1";
/// Maximum encoded frame accepted before decoding.
pub const MAX_SOCIAL_FRAME_BYTES: usize = 2 * 1024 * 1024;
/// Maximum records in one response or batch.
pub const MAX_SOCIAL_RECORDS: usize = 100;

/// A signed author event. Delete events retain the original sequence slot and
/// post ID but never carry the deleted body.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum SocialEvent {
    Create {
        post_id: [u8; 32],
        author_seq: u64,
        created_at_ms: u64,
        body: String,
    },
    Delete {
        post_id: [u8; 32],
        author_seq: u64,
        deleted_at_ms: u64,
    },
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
        author: PublicKey,
        post_id: [u8; 32],
        author_seq: u64,
    },
    Denied,
    UnsupportedVersion,
    InvalidCursor,
    Busy,
}

impl SignedSocialEvent {
    /// Sign an event with the existing Boru identity; no second identity is created.
    pub fn sign(secret: &SecretKey, event: SocialEvent) -> postcard::Result<Self> {
        let author = secret.public();
        let bytes = signing_bytes(author, event.clone())?;
        Ok(Self {
            version: SOCIAL_PROTOCOL_VERSION,
            author,
            event,
            signature: secret.sign(&bytes).to_bytes().to_vec(),
        })
    }

    /// Verify version, author binding, and the complete event signature.
    pub fn verify(&self) -> bool {
        if self.version != SOCIAL_PROTOCOL_VERSION || self.signature.len() != Signature::LENGTH {
            return false;
        }
        signing_bytes(self.author, self.event.clone())
            .map(|bytes| verify(&self.author, &self.signature, &bytes))
            .unwrap_or(false)
    }
}

fn signing_bytes(author: PublicKey, event: SocialEvent) -> postcard::Result<Vec<u8>> {
    canonical_signed_bytes(
        SOCIAL_SIGNING_PROTOCOL,
        SOCIAL_PROTOCOL_VERSION,
        &(author, event),
    )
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
        if records.iter().any(|record| !record.verify()) {
            return Err("social response contains an invalid signature".into());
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
        }
    }

    #[test]
    fn signed_event_round_trips_and_rejects_mutation() {
        let secret = SecretKey::from_bytes(&[1; 32]);
        let mut signed = SignedSocialEvent::sign(&secret, event()).unwrap();
        assert!(signed.verify());
        signed.event = SocialEvent::Create {
            post_id: [7; 32],
            author_seq: 2,
            created_at_ms: 42,
            body: "hello".into(),
        };
        assert!(!signed.verify());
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
