//! The directory's private interface, for gateways in other processes (directory.md, "Between
//! gateways and the directory"): lookups, presence, a box's start, and the stream of unlinks.
//!
//! It listens only on a private address, is not part of the directory's API, and changes with
//! the relay's own version. [`router`] serves it over an [`InProcessDirectory`];
//! [`RemoteDirectory`] is the gateway's side, a [`GatewayDirectory`] like the in-process one.
//!
//! - `POST /internal/v1/lookup` `{"ids": [...]}` answers `{"accounts": [<account> | null, ...]}`.
//! - `POST /internal/v1/presence` `{"id": ..., "heldBy": <box> | null, "previousHeldBy": <box> | null}`.
//! - `POST /internal/v1/started` `{"heldBy": <box>}`.
//! - `GET /internal/v1/unlinks` streams unlinked ids, one per line, with an empty line every
//!   15 s so a dead connection shows.
//! - `GET /internal/v1/health` answers `{"ok":true}`.

use std::net::IpAddr;
use std::path::PathBuf;
use std::time::Duration;

use axum::Json;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use opensecond_identity::{AccountId, MachineId};
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;

use crate::directory::{
    GatewayDirectory, InProcessDirectory, LookupError, MachineStatus, Presence,
};

const LOOKUP: &str = "/internal/v1/lookup";
const PRESENCE: &str = "/internal/v1/presence";
const STARTED: &str = "/internal/v1/started";
const UNLINKS: &str = "/internal/v1/unlinks";
const HEALTH: &str = "/internal/v1/health";
/// How often the unlink stream says it is alive.
const KEEP_ALIVE: Duration = Duration::from_secs(15);
/// How long a gateway waits before it dials the unlink stream again.
const REDIAL: Duration = Duration::from_secs(5);

#[derive(Debug, Serialize, Deserialize)]
struct LookupRequest {
    ids: Vec<MachineId>,
}

#[derive(Debug, Serialize, Deserialize)]
struct LookupAnswer {
    accounts: Vec<Option<AccountId>>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PresenceRequest {
    id: MachineId,
    held_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    previous_held_by: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StartedRequest {
    held_by: String,
}

/// Constant-time byte-slice equality.
fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    let mut diff = a.len() ^ b.len();
    let max_len = a.len().max(b.len());
    for i in 0..max_len {
        let ab = a.get(i).copied().unwrap_or(0);
        let bb = b.get(i).copied().unwrap_or(0);
        diff |= usize::from(ab ^ bb);
    }
    diff == 0
}

/// Whether `ip` is an address the private interface may listen on: loopback, RFC 1918 private,
/// RFC 6598 shared (`100.64.0.0/10`), link-local IPv4, or IPv6 unique-local / link-local.
#[must_use]
pub fn is_private(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            let shared = a == 100 && (b & 0b1100_0000) == 64;
            v4.is_loopback() || v4.is_private() || v4.is_link_local() || shared
        }
        IpAddr::V6(v6) => v6.is_loopback() || v6.is_unique_local() || v6.is_unicast_link_local(),
    }
}

fn unavailable(error: &LookupError) -> Response {
    tracing::warn!(%error, "the directory couldn't answer a gateway");
    StatusCode::SERVICE_UNAVAILABLE.into_response()
}

/// The private interface over `directory`, without authentication.
pub fn router(directory: InProcessDirectory) -> axum::Router {
    router_with_secret(directory, None)
}

/// The private interface over `directory`, requiring `Authorization: Bearer <secret>` when
/// `secret` is `Some`.
#[expect(
    clippy::disallowed_methods,
    reason = "a private interface between the relay's processes, not part of any API document"
)]
pub fn router_with_secret(directory: InProcessDirectory, secret: Option<String>) -> axum::Router {
    let app = axum::Router::new()
        .route(LOOKUP, post(lookup))
        .route(PRESENCE, post(presence))
        .route(STARTED, post(started))
        .route(UNLINKS, get(unlinks))
        .route(HEALTH, get(health))
        .with_state(directory);
    if let Some(secret) = secret {
        app.layer(middleware::from_fn_with_state(
            std::sync::Arc::new(secret),
            require_secret,
        ))
    } else {
        app
    }
}

async fn require_secret(
    State(expected): State<std::sync::Arc<String>>,
    request: Request,
    next: Next,
) -> Response {
    let presented = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| {
            let (scheme, token) = value.split_once(' ')?;
            scheme
                .eq_ignore_ascii_case("bearer")
                .then_some(token.trim())
        });
    if let Some(token) = presented
        && ct_eq(token.as_bytes(), expected.as_bytes())
    {
        return next.run(request).await;
    }
    let mut response = (StatusCode::UNAUTHORIZED, "unauthorized").into_response();
    response
        .headers_mut()
        .insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
    response
}

async fn health() -> Response {
    (
        [(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        )],
        r#"{"ok":true}"#,
    )
        .into_response()
}

async fn lookup(
    State(directory): State<InProcessDirectory>,
    Json(request): Json<LookupRequest>,
) -> Response {
    match directory.lookup(&request.ids).await {
        Ok(statuses) => Json(LookupAnswer {
            accounts: statuses
                .into_iter()
                .map(|status| match status {
                    MachineStatus::Linked { account } => Some(account),
                    MachineStatus::NotLinked => None,
                })
                .collect(),
        })
        .into_response(),
        Err(error) => unavailable(&error),
    }
}

async fn presence(
    State(directory): State<InProcessDirectory>,
    Json(request): Json<PresenceRequest>,
) -> Response {
    let presence = match (request.held_by, request.previous_held_by) {
        (Some(held_by), _) => Presence::Up { held_by },
        (None, Some(held_by)) => Presence::DownFrom { held_by },
        (None, None) => Presence::Down,
    };
    match directory.report(&request.id, presence).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => unavailable(&error),
    }
}

async fn started(
    State(directory): State<InProcessDirectory>,
    Json(request): Json<StartedRequest>,
) -> Response {
    match directory.started(&request.held_by).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => unavailable(&error),
    }
}

async fn unlinks(State(directory): State<InProcessDirectory>) -> Response {
    let unlinked = directory.unlinked();
    let lines = futures_util::stream::unfold(
        (unlinked, tokio::time::interval(KEEP_ALIVE)),
        |(mut unlinked, mut alive)| async move {
            let line = tokio::select! {
                id = unlinked.recv() => match id {
                    Ok(id) => format!("{id}\n"),
                    // Missed unlinks are caught by the gateways' recheck.
                    Err(broadcast::error::RecvError::Lagged(_)) => "\n".to_owned(),
                    Err(broadcast::error::RecvError::Closed) => return None,
                },
                _ = alive.tick() => "\n".to_owned(),
            };
            Some((Ok::<_, std::convert::Infallible>(line), (unlinked, alive)))
        },
    );
    Response::new(Body::from_stream(lines))
}

/// Auth and TLS options for [`RemoteDirectory::connect_with_options`].
#[derive(Clone, Debug, Default)]
pub struct RemoteOptions {
    /// Optional shared bearer secret sent as `Authorization: Bearer <secret>`.
    pub secret: Option<String>,
    /// Optional PEM certificate authority file used instead of web PKI roots for `https://`.
    pub ca: Option<PathBuf>,
}

/// The directory over its private interface, for a gateway in another process.
#[derive(Clone, Debug)]
pub struct RemoteDirectory {
    base: url::Url,
    http: reqwest::Client,
    secret: Option<String>,
    unlinks: broadcast::Sender<MachineId>,
}

/// The private interface's URL or TLS setup can't be used.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum RemoteError {
    /// It isn't `http://` or `https://` on an address.
    #[error("the directory's private interface is http(s)://<address>[:<port>]")]
    Url,
    /// The custom CA file couldn't be read or contained no certificates.
    #[error("cannot load CA certificates from {}: {reason}", path.display())]
    Ca {
        /// The CA file path.
        path: PathBuf,
        /// Why loading failed.
        reason: String,
    },
    /// The HTTP client couldn't be made.
    #[error("the HTTP client couldn't be made")]
    Client(#[source] reqwest::Error),
}

impl RemoteDirectory {
    /// The directory at `base` (`http(s)://<address>[:<port>]`), with default TLS roots and no
    /// bearer secret.
    ///
    /// # Errors
    ///
    /// [`RemoteError`] when the URL isn't valid, or the client can't be made.
    pub fn connect(base: url::Url) -> Result<Self, RemoteError> {
        Self::connect_with_options(base, RemoteOptions::default())
    }

    /// The directory at `base` (`http(s)://<address>[:<port>]`), with optional bearer secret and
    /// custom PEM CA, plus the background task that follows its unlinks.
    ///
    /// # Errors
    ///
    /// [`RemoteError`] when the URL isn't valid, the CA file can't be loaded, or the client can't
    /// be made.
    pub fn connect_with_options(
        base: url::Url,
        options: RemoteOptions,
    ) -> Result<Self, RemoteError> {
        if !matches!(base.scheme(), "http" | "https") || base.host_str().is_none() {
            return Err(RemoteError::Url);
        }
        let mut roots = rustls::RootCertStore::empty();
        if let Some(path) = options.ca {
            use rustls::pki_types::CertificateDer;
            use rustls::pki_types::pem::PemObject as _;
            let iter = CertificateDer::pem_file_iter(&path).map_err(|error| RemoteError::Ca {
                path: path.clone(),
                reason: error.to_string(),
            })?;
            for cert in iter {
                let cert = cert.map_err(|error| RemoteError::Ca {
                    path: path.clone(),
                    reason: error.to_string(),
                })?;
                roots.add(cert).map_err(|error| RemoteError::Ca {
                    path: path.clone(),
                    reason: error.to_string(),
                })?;
            }
            if roots.is_empty() {
                return Err(RemoteError::Ca {
                    path,
                    reason: "no certificate found".to_owned(),
                });
            }
        } else {
            roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        }
        #[expect(
            deprecated,
            reason = "ring stays the workspace TLS provider for static musl and cross-OS builds without CMake/NASM"
        )]
        let provider = std::sync::Arc::new(rustls::crypto::ring::default_provider());
        let tls = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|_| RemoteError::Url)?
            .with_root_certificates(roots)
            .with_no_client_auth();
        let http = reqwest::Client::builder()
            .tls_backend_preconfigured(tls)
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(5))
            .build()
            .map_err(RemoteError::Client)?;
        let (unlinks, _) = broadcast::channel(1_024);
        let directory = Self {
            base,
            http,
            secret: options.secret,
            unlinks,
        };
        tokio::spawn(follow(directory.clone()));
        Ok(directory)
    }

    fn url(&self, path: &str) -> Result<url::Url, LookupError> {
        self.base.join(path).map_err(LookupError::new)
    }

    async fn post<T: Serialize>(
        &self,
        path: &str,
        body: &T,
    ) -> Result<reqwest::Response, LookupError> {
        let mut req = self
            .http
            .post(self.url(path)?)
            .timeout(Duration::from_secs(10))
            .json(body);
        if let Some(secret) = &self.secret {
            req = req.bearer_auth(secret);
        }
        let response = req.send().await.map_err(LookupError::new)?;
        response.error_for_status().map_err(LookupError::new)
    }
}

/// Follows the unlink stream, dialling again when it drops.
async fn follow(directory: RemoteDirectory) {
    loop {
        match stream_unlinks(&directory).await {
            Ok(()) => tracing::info!("the directory's unlink stream ended; dialling again"),
            Err(error) => {
                tracing::warn!(%error, "the directory's unlink stream failed; dialling again");
            }
        }
        tokio::time::sleep(REDIAL).await;
    }
}

async fn stream_unlinks(directory: &RemoteDirectory) -> Result<(), LookupError> {
    let mut req = directory.http.get(directory.url(UNLINKS)?);
    if let Some(secret) = &directory.secret {
        req = req.bearer_auth(secret);
    }
    let mut response = req
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(LookupError::new)?;
    let mut pending = Vec::new();
    loop {
        let chunk = tokio::time::timeout(KEEP_ALIVE * 3, response.chunk())
            .await
            .map_err(LookupError::new)?
            .map_err(LookupError::new)?;
        let Some(chunk) = chunk else { return Ok(()) };
        pending.extend_from_slice(&chunk);
        while let Some(end) = pending.iter().position(|byte| *byte == b'\n') {
            let line: Vec<u8> = pending.drain(..=end).collect();
            let line = String::from_utf8_lossy(&line);
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            if let Ok(id) = line.parse::<MachineId>() {
                drop(directory.unlinks.send(id));
            }
        }
        if pending.len() > 4_096 {
            return Err(LookupError::new("a line of the unlink stream is too long"));
        }
    }
}

impl GatewayDirectory for RemoteDirectory {
    async fn lookup(&self, ids: &[MachineId]) -> Result<Vec<MachineStatus>, LookupError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let answer: LookupAnswer = self
            .post(LOOKUP, &LookupRequest { ids: ids.to_vec() })
            .await?
            .json()
            .await
            .map_err(LookupError::new)?;
        if answer.accounts.len() != ids.len() {
            return Err(LookupError::new("the directory answered the wrong count"));
        }
        Ok(answer
            .accounts
            .into_iter()
            .map(|account| match account {
                Some(account) => MachineStatus::Linked { account },
                None => MachineStatus::NotLinked,
            })
            .collect())
    }

    fn unlinked(&self) -> broadcast::Receiver<MachineId> {
        self.unlinks.subscribe()
    }

    async fn report(&self, id: &MachineId, presence: Presence) -> Result<(), LookupError> {
        let (held_by, previous_held_by) = match presence {
            Presence::Up { held_by } => (Some(held_by), None),
            Presence::Down => (None, None),
            Presence::DownFrom { held_by } => (None, Some(held_by)),
        };
        self.post(
            PRESENCE,
            &PresenceRequest {
                id: *id,
                held_by,
                previous_held_by,
            },
        )
        .await
        .map(drop)
    }

    async fn started(&self, held_by: &str) -> Result<(), LookupError> {
        self.post(
            STARTED,
            &StartedRequest {
                held_by: held_by.to_owned(),
            },
        )
        .await
        .map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_private_addresses_serve_the_interface() {
        for private in [
            "127.0.0.1",
            "10.0.0.5",
            "192.168.1.10",
            "::1",
            "fd00::2",
            "fe80::1",
        ] {
            assert!(is_private(private.parse().unwrap()), "{private}");
        }
        assert!(is_private(IpAddr::V4(std::net::Ipv4Addr::new(
            100, 64, 0, 1
        ))));
        assert!(is_private(IpAddr::V4(std::net::Ipv4Addr::new(
            100, 127, 255, 254
        ))));
        for public in [
            "0.0.0.0",
            "8.8.8.8",
            "100.63.255.254",
            "100.128.0.1",
            "::",
            "2001:db8::1",
        ] {
            assert!(!is_private(public.parse().unwrap()), "{public}");
        }
    }

    #[tokio::test]
    async fn the_url_accepts_http_and_https_only() {
        assert!(RemoteDirectory::connect("http://10.0.0.5:18981".parse().unwrap()).is_ok());
        assert!(RemoteDirectory::connect("https://10.0.0.5:18981".parse().unwrap()).is_ok());
        assert!(RemoteDirectory::connect("ftp://10.0.0.5:18981".parse().unwrap()).is_err());
    }

    #[test]
    fn constant_time_compare_checks_length_and_bytes() {
        assert!(ct_eq(b"secret", b"secret"));
        assert!(!ct_eq(b"secret", b"secreu"));
        assert!(!ct_eq(b"secret", b"secret2"));
        assert!(!ct_eq(b"", b"a"));
    }
}
