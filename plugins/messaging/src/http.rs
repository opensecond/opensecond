//! Self-contained TLS configuration and bounded HTTP body reader for messaging adapters.

use std::sync::Arc;

use reqwest::Response;

/// TLS client configuration using `ring` and the Mozilla root store (shared by Slack Socket Mode
/// and the messaging HTTP client).
///
/// # Errors
///
/// [`rustls::Error`] when safe protocol versions cannot be configured.
pub(crate) fn tls_config() -> Result<rustls::ClientConfig, rustls::Error> {
    #[expect(
        deprecated,
        reason = "ring stays the workspace TLS provider for static musl and cross-OS builds without CMake/NASM"
    )]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let roots = rustls::RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    Ok(rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .with_root_certificates(roots)
        .with_no_client_auth())
}

/// An answer's body, read up to `limit` bytes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Body {
    /// What was read: all of it, or the first `limit` bytes.
    pub(crate) bytes: Vec<u8>,
    /// The body went on past `limit`; the rest was not read.
    pub(crate) cut: bool,
}

/// Reads `response`'s body, stopping after `limit` bytes.
pub(crate) async fn read_body(
    mut response: Response,
    limit: usize,
) -> Result<Body, reqwest::Error> {
    let mut body = Body::default();
    while let Some(chunk) = response.chunk().await? {
        let room = limit - body.bytes.len();
        if chunk.len() > room {
            body.bytes.extend_from_slice(&chunk[..room]);
            body.cut = true;
            break;
        }
        body.bytes.extend_from_slice(&chunk);
    }
    Ok(body)
}
