//! Fail-closed 0-RTT early-data rules for the server's sealed terminator.
//!
//! Only strictly idempotent read-only routes may execute in `Noise_IK` 0-RTT early data, and
//! any replay or timestamp rejection fails closed with HTTP `425 Too Early` before reaching
//! authentication or any route handler.

use axum::http::{Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use opensecond_sealed::ReplayRejection;

/// Metadata attached to every yamux stream opened from `Noise_IK` 0-RTT early data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct EarlyDataMeta {
    /// Non-`None` when the anti-replay cache rejected this flight-1 attempt.
    pub(crate) replay_rejected: Option<ReplayRejection>,
}

/// A malformed yamux frame sequence carried in 0-RTT early data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("invalid yamux frame sequence in 0-RTT early data")]
pub(crate) struct InvalidEarlyYamux;

/// Returns `true` only for the strictly idempotent read-only routes permitted in 0-RTT early data.
pub(crate) fn is_allowed_0rtt_request(method: &Method, path: &str) -> bool {
    *method == Method::GET
        && matches!(
            path,
            "/api/sync" | "/api/history" | "/api/state" | "/api/health"
        )
}

/// Builds the fail-closed HTTP `425 Too Early` response.
pub(crate) fn too_early_response() -> Response {
    let body = r#"{"error":"Too early: retry after handshake completion"}"#;
    (
        StatusCode::TOO_EARLY,
        [(header::CONTENT_TYPE, "application/json")],
        body,
    )
        .into_response()
}

/// Extracts every non-zero yamux stream ID referenced in `bytes`, failing closed on any
/// truncated header, non-zero version, unknown frame type, or truncated data payload.
pub(crate) fn extract_yamux_stream_ids(bytes: &[u8]) -> Result<Vec<u32>, InvalidEarlyYamux> {
    const HEADER_LEN: usize = 12;
    const TYPE_DATA: u8 = 0;
    const TYPE_WINDOW_UPDATE: u8 = 1;
    const TYPE_PING: u8 = 2;
    const TYPE_GO_AWAY: u8 = 3;

    let mut offset = 0;
    let mut ids = Vec::new();
    while offset < bytes.len() {
        let rest = &bytes[offset..];
        if rest.len() < HEADER_LEN {
            return Err(InvalidEarlyYamux);
        }
        let version = rest[0];
        let frame_type = rest[1];
        if version != 0 {
            return Err(InvalidEarlyYamux);
        }
        let stream_id = u32::from_be_bytes([rest[4], rest[5], rest[6], rest[7]]);
        let length = u32::from_be_bytes([rest[8], rest[9], rest[10], rest[11]]);
        offset += HEADER_LEN;
        match frame_type {
            TYPE_DATA => {
                let payload_len = usize::try_from(length).map_err(|_| InvalidEarlyYamux)?;
                let next = offset.checked_add(payload_len).ok_or(InvalidEarlyYamux)?;
                if next > bytes.len() {
                    return Err(InvalidEarlyYamux);
                }
                offset = next;
            }
            TYPE_WINDOW_UPDATE | TYPE_PING | TYPE_GO_AWAY => {}
            _ => return Err(InvalidEarlyYamux),
        }
        if stream_id > 0 && !ids.contains(&stream_id) {
            ids.push(stream_id);
        }
    }
    Ok(ids)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn yamux_frame(
        frame_type: u8,
        flags: u16,
        stream_id: u32,
        length: u32,
        body: &[u8],
    ) -> Vec<u8> {
        let mut out = Vec::with_capacity(12 + body.len());
        out.push(0);
        out.push(frame_type);
        out.extend_from_slice(&flags.to_be_bytes());
        out.extend_from_slice(&stream_id.to_be_bytes());
        out.extend_from_slice(&length.to_be_bytes());
        out.extend_from_slice(body);
        out
    }

    #[test]
    fn allows_only_idempotent_read_routes() {
        for path in ["/api/sync", "/api/history", "/api/state", "/api/health"] {
            assert!(is_allowed_0rtt_request(&Method::GET, path), "{path}");
        }
        for (method, path) in [
            (Method::POST, "/api/talk"),
            (Method::PUT, "/api/state"),
            (Method::PATCH, "/api/state"),
            (Method::DELETE, "/api/state"),
            (Method::GET, "/api/auth/status"),
            (Method::GET, "/api/state/extra"),
            (Method::POST, "/api/sync"),
        ] {
            assert!(
                !is_allowed_0rtt_request(&method, path),
                "{method} {path} must be rejected"
            );
        }
    }

    #[test]
    fn extracts_valid_yamux_stream_ids_and_rejects_malformed_frames() {
        let mut valid = yamux_frame(0, 1, 1, 4, b"GET ");
        valid.extend_from_slice(&yamux_frame(1, 0, 1, 65_536, &[]));
        valid.extend_from_slice(&yamux_frame(2, 1, 0, 7, &[]));
        valid.extend_from_slice(&yamux_frame(0, 2, 3, 2, b"ok"));
        assert_eq!(extract_yamux_stream_ids(&valid), Ok(vec![1, 3]));

        // Truncated header.
        assert_eq!(extract_yamux_stream_ids(&[0; 11]), Err(InvalidEarlyYamux));
        // Non-zero version.
        let mut bad_ver = yamux_frame(0, 1, 1, 0, &[]);
        bad_ver[0] = 1;
        assert_eq!(extract_yamux_stream_ids(&bad_ver), Err(InvalidEarlyYamux));
        // Unknown frame type.
        let bad_type = yamux_frame(9, 0, 1, 0, &[]);
        assert_eq!(extract_yamux_stream_ids(&bad_type), Err(InvalidEarlyYamux));
        // Truncated data payload.
        let truncated_data = yamux_frame(0, 1, 1, 10, b"short");
        assert_eq!(
            extract_yamux_stream_ids(&truncated_data),
            Err(InvalidEarlyYamux)
        );
    }
}
