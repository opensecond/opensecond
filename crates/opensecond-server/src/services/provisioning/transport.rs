//! Bounded, SSRF-safe `reqwest` transport for `opensecond-provisioner` and secret scrubbing.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

use opensecond_provisioner::{HttpRequest, HttpResponse, HttpTransport, Method, TransportError};
use reqwest::Client;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use tokio_util::sync::CancellationToken;
use url::{Host, Url};

use crate::http::{read_body, tls_config};

const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_RESPONSE_BYTES: usize = 4 * 1024 * 1024;

/// `HttpTransport` backed by `reqwest` (`ring` TLS + Mozilla roots, redirects disabled, no proxy).
#[derive(Clone, Debug)]
pub(crate) struct ReqwestTransport {
    allow_loopback_http: bool,
    allowed_hosts: Vec<String>,
    cancel: Option<CancellationToken>,
}

impl ReqwestTransport {
    /// Builds a transport restricted to `allowed_hosts` (HTTPS-only unless `allow_loopback_http`
    /// is enabled for loopback test servers).
    pub(crate) fn new(
        allowed_hosts: Vec<String>,
        allow_loopback_http: bool,
        cancel: Option<CancellationToken>,
    ) -> Self {
        Self {
            allow_loopback_http,
            allowed_hosts,
            cancel,
        }
    }

    async fn resolve_pinned_client(&self, parsed: &Url) -> Result<Client, TransportError> {
        let host = parsed
            .host_str()
            .ok_or_else(|| TransportError::new("provider URL is missing a host"))?;
        let port = parsed
            .port_or_known_default()
            .ok_or_else(|| TransportError::new("provider URL has no known port"))?;
        let loopback = is_loopback_url(parsed);

        if !(self.allow_loopback_http && loopback) {
            match parsed.host() {
                Some(Host::Ipv4(ip)) => {
                    if is_non_public_ip(IpAddr::V4(ip)) {
                        return Err(TransportError::new(
                            "refused non-public provider IPv4 address",
                        ));
                    }
                    return build_client(None);
                }
                Some(Host::Ipv6(ip)) => {
                    if is_non_public_ip(IpAddr::V6(ip)) {
                        return Err(TransportError::new(
                            "refused non-public provider IPv6 address",
                        ));
                    }
                    return build_client(None);
                }
                Some(Host::Domain(domain)) => {
                    let addrs: Vec<SocketAddr> = tokio::net::lookup_host((domain, port))
                        .await
                        .map_err(|err| {
                            TransportError::new(format!("DNS lookup failed for {domain}: {err}"))
                        })?
                        .collect();
                    if addrs.is_empty() {
                        return Err(TransportError::new(format!(
                            "DNS lookup returned no addresses for {domain}"
                        )));
                    }
                    if addrs.iter().any(|addr| is_non_public_ip(addr.ip())) {
                        return Err(TransportError::new(format!(
                            "refused non-public resolved address for {domain}"
                        )));
                    }
                    return build_client(Some((domain, &addrs)));
                }
                None => {
                    return Err(TransportError::new("provider URL has no host"));
                }
            }
        }
        let _ = host;
        build_client(None)
    }
}

impl HttpTransport for ReqwestTransport {
    async fn send(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
        if self
            .cancel
            .as_ref()
            .is_some_and(CancellationToken::is_cancelled)
            && request.method != Method::Delete
        {
            return Ok(HttpResponse::new(
                499,
                r#"{"message":"canceled by operator"}"#,
            ));
        }

        let parsed = Url::parse(&request.url)
            .map_err(|err| TransportError::new(format!("invalid provider URL: {err}")))?;
        if !parsed.username().is_empty() || parsed.password().is_some() {
            return Err(TransportError::new(
                "provider URL must not contain embedded credentials",
            ));
        }

        let loopback = is_loopback_url(&parsed);
        match parsed.scheme() {
            "https" => {}
            "http" if self.allow_loopback_http && loopback => {}
            _ => {
                return Err(TransportError::new(
                    "provider URL must use https:// (http:// is allowed only for loopback tests)",
                ));
            }
        }

        let host = parsed
            .host_str()
            .ok_or_else(|| TransportError::new("provider URL is missing a host"))?;
        if !self
            .allowed_hosts
            .iter()
            .any(|allowed| allowed.eq_ignore_ascii_case(host))
        {
            return Err(TransportError::new(format!(
                "provider host `{host}` is not on the allow-list"
            )));
        }

        let client = self.resolve_pinned_client(&parsed).await?;

        let method = match request.method {
            Method::Get => reqwest::Method::GET,
            Method::Post => reqwest::Method::POST,
            Method::Delete => reqwest::Method::DELETE,
        };
        let mut headers = HeaderMap::with_capacity(request.headers.len());
        for (name, value) in &request.headers {
            let header_name = HeaderName::from_bytes(name.as_bytes()).map_err(|_| {
                TransportError::new(format!("invalid request header name `{name}`"))
            })?;
            let mut header_value = HeaderValue::from_str(value).map_err(|_| {
                TransportError::new(format!("invalid request header value for `{name}`"))
            })?;
            if header_name == reqwest::header::AUTHORIZATION {
                header_value.set_sensitive(true);
            }
            headers.append(header_name, header_value);
        }

        let mut builder = client.request(method, parsed).headers(headers);
        if let Some(body) = request.body {
            builder = builder.body(body);
        }

        let response = builder
            .send()
            .await
            .map_err(describe_reqwest_error)
            .map_err(TransportError::new)?;

        if !(self.allow_loopback_http && loopback)
            && let Some(remote) = response.remote_addr()
            && is_non_public_ip(remote.ip())
        {
            return Err(TransportError::new(
                "connected provider peer resolved to a non-public address",
            ));
        }

        let status = response.status().as_u16();
        let body = read_body(response, MAX_RESPONSE_BYTES)
            .await
            .map_err(describe_reqwest_error)
            .map_err(TransportError::new)?;
        if body.cut {
            return Err(TransportError::new(
                "provider response exceeded maximum allowed size",
            ));
        }

        Ok(HttpResponse {
            status,
            body: body.bytes,
        })
    }
}

fn build_client(resolve_override: Option<(&str, &[SocketAddr])>) -> Result<Client, TransportError> {
    let tls =
        tls_config().map_err(|err| TransportError::new(format!("TLS setup failed: {err}")))?;
    let mut builder = Client::builder()
        .tls_backend_preconfigured(tls)
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(REQUEST_TIMEOUT);
    if let Some((domain, addrs)) = resolve_override {
        builder = builder.resolve_to_addrs(domain, addrs);
    }
    builder
        .build()
        .map_err(describe_reqwest_error)
        .map_err(TransportError::new)
}

fn describe_reqwest_error(err: reqwest::Error) -> String {
    let clean = err.without_url();
    if clean.is_timeout() {
        "request timed out".to_owned()
    } else if clean.is_connect() {
        format!("connection error: {clean}")
    } else {
        clean.to_string()
    }
}

/// Whether `url` points strictly at a loopback host (`127.0.0.1`, `[::1]`, or `localhost`).
pub(crate) fn is_loopback_url(url: &Url) -> bool {
    match url.host() {
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        Some(Host::Domain(domain)) => domain.eq_ignore_ascii_case("localhost"),
        None => false,
    }
}

/// Whether `ip` is non-public (loopback, RFC1918 private, link-local, CGNAT, ULA, multicast, or
/// unspecified) and therefore blocked from SSRF targets in production.
pub(crate) fn is_non_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_non_public_v4(v4),
        IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return is_non_public_v4(mapped);
            }
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (v6.segments()[0] & 0xfe00) == 0xfc00
                || (v6.segments()[0] & 0xffc0) == 0xfe80
        }
    }
}

fn is_non_public_v4(v4: Ipv4Addr) -> bool {
    let [a, b, _, _] = v4.octets();
    let is_cgnat = a == 100 && (64..=127).contains(&b);
    let is_benchmark = a == 198 && (18..=19).contains(&b);
    v4.is_loopback()
        || v4.is_private()
        || v4.is_link_local()
        || v4.is_broadcast()
        || v4.is_documentation()
        || v4.is_multicast()
        || v4.is_unspecified()
        || a == 0
        || is_cgnat
        || is_benchmark
        || a >= 240
}

/// Replaces any occurrence of non-empty secret strings in `text` with `"[redacted]"`.
pub(crate) fn scrub_secrets(text: &str, secrets: &[&str]) -> String {
    let mut scrubbed = text.to_owned();
    for secret in secrets {
        if secret.is_empty() {
            continue;
        }
        let bearer = format!("Bearer {secret}");
        if scrubbed.contains(&bearer) {
            scrubbed = scrubbed.replace(&bearer, "Bearer [redacted]");
        }
        if secret.len() >= 6 {
            if scrubbed.contains(secret) {
                scrubbed = scrubbed.replace(secret, "[redacted]");
            }
        } else if scrubbed == *secret {
            "[redacted]".clone_into(&mut scrubbed);
        }
    }
    scrubbed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_public_ip_blocks_private_loopback_metadata_and_cgnat() {
        for addr in [
            "127.0.0.1",
            "10.0.0.5",
            "172.16.0.5",
            "192.168.1.10",
            "169.254.169.254",
            "100.64.0.5",
            "0.0.0.0",
            "::1",
            "fc00::1",
            "fe80::1",
            "::ffff:169.254.169.254",
        ] {
            let ip: IpAddr = addr.parse().unwrap();
            assert!(is_non_public_ip(ip), "{addr} should be blocked");
        }
        for public in [
            "1.1.1.1",
            "8.8.8.8",
            "104.16.181.15",
            "2606:4700:4700::1111",
        ] {
            let ip: IpAddr = public.parse().unwrap();
            assert!(!is_non_public_ip(ip), "{public} should be allowed");
        }
    }

    #[test]
    fn scrub_secrets_redacts_tokens_and_join_codes() {
        let out = scrub_secrets(
            "upstream error with Bearer tok_aaaaaaaaaaaa and code oswt_aaaaaaaaaaa",
            &["tok_aaaaaaaaaaaa", "oswt_aaaaaaaaaaa"],
        );
        assert!(!out.contains("tok_aaaaaaaaaaaa"));
        assert!(!out.contains("oswt_aaaaaaaaaaa"));
        assert!(out.contains("[redacted]"));
    }
}
