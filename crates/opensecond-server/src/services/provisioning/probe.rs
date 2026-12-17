//! Tokio clock and live HTTP health probe for `opensecond-provisioner`.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use opensecond_provisioner::{Clock, HealthProbe, ProbeError, ProbeStatus, ProbeTarget};
use reqwest::Client;
use serde::Deserialize;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use url::Url;

use super::transport::{is_loopback_url, is_non_public_ip};
use crate::http::{read_body, tls_config};

const DEFAULT_PROBE_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_HEALTH_BODY_BYTES: usize = 64 * 1024;

/// `Clock` implementation backed by Tokio's monotonic timer and cooperative cancellation.
#[derive(Clone, Debug)]
pub(crate) struct TokioClock {
    origin: Instant,
    cancel: CancellationToken,
    rolling_back: Arc<AtomicBool>,
}

impl TokioClock {
    /// Creates a monotonic clock starting now.
    pub(crate) fn new(cancel: CancellationToken, rolling_back: Arc<AtomicBool>) -> Self {
        Self {
            origin: Instant::now(),
            cancel,
            rolling_back,
        }
    }
}

impl Clock for TokioClock {
    fn now(&self) -> Duration {
        self.origin.elapsed()
    }

    async fn sleep(&self, duration: Duration) {
        if self.rolling_back.load(Ordering::Relaxed) || self.cancel.is_cancelled() {
            tokio::time::sleep(duration).await;
            return;
        }
        tokio::select! {
            () = tokio::time::sleep(duration) => {}
            () = self.cancel.cancelled() => {}
        }
    }
}

/// `HealthProbe` querying `/health` on the provisioned host (or a test override URL).
#[derive(Clone, Debug)]
pub(crate) struct HttpHealthProbe {
    override_url: Option<String>,
    allow_loopback: bool,
    cancel: CancellationToken,
    timeout: Duration,
}

impl HttpHealthProbe {
    /// Builds a health probe with optional test `override_url`.
    pub(crate) fn new(
        override_url: Option<String>,
        allow_loopback: bool,
        cancel: CancellationToken,
    ) -> Self {
        Self {
            override_url,
            allow_loopback,
            cancel,
            timeout: DEFAULT_PROBE_TIMEOUT,
        }
    }

    fn build_client(&self, pin: Option<(&str, IpAddr)>) -> Result<Client, ProbeError> {
        let tls = tls_config().map_err(|err| ProbeError::new(err.to_string()))?;
        let mut builder = Client::builder()
            .tls_backend_preconfigured(tls)
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .connect_timeout(self.timeout)
            .timeout(self.timeout);
        if let Some((hostname, ip)) = pin {
            builder = builder.resolve_to_addrs(hostname, &[SocketAddr::new(ip, 443)]);
        }
        builder
            .build()
            .map_err(|err| ProbeError::new(err.to_string()))
    }
}

#[derive(Debug, Deserialize)]
struct HealthBody {
    #[serde(default)]
    ok: Option<bool>,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    reason: Option<String>,
}

impl HealthProbe for HttpHealthProbe {
    async fn probe(&self, target: &ProbeTarget) -> Result<ProbeStatus, ProbeError> {
        if self.cancel.is_cancelled() {
            return Ok(ProbeStatus::Failed {
                reason: "canceled by operator".to_owned(),
            });
        }

        let (client, url, allow_loopback_target) = if let Some(override_url) = &self.override_url {
            let parsed = Url::parse(override_url)
                .map_err(|err| ProbeError::new(format!("invalid probe override URL: {err}")))?;
            let loopback = is_loopback_url(&parsed);
            if parsed.scheme() != "https" && !(self.allow_loopback && loopback) {
                return Ok(ProbeStatus::Failed {
                    reason: "refused insecure probe URL".to_owned(),
                });
            }
            (self.build_client(None)?, parsed.to_string(), loopback)
        } else {
            let ip = IpAddr::V4(target.ipv4);
            if !(self.allow_loopback && ip.is_loopback()) && is_non_public_ip(ip) {
                return Ok(ProbeStatus::Failed {
                    reason: "refused non-public server IPv4 address".to_owned(),
                });
            }
            if target.hostname.contains('.') {
                let url = format!("https://{}/health", target.hostname);
                (
                    self.build_client(Some((&target.hostname, ip)))?,
                    url,
                    ip.is_loopback(),
                )
            } else {
                let url = format!("https://{}/health", target.ipv4);
                (self.build_client(None)?, url, ip.is_loopback())
            }
        };

        let Ok(response) = client.get(&url).send().await else {
            return Ok(ProbeStatus::Unreachable);
        };

        if !(self.allow_loopback && allow_loopback_target)
            && let Some(remote) = response.remote_addr()
            && is_non_public_ip(remote.ip())
        {
            return Ok(ProbeStatus::Failed {
                reason: "probe connected to non-public address".to_owned(),
            });
        }

        let status = response.status().as_u16();
        if matches!(status, 502..=504) {
            return Ok(ProbeStatus::Starting);
        }
        if !(200..300).contains(&status) {
            return Ok(ProbeStatus::Unreachable);
        }

        let Ok(body) = read_body(response, MAX_HEALTH_BODY_BYTES).await else {
            return Ok(ProbeStatus::Starting);
        };
        let Ok(parsed) = serde_json::from_slice::<HealthBody>(&body.bytes) else {
            return Ok(ProbeStatus::Starting);
        };
        if parsed.ok == Some(true) {
            return Ok(ProbeStatus::Healthy);
        }
        match parsed.status.as_deref() {
            Some("healthy") => Ok(ProbeStatus::Healthy),
            Some("bootstrapping") => Ok(ProbeStatus::Bootstrapping),
            Some("failed") => Ok(ProbeStatus::Failed {
                reason: parsed
                    .reason
                    .unwrap_or_else(|| "bootstrap failed on host".to_owned()),
            }),
            _ => Ok(ProbeStatus::Starting),
        }
    }
}
