//! The relay's one listener: HTTP/1.1, over TLS the relay ends itself or plain behind a
//! reverse proxy, dispatching the gateway's two paths to it and the directory's to the
//! directory.
//!
//! **Client addresses.** The relay's limits count client addresses. Behind a reverse proxy, the
//! address is read from the header the proxy sets, and only on connections from a trusted
//! proxy's address; anywhere else the header is ignored and the connection's own address
//! counts.

use std::convert::Infallible;
use std::fmt;
use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use http::{HeaderMap, Request, Response, StatusCode};
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::{TokioIo, TokioTimer};
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;
use tower::Service as _;

use crate::gateway::{self, ClientAddr, Gateway, Metrics};

/// The longest request head the relay reads (431 `too-large` past it).
pub const MAX_HEAD: usize = 8 * 1024;
/// From TLS to the request head (relay.md's first deadline).
const HEAD_DEADLINE: Duration = Duration::from_secs(10);
/// How long open directory requests may take to finish at shutdown.
const REQUEST_GRACE: Duration = Duration::from_secs(10);
/// rustls's buffer of bytes waiting to be written, per connection.
const TLS_BUFFER: usize = 64 * 1024;

/// An address range: an address and a prefix length.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cidr {
    network: IpAddr,
    prefix: u8,
}

/// Not an address or an address range.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("not an address or an address range (`203.0.113.0/24`, `2001:db8::/32`): {0}")]
pub struct BadCidr(String);

impl FromStr for Cidr {
    type Err = BadCidr;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let bad = || BadCidr(text.to_owned());
        let (address, prefix) = match text.trim().split_once('/') {
            Some((address, prefix)) => (address, Some(prefix)),
            None => (text.trim(), None),
        };
        let network: IpAddr = address.parse().map_err(|_| bad())?;
        let max = if network.is_ipv4() { 32 } else { 128 };
        let prefix = match prefix {
            Some(prefix) => prefix.parse().map_err(|_| bad())?,
            None => max,
        };
        if prefix > max {
            return Err(bad());
        }
        Ok(Self { network, prefix })
    }
}

impl fmt::Display for Cidr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.network, self.prefix)
    }
}

impl Cidr {
    /// Whether `ip` is in the range (an IPv4-mapped IPv6 address as its IPv4 address).
    #[must_use]
    pub fn contains(&self, ip: IpAddr) -> bool {
        let ip = ip.to_canonical();
        match (self.network, ip) {
            (IpAddr::V4(network), IpAddr::V4(ip)) => {
                let mask = u32::MAX
                    .checked_shl(32 - u32::from(self.prefix))
                    .unwrap_or(0);
                u32::from(network) & mask == u32::from(ip) & mask
            }
            (IpAddr::V6(network), IpAddr::V6(ip)) => {
                let mask = u128::MAX
                    .checked_shl(128 - u32::from(self.prefix))
                    .unwrap_or(0);
                u128::from(network) & mask == u128::from(ip) & mask
            }
            _ => false,
        }
    }
}

/// The header a trusted proxy puts the client's address in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum ClientHeader {
    /// `X-Forwarded-For`: the right-most address that isn't a trusted proxy's (what Caddy,
    /// nginx and Traefik append).
    XForwardedFor,
    /// `X-Real-IP`, one address.
    XRealIp,
    /// `CF-Connecting-IP`, one address.
    CfConnectingIp,
    /// None: always the connection's own address.
    None,
}

/// Where client addresses come from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProxySettings {
    /// The proxies whose header is believed.
    pub trusted: Vec<Cidr>,
    /// The header.
    pub header: ClientHeader,
}

impl ProxySettings {
    /// The client's address on a connection from `peer` with `headers`.
    #[must_use]
    pub fn client(&self, peer: IpAddr, headers: &HeaderMap) -> IpAddr {
        let trusted = |ip: IpAddr| self.trusted.iter().any(|range| range.contains(ip));
        if !trusted(peer) {
            return peer;
        }
        let single = |name: &str| {
            headers
                .get(name)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.trim().parse::<IpAddr>().ok())
        };
        let found = match self.header {
            ClientHeader::None => None,
            ClientHeader::XRealIp => single("x-real-ip"),
            ClientHeader::CfConnectingIp => single("cf-connecting-ip"),
            ClientHeader::XForwardedFor => {
                let mut hops: Vec<IpAddr> = Vec::new();
                for value in headers.get_all("x-forwarded-for") {
                    let Ok(value) = value.to_str() else {
                        return peer;
                    };
                    for hop in value.split(',') {
                        match hop.trim().parse() {
                            Ok(ip) => hops.push(ip),
                            // A hop that doesn't read can't be passed over safely.
                            Err(_) => return peer,
                        }
                    }
                }
                hops.into_iter().rev().find(|ip| !trusted(*ip))
            }
        };
        found.map_or(peer, |ip| ip.to_canonical())
    }
}

/// The relay's processes behind its one listener.
pub struct Front {
    /// The gateway, for `/v1/uplink` and `/v1/sealed/<id>`.
    pub gateway: Option<Arc<Gateway>>,
    /// The directory's API.
    pub directory: Option<axum::Router>,
    /// Whether the directory gets every other path (`--role directory`), or only its own.
    pub directory_only: bool,
    /// Where client addresses come from.
    pub proxy: ProxySettings,
    /// The relay's metrics.
    pub metrics: Arc<Metrics>,
}

impl fmt::Debug for Front {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Front")
            .field("gateway", &self.gateway.is_some())
            .field("directory", &self.directory.is_some())
            .finish_non_exhaustive()
    }
}

/// The request head's size, as near as its parts tell it.
fn head_size<B>(request: &Request<B>) -> usize {
    let line = request.method().as_str().len()
        + request
            .uri()
            .path_and_query()
            .map_or(1, |path| path.as_str().len())
        + 12;
    request.headers().iter().fold(line, |size, (name, value)| {
        size + name.as_str().len() + value.len() + 4
    }) + 2
}

impl Front {
    async fn answer(
        self: Arc<Self>,
        request: Request<Incoming>,
        peer: SocketAddr,
    ) -> Response<Body> {
        if head_size(&request) > MAX_HEAD {
            self.metrics.refused("431");
            return gateway::refusal(
                StatusCode::REQUEST_HEADER_FIELDS_TOO_LARGE,
                "too-large",
                None,
            );
        }
        let path = request.uri().path();
        if path == "/ping" || path == "/health" {
            return match *request.method() {
                http::Method::GET | http::Method::HEAD => {
                    let body = if request.method() == http::Method::HEAD {
                        Body::empty()
                    } else {
                        Body::from(r#"{"ok":true}"#)
                    };
                    let mut response = Response::new(body);
                    let headers = response.headers_mut();
                    headers.insert(
                        http::header::CONTENT_TYPE,
                        http::HeaderValue::from_static("application/json"),
                    );
                    headers.insert(
                        http::header::CACHE_CONTROL,
                        http::HeaderValue::from_static("no-store"),
                    );
                    headers.insert(
                        http::header::ACCESS_CONTROL_ALLOW_ORIGIN,
                        http::HeaderValue::from_static("*"),
                    );
                    response
                }
                _ => {
                    let mut response = gateway::refusal(
                        StatusCode::METHOD_NOT_ALLOWED,
                        "method-not-allowed",
                        None,
                    );
                    response.headers_mut().insert(
                        http::header::ALLOW,
                        http::HeaderValue::from_static("GET, HEAD"),
                    );
                    response
                }
            };
        }
        if let Some(gateway) = &self.gateway
            && let Some(route) = gateway::route(path)
        {
            let client = ClientAddr::of(self.proxy.client(peer.ip(), request.headers()));
            return gateway.handle(route, request, client);
        }
        let to_directory = self.directory_only
            || path == opensecond_api::directory::GATEWAYS
            || path == opensecond_api::directory::MACHINES
            || path.starts_with("/v1/machines/");
        if let (Some(directory), true) = (&self.directory, to_directory) {
            let mut directory = directory.clone();
            return match directory.call(request.map(Body::new)).await {
                Ok(response) => response,
                Err(never) => match never {},
            };
        }
        self.metrics.refused("404");
        gateway::refusal(StatusCode::NOT_FOUND, "unknown-path", None)
    }
}

/// Serves `front` on `listener`, with `tls` if the relay ends TLS, until `stop` resolves; then
/// stops accepting and lets open directory requests finish. Upgraded connections are the
/// gateway's, which drains them itself.
pub async fn serve(
    listener: TcpListener,
    tls: Option<Arc<rustls::ServerConfig>>,
    front: Arc<Front>,
    stop: impl Future<Output = ()>,
) {
    let acceptor = tls.map(TlsAcceptor::from);
    // Each connection holds a clone until it ends; a stop asks them to finish.
    let open = Arc::new(());
    let (closing, closed) = tokio::sync::watch::channel(false);
    let mut stop = std::pin::pin!(stop);
    loop {
        let (tcp, peer) = tokio::select! {
            () = &mut stop => break,
            accepted = listener.accept() => match accepted {
                Ok(accepted) => accepted,
                Err(error) => {
                    // Out of file descriptors, most likely: wait a moment rather than spin.
                    tracing::warn!(%error, "cannot accept a connection");
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    continue;
                }
            },
        };
        drop(tcp.set_nodelay(true));
        let front = Arc::clone(&front);
        let acceptor = acceptor.clone();
        let open = Arc::clone(&open);
        let mut closed = closed.clone();
        tokio::spawn(async move {
            let service = service_fn(move |request: Request<Incoming>| {
                let front = Arc::clone(&front);
                async move { Ok::<_, Infallible>(front.answer(request, peer).await) }
            });
            let mut http = http1::Builder::new();
            http.timer(TokioTimer::new())
                .header_read_timeout(HEAD_DEADLINE)
                .max_buf_size(2 * MAX_HEAD);
            if let Some(acceptor) = acceptor {
                let Ok(Ok(mut stream)) =
                    tokio::time::timeout(HEAD_DEADLINE, acceptor.accept(tcp)).await
                else {
                    return;
                };
                stream.get_mut().1.set_buffer_limit(Some(TLS_BUFFER));
                let connection = http
                    .serve_connection(TokioIo::new(stream), service)
                    .with_upgrades();
                until_closed(connection, &mut closed).await;
            } else {
                let connection = http
                    .serve_connection(TokioIo::new(tcp), service)
                    .with_upgrades();
                until_closed(connection, &mut closed).await;
            }
            drop(open);
        });
    }
    closing.send_replace(true);
    let deadline = tokio::time::Instant::now() + REQUEST_GRACE;
    while Arc::strong_count(&open) > 1 && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    if Arc::strong_count(&open) > 1 {
        tracing::warn!("directory requests were still open at shutdown");
    }
}

/// Serves `connection` until it ends; once `closed` turns true, it finishes the request in
/// hand and ends. An upgraded connection has left it by then: the gateway holds it.
async fn until_closed<I, S>(
    connection: http1::UpgradeableConnection<I, S>,
    closed: &mut tokio::sync::watch::Receiver<bool>,
) where
    I: hyper::rt::Read + hyper::rt::Write + Unpin + Send + 'static,
    S: hyper::service::HttpService<Incoming, ResBody = Body>,
    S::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    let mut connection = std::pin::pin!(connection);
    tokio::select! {
        _ = connection.as_mut() => return,
        _ = closed.wait_for(|closed| *closed) => {}
    }
    connection.as_mut().graceful_shutdown();
    drop(connection.await);
}

/// Serves the metrics on `listener`: `GET /metrics`, in Prometheus' text format.
pub async fn serve_metrics(listener: TcpListener, metrics: Arc<Metrics>) {
    loop {
        let Ok((tcp, _)) = listener.accept().await else {
            tokio::time::sleep(Duration::from_millis(50)).await;
            continue;
        };
        let metrics = Arc::clone(&metrics);
        tokio::spawn(async move {
            let service = service_fn(move |request: Request<Incoming>| {
                let metrics = Arc::clone(&metrics);
                async move {
                    let mut response = if request.uri().path() == "/metrics" {
                        let mut response = Response::new(Body::from(metrics.render()));
                        response.headers_mut().insert(
                            http::header::CONTENT_TYPE,
                            http::HeaderValue::from_static("text/plain; version=0.0.4"),
                        );
                        response
                    } else {
                        Response::new(Body::empty())
                    };
                    if request.uri().path() != "/metrics" {
                        *response.status_mut() = StatusCode::NOT_FOUND;
                    }
                    Ok::<_, Infallible>(response)
                }
            });
            drop(
                http1::Builder::new()
                    .timer(TokioTimer::new())
                    .header_read_timeout(HEAD_DEADLINE)
                    .serve_connection(TokioIo::new(tcp), service)
                    .await,
            );
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(pairs: &[(&str, &str)]) -> HeaderMap {
        let mut map = HeaderMap::new();
        for (name, value) in pairs {
            map.append(
                http::HeaderName::from_bytes(name.as_bytes()).unwrap(),
                value.parse().unwrap(),
            );
        }
        map
    }

    #[test]
    fn ranges_read_and_contain() {
        let range: Cidr = "203.0.113.0/24".parse().unwrap();
        assert!(range.contains("203.0.113.9".parse().unwrap()));
        assert!(range.contains("::ffff:203.0.113.9".parse().unwrap()));
        assert!(!range.contains("203.0.114.1".parse().unwrap()));
        let v6: Cidr = "2001:db8::/32".parse().unwrap();
        assert!(v6.contains("2001:db8:ffff::1".parse().unwrap()));
        let all: Cidr = "0.0.0.0/0".parse().unwrap();
        assert!(all.contains("8.8.8.8".parse().unwrap()));
        let one: Cidr = "::1".parse().unwrap();
        assert!(one.contains("::1".parse().unwrap()));
        assert!("203.0.113.0/33".parse::<Cidr>().is_err());
        assert!("relay".parse::<Cidr>().is_err());
    }

    #[test]
    fn the_header_counts_only_from_a_trusted_proxy() {
        let proxy = ProxySettings {
            trusted: vec![
                "127.0.0.1".parse().unwrap(),
                "203.0.113.0/24".parse().unwrap(),
            ],
            header: ClientHeader::XForwardedFor,
        };
        let loopback: IpAddr = "127.0.0.1".parse().unwrap();
        let forwarded = headers(&[("x-forwarded-for", "198.51.100.7, 203.0.113.5")]);
        assert_eq!(
            proxy.client(loopback, &forwarded),
            "198.51.100.7".parse::<IpAddr>().unwrap()
        );
        let stranger: IpAddr = "192.0.2.1".parse().unwrap();
        assert_eq!(proxy.client(stranger, &forwarded), stranger);
        // A client can't put its own address in front: the right-most untrusted hop counts.
        let spoofed = headers(&[("x-forwarded-for", "1.1.1.1, 198.51.100.7")]);
        assert_eq!(
            proxy.client(loopback, &spoofed),
            "198.51.100.7".parse::<IpAddr>().unwrap()
        );
        assert_eq!(proxy.client(loopback, &headers(&[])), loopback);
        let single = ProxySettings {
            trusted: vec!["198.51.100.0/24".parse().unwrap()],
            header: ClientHeader::CfConnectingIp,
        };
        let edge: IpAddr = "198.51.100.20".parse().unwrap();
        let from_proxy = headers(&[("cf-connecting-ip", "2001:db8::5")]);
        assert_eq!(
            single.client(edge, &from_proxy),
            "2001:db8::5".parse::<IpAddr>().unwrap()
        );
    }
}
