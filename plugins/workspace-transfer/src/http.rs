//! Minimal TLS-configured HTTP client and bounded response body reader for sealed workspace
//! pull migrations and relay directory cutover.

use std::sync::Arc;

use reqwest::{Client, Response};

/// Why the HTTP client could not be constructed.
#[derive(Debug, thiserror::Error)]
#[error("the workspace transfer HTTP client could not be made")]
pub(crate) enum ClientError {
    #[error("TLS could not be set up")]
    Tls(#[source] rustls::Error),
    #[error("the HTTP client could not be built")]
    Build(#[source] reqwest::Error),
}

/// Bounded response body.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Body {
    pub(crate) bytes: Vec<u8>,
}

impl Body {
    pub(crate) fn text(&self) -> String {
        String::from_utf8_lossy(&self.bytes).into_owned()
    }
}

/// Builds a reqwest client with ring/rustls, Mozilla roots, no redirects, and no proxy.
pub(crate) fn shared_client() -> Result<Client, ClientError> {
    #[expect(
        deprecated,
        reason = "ring stays the workspace TLS provider for static musl and cross-OS builds without CMake/NASM"
    )]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let roots = rustls::RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    let mut tls = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(ClientError::Tls)?
        .with_root_certificates(roots)
        .with_no_client_auth();
    tls.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    Client::builder()
        .tls_backend_preconfigured(tls)
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .build()
        .map_err(ClientError::Build)
}

/// Reads `response`'s body up to `limit` bytes.
pub(crate) async fn read_body(
    mut response: Response,
    limit: usize,
) -> Result<Body, reqwest::Error> {
    let mut body = Body::default();
    while let Some(chunk) = response.chunk().await? {
        let room = limit - body.bytes.len();
        if chunk.len() > room {
            body.bytes.extend_from_slice(&chunk[..room]);
            break;
        }
        body.bytes.extend_from_slice(&chunk);
    }
    Ok(body)
}
