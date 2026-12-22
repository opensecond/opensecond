//! Regional relay gateway discovery and parallel RTT probing.
//!
//! Before opening an uplink, the server queries `<directory>/v1/gateways`. If multiple regional
//! gateways are advertised (and no `OPENSECOND_RELAY_REGION` pin is set), it probes every
//! candidate's `/ping` endpoint in parallel with a short timeout and connects to the lowest-RTT
//! reachable gateway. Any error, empty list, or unreachable probe falls back cleanly to the
//! configured base relay URL.

use std::collections::HashSet;
use std::path::Path;
use std::time::{Duration, Instant};

use futures_util::future::join_all;
use opensecond_api::directory::{self, GatewayList};
use url::Url;

use crate::config::RelayUplink;

/// Timeout for fetching `/v1/gateways` from the central directory.
const DISCOVERY_TIMEOUT: Duration = Duration::from_secs(3);
/// Default timeout for probing each regional gateway's `/ping` endpoint.
pub(crate) const PROBE_TIMEOUT: Duration = Duration::from_secs(2);
/// Maximum size read from `/v1/gateways`.
const MAX_DISCOVERY_BODY: usize = 64 * 1024;

/// A chosen uplink target and how it was selected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SelectedGateway {
    pub(crate) uplink: RelayUplink,
    pub(crate) region: Option<String>,
    pub(crate) rtt: Option<Duration>,
}

#[derive(Clone, Debug)]
struct Candidate {
    region: String,
    ping_url: Url,
    uplink: RelayUplink,
}

/// Builds an HTTP client for discovery and fresh-connection RTT probing, using `ca` if provided.
///
/// `pool_max_idle_per_host(0)` ensures each RTT probe opens a clean connection instead of
/// reusing an idle pooled socket.
///
/// # Errors
///
/// When the CA file can't be read or the HTTP client can't be built.
pub(crate) fn probe_http_client(ca: Option<&Path>) -> Result<reqwest::Client, String> {
    let tls = (*super::tls_config(ca)?).clone();
    reqwest::Client::builder()
        .tls_backend_preconfigured(tls)
        .pool_max_idle_per_host(0)
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(PROBE_TIMEOUT)
        .build()
        .map_err(|error| error.to_string())
}

/// Queries `directory_base/v1/gateways`, honours `preferred_region` when matched, or probes all
/// advertised gateways in parallel and returns the lowest-RTT reachable one. Always falls back
/// to `fallback` when discovery or probing fails.
pub(crate) async fn select_gateway(
    http: &reqwest::Client,
    fallback: &RelayUplink,
    directory_base: &Url,
    preferred_region: Option<&str>,
    probe_timeout: Duration,
) -> SelectedGateway {
    let default = || SelectedGateway {
        uplink: fallback.clone(),
        region: None,
        rtt: None,
    };
    let Some(candidates) = fetch_candidates(http, directory_base, probe_timeout).await else {
        return default();
    };
    if candidates.is_empty() {
        return default();
    }

    if let Some(wanted) = preferred_region.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(pinned) = candidates
            .iter()
            .find(|c| c.region.eq_ignore_ascii_case(wanted))
        {
            tracing::info!(
                region = %pinned.region,
                relay = %pinned.uplink.domain(),
                "using pinned relay gateway region"
            );
            return SelectedGateway {
                uplink: pinned.uplink.clone(),
                region: Some(pinned.region.clone()),
                rtt: None,
            };
        }
        tracing::warn!(
            region = %wanted,
            "configured OPENSECOND_RELAY_REGION was not advertised by directory; selecting lowest-RTT gateway"
        );
    }

    let probes = candidates.iter().enumerate().map(|(index, candidate)| {
        let http = http.clone();
        let ping_url = candidate.ping_url.clone();
        async move {
            let started = Instant::now();
            let ok = tokio::time::timeout(
                probe_timeout,
                http.get(ping_url).timeout(probe_timeout).send(),
            )
            .await
            .ok()
            .and_then(Result::ok)
            .is_some_and(|res| res.status().is_success());
            ok.then_some((index, started.elapsed()))
        }
    });
    let best = join_all(probes)
        .await
        .into_iter()
        .flatten()
        .min_by_key(|(index, rtt)| (*rtt, *index));
    if let Some((index, rtt)) = best {
        let chosen = &candidates[index];
        let rtt_ms = u64::try_from(rtt.as_millis()).unwrap_or(u64::MAX);
        tracing::info!(
            region = %chosen.region,
            relay = %chosen.uplink.domain(),
            rtt_ms,
            candidates = candidates.len(),
            "selected regional relay gateway"
        );
        return SelectedGateway {
            uplink: chosen.uplink.clone(),
            region: Some(chosen.region.clone()),
            rtt: Some(rtt),
        };
    }

    tracing::warn!(
        relay = %fallback.domain(),
        candidates = candidates.len(),
        "no regional relay gateway answered ping probe; falling back to configured relay"
    );
    default()
}

async fn fetch_candidates(
    http: &reqwest::Client,
    directory_base: &Url,
    probe_timeout: Duration,
) -> Option<Vec<Candidate>> {
    let url = directory_base.join(directory::GATEWAYS).ok()?;
    let timeout = DISCOVERY_TIMEOUT.max(probe_timeout);
    let response = tokio::time::timeout(timeout, http.get(url).timeout(timeout).send())
        .await
        .ok()?
        .ok()?;
    if !response.status().is_success() {
        return None;
    }
    let body = crate::http::read_body(response, MAX_DISCOVERY_BODY)
        .await
        .ok()?;
    let list: GatewayList = serde_json::from_slice(&body.bytes).ok()?;
    let mut seen = HashSet::new();
    let mut candidates = Vec::new();
    for entry in list.gateways {
        let region = entry.region.trim().to_ascii_lowercase();
        if region.is_empty() || !seen.insert(region.clone()) {
            continue;
        }
        let Ok(uplink) = RelayUplink::from_gateway_url(&entry.url) else {
            tracing::debug!(region = %region, url = %entry.url, "ignoring invalid regional gateway entry");
            continue;
        };
        let Ok(base) = uplink.directory_base_url() else {
            continue;
        };
        let Ok(ping_url) = base.join("/ping") else {
            continue;
        };
        candidates.push(Candidate {
            region,
            ping_url,
            uplink,
        });
    }
    Some(candidates)
}

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "test mock endpoints, not part of the OpenAPI document"
)]
mod tests {
    use axum::Router;
    use axum::http::StatusCode;
    use axum::routing::get;
    use tokio::net::TcpListener;

    use super::*;

    async fn spawn(router: Router) -> Url {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        Url::parse(&format!("http://localhost:{}/", addr.port())).unwrap()
    }

    async fn spawn_directory(gateways: serde_json::Value) -> Url {
        spawn(Router::new().route(
            directory::GATEWAYS,
            get(move || {
                let body = gateways.clone();
                async move { axum::Json(body) }
            }),
        ))
        .await
    }

    #[tokio::test]
    async fn selects_lowest_rtt_regional_gateway_and_respects_region_pin() {
        let slow = spawn(Router::new().route(
            "/ping",
            get(|| async {
                tokio::time::sleep(Duration::from_millis(160)).await;
                r#"{"ok":true}"#
            }),
        ))
        .await;
        let fast = spawn(Router::new().route("/ping", get(|| async { r#"{"ok":true}"# }))).await;
        let dir = spawn_directory(serde_json::json!({
            "gateways": [
                { "region": "us-east", "url": slow.as_str().trim_end_matches('/') },
                { "region": "eu-central", "url": fast.as_str().trim_end_matches('/') },
            ]
        }))
        .await;
        let fallback =
            RelayUplink::parse(&format!("ws://localhost:{}/v1/uplink", dir.port().unwrap()))
                .unwrap();
        let http = probe_http_client(None).unwrap();

        let picked = select_gateway(&http, &fallback, &dir, None, Duration::from_secs(2)).await;
        assert_eq!(picked.region.as_deref(), Some("eu-central"));
        assert_eq!(picked.uplink.url().port(), fast.port());
        assert!(picked.rtt.is_some());

        let pinned = select_gateway(
            &http,
            &fallback,
            &dir,
            Some("US-EAST"),
            Duration::from_secs(2),
        )
        .await;
        assert_eq!(pinned.region.as_deref(), Some("us-east"));
        assert_eq!(pinned.uplink.url().port(), slow.port());
        assert_eq!(pinned.rtt, None);
    }

    #[tokio::test]
    async fn skips_unhealthy_gateway_and_falls_back_when_discovery_or_probes_fail() {
        let broken = spawn(
            Router::new().route("/ping", get(|| async { StatusCode::INTERNAL_SERVER_ERROR })),
        )
        .await;
        let healthy = spawn(Router::new().route("/ping", get(|| async { r#"{"ok":true}"# }))).await;
        let dir_mixed = spawn_directory(serde_json::json!({
            "gateways": [
                { "region": "us-east", "url": broken.as_str().trim_end_matches('/') },
                { "region": "eu-central", "url": healthy.as_str().trim_end_matches('/') },
            ]
        }))
        .await;
        let fallback = RelayUplink::parse(&format!(
            "ws://localhost:{}/v1/uplink",
            dir_mixed.port().unwrap()
        ))
        .unwrap();
        let http = probe_http_client(None).unwrap();

        let picked =
            select_gateway(&http, &fallback, &dir_mixed, None, Duration::from_secs(2)).await;
        assert_eq!(picked.region.as_deref(), Some("eu-central"));
        assert_eq!(picked.uplink.url().port(), healthy.port());

        // 404 directory falls back cleanly.
        let missing = spawn(Router::new()).await;
        let fb = select_gateway(&http, &fallback, &missing, None, Duration::from_secs(1)).await;
        assert_eq!(fb.uplink, fallback);
        assert_eq!(fb.region, None);

        // Empty list falls back cleanly.
        let empty = spawn_directory(serde_json::json!({ "gateways": [] })).await;
        let fb = select_gateway(&http, &fallback, &empty, None, Duration::from_secs(1)).await;
        assert_eq!(fb.uplink, fallback);
        assert_eq!(fb.region, None);

        // All probes failing/timing out falls back cleanly.
        let stalling = spawn(Router::new().route(
            "/ping",
            get(|| async {
                tokio::time::sleep(Duration::from_millis(500)).await;
                r#"{"ok":true}"#
            }),
        ))
        .await;
        let all_bad = spawn_directory(serde_json::json!({
            "gateways": [
                { "region": "a", "url": broken.as_str().trim_end_matches('/') },
                { "region": "b", "url": stalling.as_str().trim_end_matches('/') },
            ]
        }))
        .await;
        let fb = select_gateway(&http, &fallback, &all_bad, None, Duration::from_millis(120)).await;
        assert_eq!(fb.uplink, fallback);
        assert_eq!(fb.region, None);
    }
}
