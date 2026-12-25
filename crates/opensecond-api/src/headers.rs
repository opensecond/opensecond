//! Header names and values the contract uses, beyond plain JSON bodies.
//!
//! Header names are given in lower case, as HTTP/2 writes them; HTTP/1.1 compares them without
//! regard to case.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::auth::AccessToken;

/// `Authorization: Bearer <access token>` on every request of a signed-in device.
pub const AUTHORIZATION: &str = "authorization";

/// The state's fingerprint, on a `GET /api/state` answer (200 and 304).
pub const ETAG: &str = "etag";

/// The fingerprint of the state the client holds; the server answers 304 with no body when the
/// state is still that one.
pub const IF_NONE_MATCH: &str = "if-none-match";

/// Sent with `GET /api/state` while the room is on screen in front of the person: its value is
/// the room id. For the next 10 seconds the server doesn't push that room's replies to the
/// phone, since they are being read already. Its name is in [`crate::wire`].
pub const LOOKING: &str = crate::wire::LOOKING_HEADER;

/// On the relay's plain HTTP refusals before a WebSocket upgrade: a
/// [`RelayError`](crate::relay::RelayError) code. Clients act on it, never on the status alone.
pub const OPENSECOND_RELAY_ERROR: &str = "opensecond-relay-error";

/// Optional request/response header negotiating a static Zstd dictionary on `GET /api/sync`.
pub const OPENSECOND_ZSTD_DICT: &str = "x-opensecond-zstd-dict";

/// Static Zstd dictionary version tag for `GET /api/sync` (`v1`).
pub const OPENSECOND_ZSTD_DICT_V1: &str = "v1";

/// The `Authorization` value for an access token: `Bearer <token>`.
#[must_use]
pub fn bearer(token: &AccessToken) -> String {
    format!("Bearer {}", token.expose_secret())
}

/// An entity tag as the server sent it, quotes included (`"q1w2e3"`): compare it, send it back
/// in `If-None-Match`, never look inside it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ETag(String);

impl ETag {
    /// Wraps a header value.
    #[must_use]
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// The header value.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ETag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bearer_value() {
        assert_eq!(bearer(&AccessToken::new("abc.def")), "Bearer abc.def");
    }

    #[test]
    fn etag_is_opaque_text() {
        let tag = ETag::new("\"q1w2\"");
        assert_eq!(tag.as_str(), "\"q1w2\"");
        assert_eq!(tag.to_string(), "\"q1w2\"");
    }
}
