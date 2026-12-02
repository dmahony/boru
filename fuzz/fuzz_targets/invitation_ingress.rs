#![no_main]
//! Fuzz strict managed-room invitation URI and file ingress parsers.

use boru_core::invitation_ingress::{parse_invitation_file, parse_invitation_uri};
use iroh::SecretKey;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    // Use attacker-controlled bytes for both entry points. Creating a key keeps
    // any successfully parsed invitation bound to an arbitrary current identity.
    let identity = SecretKey::generate().public();
    if let Ok(uri) = std::str::from_utf8(data) {
        let _ = parse_invitation_uri(uri, identity);
    }
    let _ = parse_invitation_file("boru-invite", data, identity);
    // Also exercise extension rejection on otherwise arbitrary input.
    let _ = parse_invitation_file("txt", data, identity);
});
