//! Verify and hold updater bytes separately from the installed application.
//!
//! This module deliberately does not activate candidates. A caller may hand a
//! `StagedUpdate` to a separately designed activation/rollback controller.

use tauri_plugin_updater::Update;

/// A complete, signature-verified update bundle ready for an activation owner.
pub struct StagedUpdate {
    update: Update,
    bytes: Vec<u8>,
}

impl StagedUpdate {
    /// Download through Tauri's signed updater API and retain the verified bytes.
    ///
    /// `Update::download` rejects transport failures and verifies the bundle
    /// signature. Its streamed response is complete only after EOF; when the
    /// server supplies Content-Length, require an exact byte count as well.
    pub async fn download<C, D>(
        update: Update,
        mut on_chunk: C,
        on_download_finish: D,
    ) -> tauri_plugin_updater::Result<Self>
    where
        C: FnMut(usize, Option<u64>),
        D: FnOnce(),
    {
        let mut downloaded = 0u64;
        let mut expected = None;
        let bytes = update
            .download(
                |chunk, total| {
                    downloaded = downloaded.saturating_add(chunk as u64);
                    if total.is_some() {
                        expected = total;
                    }
                    on_chunk(chunk, total);
                },
                on_download_finish,
            )
            .await?;
        if !content_length_matches(expected, downloaded, bytes.len()) {
            return Err(tauri_plugin_updater::Error::Network(
                "Downloaded update was incomplete".into(),
            ));
        }
        // `Update::download` returns only after verifying the signature over
        // these exact bytes. Keep this wrapper's fields private so callers
        // cannot inject different bytes between verification and activation.
        Ok(Self { update, bytes })
    }

    /// Metadata useful for presenting the candidate without activating it.
    pub fn version(&self) -> &str {
        &self.update.version
    }

    /// Size of the complete verified candidate bundle.
    pub fn len(&self) -> usize {
        self.bytes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    /// Digest the exact signature-verified bytes without exposing or copying them.
    pub fn bundle_digest(&self) -> String {
        blake3::hash(&self.bytes).to_hex().to_string()
    }

    /// Transfer ownership to a future activation controller. This method does
    /// not alter the currently installed application.
    pub fn into_parts(self) -> (Update, Vec<u8>) {
        (self.update, self.bytes)
    }
}

fn content_length_matches(expected: Option<u64>, downloaded: u64, byte_len: usize) -> bool {
    expected.is_none_or(|total| total == downloaded && total == byte_len as u64)
}

#[cfg(test)]
mod tests {
    use super::content_length_matches;

    #[test]
    fn content_length_must_match_streamed_and_buffered_bytes() {
        assert!(content_length_matches(Some(12), 12, 12));
        assert!(!content_length_matches(Some(12), 11, 12));
        assert!(!content_length_matches(Some(12), 12, 11));
    }

    #[test]
    fn missing_content_length_uses_signature_verification_as_integrity_gate() {
        assert!(content_length_matches(None, 12, 12));
        assert!(content_length_matches(None, 0, 0));
    }
}
