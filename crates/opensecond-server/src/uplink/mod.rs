//! The machine's uplink to its relay (`docs/relay.md`, "The machine's connection"; ADR 0007,
//! section 4): one WebSocket it dials out and keeps, carrying yamux, on which the relay opens a
//! stream per device connection. The streams are served only through sealed sessions
//! ([`crate::sealed`]).
//!
//! Reconnecting follows relay.md's windows: a random delay, never all at once; after a close
//! code, the wait its row says; after `drain`, a new connection within its window, while the old
//! one keeps its streams until the relay closes it.

mod connection;
mod handle;
mod select;

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use opensecond_api::relay::{CloseCode, CloseReason};
use opensecond_identity::{Host, MachineName, RelayDomain, SecretKey};
use tokio::sync::mpsc;
use tokio_util::compat::Compat;
use tokio_util::sync::CancellationToken;

pub(crate) use connection::tls_config;
use connection::{Failure, connect, is_normal, relay_code};
pub(crate) use handle::{Retirer, UplinkHandle};
pub(crate) use select::probe_http_client;

use crate::config::RelayUplink;

/// A stream the relay opened for a device connection.
pub(crate) struct Accepted {
    /// Its bytes.
    pub(crate) io: Compat<yamux::Stream>,
    /// Its yamux id, which its mark names.
    pub(crate) stream: u32,
    /// The connection it came on, where its mark goes.
    pub(crate) uplink: UplinkHandle,
    /// The relay domain of the gateway carrying this stream.
    pub(crate) relay_domain: RelayDomain,
    /// The relay host of the gateway carrying this stream (bound into the sealed prologue).
    pub(crate) relay_host: Host,
}

/// How a connection ended.
#[derive(Debug)]
pub(crate) enum Outcome {
    /// The server is stopping.
    Stopped,
    /// The socket died with no code.
    Dropped,
    /// The relay closed it with a code.
    Closed(u16, Option<CloseReason>),
    /// The relay asked for a new connection within this many seconds.
    Drain(u32),
}

/// What dials the relay, and as whom.
pub(crate) struct Uplink {
    pub(crate) relay: RelayUplink,
    pub(crate) directory_base: Option<url::Url>,
    pub(crate) relay_region: Option<String>,
    pub(crate) probe_http: Option<reqwest::Client>,
    pub(crate) tls: Option<Arc<rustls::ClientConfig>>,
    pub(crate) key: SecretKey,
    pub(crate) name: MachineName,
    pub(crate) on_connected: Option<Arc<dyn Fn(RelayDomain, Host) + Send + Sync>>,
}

/// A random wait in `0..=max`.
fn jitter(max: Duration) -> Duration {
    use opensecond_core::RandomSource as _;
    let mut bytes = [0_u8; 8];
    if opensecond_core::OsRandom.fill(&mut bytes).is_err() {
        return max / 2;
    }
    let millis = u64::try_from(max.as_millis()).unwrap_or(u64::MAX);
    Duration::from_millis(u64::from_le_bytes(bytes) % millis.saturating_add(1))
}

/// The wait before the next try after `code` (relay.md's table); `failing` counts tries that
/// failed in a row.
fn wait_after(code: u16, reason: Option<&CloseReason>, failing: u32) -> Duration {
    let dropped = || {
        if failing <= 1 {
            jitter(Duration::from_secs(60))
        } else {
            jitter(Duration::from_secs(120))
        }
    };
    match relay_code(code) {
        Some(CloseCode::BadHandshake | CloseCode::BadSignature) => Duration::from_hours(1),
        Some(CloseCode::NotAllowed) => Duration::from_mins(15),
        Some(CloseCode::ClockSkew) => Duration::from_mins(1),
        Some(CloseCode::Replaced) => Duration::from_mins(5),
        Some(CloseCode::TooMany) => {
            Duration::from_secs(u64::from(reason.and_then(CloseReason::retry).unwrap_or(60)))
        }
        Some(CloseCode::AuthoriserUnreachable) => {
            Duration::from_secs(5) + jitter(Duration::from_secs(25))
        }
        Some(CloseCode::Moving) => Duration::ZERO,
        // 4410, 1009, a code from a later version, or none: as after a drop.
        Some(_) | None => dropped(),
    }
}

impl Uplink {
    async fn choose_gateway(
        &self,
        prefer_fallback_once: &mut bool,
        stop: &CancellationToken,
    ) -> Option<select::SelectedGateway> {
        if *prefer_fallback_once {
            *prefer_fallback_once = false;
            return Some(select::SelectedGateway {
                uplink: self.relay.clone(),
                region: None,
                rtt: None,
            });
        }
        if let (Some(http), Some(directory_base)) = (&self.probe_http, &self.directory_base) {
            return tokio::select! {
                picked = select::select_gateway(
                    http,
                    &self.relay,
                    directory_base,
                    self.relay_region.as_deref(),
                    select::PROBE_TIMEOUT,
                ) => Some(picked),
                () = stop.cancelled() => None,
            };
        }
        Some(select::SelectedGateway {
            uplink: self.relay.clone(),
            region: None,
            rtt: None,
        })
    }

    /// Keeps a connection to the relay until `stop`: streams go to `accepted`, and the current
    /// connection is the one `retirer` uses.
    pub(crate) async fn keep_connected(
        self,
        accepted: mpsc::Sender<Accepted>,
        retirer: Retirer,
        stop: CancellationToken,
    ) {
        let mut failing = 0_u32;
        let mut wait = Duration::ZERO;
        let mut prefer_fallback_once = false;
        loop {
            tokio::select! {
                () = tokio::time::sleep(wait) => {}
                () = stop.cancelled() => return,
            }
            let Some(selected) = self.choose_gateway(&mut prefer_fallback_once, &stop).await else {
                return;
            };
            let target = selected.uplink;
            let connected = connect(&target, self.tls.as_ref(), &self.key, &self.name).await;
            let connection = match connected {
                Ok(connection) => connection,
                Err(failure) => {
                    if target != self.relay && matches!(failure, Failure::Network(_)) {
                        tracing::warn!(
                            relay = %target.domain(),
                            region = ?selected.region,
                            fallback = %self.relay.domain(),
                            "regional relay uplink failed; falling back to configured relay"
                        );
                        prefer_fallback_once = true;
                        wait = Duration::from_secs(1);
                        continue;
                    }
                    failing += 1;
                    wait = match &failure {
                        Failure::Closed(code, reason) => {
                            tracing::warn!(code, reason = ?reason, "the relay refused the uplink");
                            wait_after(*code, reason.as_ref(), failing)
                        }
                        Failure::Network(error) => {
                            tracing::warn!(%error, "the uplink didn't open");
                            wait_after(0, None, failing)
                        }
                    };
                    continue;
                }
            };
            if let Some(on_connected) = &self.on_connected {
                on_connected(target.domain().clone(), target.host().clone());
            }
            tracing::info!(
                relay = %target.domain(),
                region = ?selected.region,
                "connected to the relay"
            );
            failing = 0;
            let (tx, rx) = mpsc::unbounded_channel();
            let handle = UplinkHandle::new(tx);
            retirer.connected(handle.clone());
            let outcome = connection
                .run(
                    accepted.clone(),
                    handle,
                    (target.domain().clone(), target.host().clone()),
                    rx,
                    Arc::new(AtomicBool::new(false)),
                    stop.clone(),
                )
                .await;
            wait = match outcome {
                Outcome::Stopped => return,
                Outcome::Drain(within) => {
                    tracing::info!(within, "the relay is handing over: reconnecting");
                    jitter(Duration::from_secs(u64::from(within)))
                }
                Outcome::Closed(code, reason) if !is_normal(code) => {
                    tracing::warn!(code, reason = ?reason, "the relay closed the uplink");
                    failing += 1;
                    wait_after(code, reason.as_ref(), failing)
                }
                Outcome::Closed(..) | Outcome::Dropped => {
                    tracing::warn!("the uplink dropped");
                    failing += 1;
                    wait_after(0, None, failing)
                }
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_follow_the_close_codes() {
        assert_eq!(wait_after(4401, None, 1), Duration::from_hours(1));
        assert_eq!(wait_after(4403, None, 1), Duration::from_mins(15));
        assert_eq!(wait_after(4409, None, 1), Duration::from_mins(5));
        assert_eq!(wait_after(4001, None, 1), Duration::ZERO, "moving: at once");
        let retry: CloseReason = "reason=limit;retry=30".parse().unwrap();
        assert_eq!(wait_after(4429, Some(&retry), 1), Duration::from_secs(30));
        assert!(wait_after(4410, None, 1) <= Duration::from_secs(60));
        assert!(wait_after(0, None, 3) <= Duration::from_secs(120));
        let unreachable = wait_after(4502, None, 1);
        assert!(unreachable >= Duration::from_secs(5) && unreachable <= Duration::from_secs(30));
    }
}
