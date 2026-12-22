//! Self-contained HTTP/TLS client stack for talking to the Mac helper (`HttpMacHelper`).

use std::sync::Arc;

use reqwest::{Client, Response};

/// How a client speaks HTTP.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Protocol {
    /// HTTP/2 or HTTP/1.1, whichever the other end offers.
    Any,
}

/// Why a client could not be made.
#[derive(Debug, thiserror::Error)]
pub(crate) enum ClientError {
    /// TLS could not be set up.
    #[error("TLS could not be set up")]
    Tls(#[source] rustls::Error),
    /// reqwest refused the configuration.
    #[error("the HTTP client could not be built")]
    Build(#[source] reqwest::Error),
}

/// A pooled client speaking `protocol`, without redirects or environment proxies.
pub(crate) fn client(protocol: Protocol) -> Result<Client, ClientError> {
    let mut tls = tls_config().map_err(ClientError::Tls)?;
    tls.alpn_protocols = match protocol {
        Protocol::Any => vec![b"h2".to_vec(), b"http/1.1".to_vec()],
    };
    Client::builder()
        .tls_backend_preconfigured(tls)
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .build()
        .map_err(ClientError::Build)
}

/// TLS client configuration using `ring` and the Mozilla root store.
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
