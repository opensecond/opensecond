//! Zero-knowledge forwarding guard for live-screen `Selkies` signaling envelopes.
//!
//! The relay never decodes, persists, or buffers video frames or screen media. Any forwarded
//! screen-signaling frame or upgrade header checked through [`ScreenSignalGuard`] must stay
//! within `opensecond-screen`'s bounded envelope size (`MAX_SIGNAL_ENVELOPE_BYTES`) and must
//! never carry legacy HTTP `Basic` authentication.

use opensecond_screen::{
    EndpointError, MAX_SIGNAL_ENVELOPE_BYTES, SignalEnvelope, SignalError, reject_static_basic_auth,
};

/// Contract marker: the relay never stores or caches live-screen video frames or media.
pub const STORES_MEDIA_FRAMES: bool = false;

/// Refusal returned when a forwarded screen-signaling frame or header violates zero-knowledge
/// relay policy.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ScreenSignalRefusal {
    /// Static `Basic` auth or embedded credentials appeared on a screen-signaling upgrade.
    #[error("static Basic auth is forbidden on screen-signaling channels")]
    StaticBasicAuth(#[from] EndpointError),
    /// Encoded signaling payload exceeded the bounded signaling frame ceiling.
    #[error("signaling frame rejected by zero-knowledge size bound: {0}")]
    FrameTooLarge(#[from] SignalError),
}

/// Stateless zero-knowledge guard for screen-signaling frames traversing the relay gateway.
#[derive(Debug, Clone, Copy, Default)]
pub struct ScreenSignalGuard;

impl ScreenSignalGuard {
    /// Maximum encoded signaling payload length forwarded by the relay (`72 KiB`).
    pub const MAX_ENVELOPE_BYTES: usize = MAX_SIGNAL_ENVELOPE_BYTES;

    /// Always returns `true`: the relay forwards bounded signaling envelopes without storing
    /// screen frames or media streams.
    #[must_use]
    pub const fn is_zero_knowledge_channel() -> bool {
        !STORES_MEDIA_FRAMES
    }

    /// Rejects legacy static HTTP `Basic` auth headers and embedded URI credentials before
    /// forwarding a screen-signaling upgrade.
    ///
    /// # Errors
    ///
    /// Returns [`ScreenSignalRefusal::StaticBasicAuth`] when `authorization` carries `Basic`
    /// auth or embedded credentials.
    pub fn check_authorization_header(
        authorization: Option<&str>,
    ) -> Result<(), ScreenSignalRefusal> {
        if let Some(value) = authorization {
            reject_static_basic_auth(value)?;
        }
        Ok(())
    }

    /// Enforces `opensecond-screen`'s bounded signaling envelope limit so media frames cannot be
    /// smuggled or buffered on the signaling channel.
    ///
    /// # Errors
    ///
    /// Returns [`ScreenSignalRefusal::FrameTooLarge`] when `raw_len` exceeds
    /// [`Self::MAX_ENVELOPE_BYTES`].
    pub const fn check_frame_len(raw_len: usize) -> Result<(), ScreenSignalRefusal> {
        match SignalEnvelope::validate_encoded_size(raw_len) {
            Ok(()) => Ok(()),
            Err(err) => Err(ScreenSignalRefusal::FrameTooLarge(err)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforces_zero_knowledge_contract_and_size_bound() {
        const { assert!(!STORES_MEDIA_FRAMES) };
        assert!(ScreenSignalGuard::is_zero_knowledge_channel());
        assert!(ScreenSignalGuard::check_frame_len(0).is_ok());
        assert!(ScreenSignalGuard::check_frame_len(MAX_SIGNAL_ENVELOPE_BYTES).is_ok());
        assert!(matches!(
            ScreenSignalGuard::check_frame_len(MAX_SIGNAL_ENVELOPE_BYTES + 1),
            Err(ScreenSignalRefusal::FrameTooLarge(_))
        ));
    }

    #[test]
    fn rejects_static_basic_auth_and_allows_bearer_or_absent() {
        assert!(ScreenSignalGuard::check_authorization_header(None).is_ok());
        assert!(
            ScreenSignalGuard::check_authorization_header(Some("Bearer ephemeral-session")).is_ok()
        );
        assert!(matches!(
            ScreenSignalGuard::check_authorization_header(Some("Basic dXNlcjpwYXNz")),
            Err(ScreenSignalRefusal::StaticBasicAuth(_))
        ));
        assert!(matches!(
            ScreenSignalGuard::check_authorization_header(Some("user:pass@127.0.0.1:8080")),
            Err(ScreenSignalRefusal::StaticBasicAuth(_))
        ));
    }
}
