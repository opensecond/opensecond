//! What the push services send through: the server's one HTTP client ([`opensecond_server_foundation::http`]),
//! adapted to [`opensecond_push::PushHttpTransport`] with a time limit on each exchange and a
//! cap on how much of an answer is read.

use std::time::Duration;

use axum::body::Bytes;
use axum::http::{Method, Request, Version};
use opensecond_push::{HttpMethod, HttpRequest, HttpResponse, PushHttpTransport, TransportError};
use reqwest::Client;

use opensecond_server_foundation::error_chain as chain;
use opensecond_server_foundation::http::{ClientError, Protocol, client, read_body};

/// How long one request to a push service may take, from sending to the whole answer.
pub(super) const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// The longest answer read from a push service; the rest is dropped.
const ANSWER_LIMIT: usize = 64 * 1024;

/// Why a push service's HTTP client could not be made.
#[derive(Debug, thiserror::Error)]
pub(super) enum HttpError {
    /// The client could not be made.
    #[error("the HTTP client could not be made")]
    Client(#[source] ClientError),
}

/// A pooled HTTPS client for one push service implementing [`PushHttpTransport`].
#[derive(Clone, Debug)]
pub(super) struct HttpClient {
    client: Client,
}

impl HttpClient {
    /// A client speaking `protocol`.
    pub(super) fn new(protocol: Protocol) -> Result<Self, HttpError> {
        Ok(Self {
            client: client(protocol).map_err(HttpError::Client)?,
        })
    }
}

impl PushHttpTransport for HttpClient {
    async fn send(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
        let method = match request.method {
            HttpMethod::Get => Method::GET,
            HttpMethod::Post => Method::POST,
            HttpMethod::Put => Method::PUT,
            HttpMethod::Delete => Method::DELETE,
        };
        let mut builder = self
            .client
            .request(method, &request.url)
            .timeout(REQUEST_TIMEOUT);
        for (name, value) in &request.headers {
            builder = builder.header(name.as_str(), value.as_str());
        }
        if let Some(body) = request.body {
            builder = builder.body(body);
        }
        let response = builder.send().await.map_err(|err| {
            if err.is_timeout() {
                TransportError::Timeout
            } else {
                TransportError::Network(chain(&err))
            }
        })?;
        let status = response.status().as_u16();
        let headers = response
            .headers()
            .iter()
            .filter_map(|(name, value)| {
                value
                    .to_str()
                    .ok()
                    .map(|text| (name.as_str().to_owned(), text.to_owned()))
            })
            .collect();
        // Over the limit, the status is what counts.
        let body = read_body(response, ANSWER_LIMIT)
            .await
            .map_err(|err| TransportError::Network(chain(&err)))?;
        let bytes = if body.cut { Vec::new() } else { body.bytes };
        Ok(HttpResponse {
            status,
            headers,
            body: bytes,
        })
    }
}

/// Converts an [`HttpRequest`] into an `axum::http::Request<Bytes>` with HTTP `version`.
pub(super) fn to_axum_request(
    request: HttpRequest,
    version: Version,
) -> Result<Request<Bytes>, axum::http::Error> {
    let mut builder = Request::builder()
        .method(request.method.as_str())
        .uri(request.url)
        .version(version);
    for (name, value) in request.headers {
        builder = builder.header(name, value);
    }
    let body = request.body.map_or_else(Bytes::new, Bytes::from);
    builder.body(body)
}
