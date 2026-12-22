//! The opensecond.ai account directory (ADR 0007, section 5): it lists an account's machines and
//! tells the relay which machines may connect. Its API is `docs/directory.md`, version 1, at
//! `/v1` on the relay domain.
//!
//! - [`Directory`] serves the API ([`Directory::router`]) over its own SQLite file, checking
//!   account tokens with an [`AccountVerifier`] ([`ClerkVerifier`] for Clerk's).
//! - Link and unlink statements are the machine's (`opensecond link v1`, `opensecond unlink v1`): their
//!   signature, account and relay are checked by `opensecond-api`'s types, their freshness (5 minutes
//!   either side of the directory's [`Clock`]) and replays here.
//! - Gateways look machines up and hear of unlinks through [`GatewayDirectory`];
//!   [`Directory::gateway`] is the in-process implementation.

use std::fmt;
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use opensecond_api::connect::MachineIdentity;
use opensecond_api::directory::{GatewayInfo, LinkedMachine, MachineRole, PrimaryHandoverRecord};
use opensecond_identity::{MachineId, RelayDomain, UnixMillis};
use tokio::sync::broadcast;

use crate::handover::PrimaryHandoverNotice;

mod account;
mod clock;
mod gateway;
mod limit;
mod refusal;
mod routes;
mod store;

pub use account::{
    AccountRefusal, AccountVerifier, ClerkSettings, ClerkSetupError, ClerkVerifier, JwksUrl,
    JwksUrlError, KeyTiming,
};
pub use clock::{Clock, SystemClock};
pub use gateway::{GatewayDirectory, InProcessDirectory, LookupError, MachineStatus, Presence};
pub use limit::{Rate, RequestLimits};
pub use store::StoreError;

use limit::Limiter;
use store::{Role, Store, StoredHandover, StoredMachine};

/// How far a statement's time may be from the directory's clock, either way.
const FRESH_FOR: Duration = Duration::from_mins(5);

/// A named regional relay gateway advertised by the directory and resolved from `held_by`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegionalGateway {
    /// Region / box identifier (lowercased ASCII `[a-z0-9][a-z0-9_-]*`, matches `--box`).
    pub region: String,
    /// Public base URL without trailing slash (`https://<host>` or loopback `http://<host>:<port>`).
    pub url: String,
}

/// Why a `REGION=URL` regional gateway entry couldn't be parsed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid regional gateway ({0}); expected REGION=https://<host>")]
pub struct RegionalGatewayError(&'static str);

fn is_loopback_host(host: &str) -> bool {
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    bare.eq_ignore_ascii_case("localhost")
        || bare
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

fn valid_region(region: &str) -> bool {
    let bytes = region.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 64
        && bytes[0].is_ascii_alphanumeric()
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'-' || *b == b'_')
}

impl RegionalGateway {
    /// Builds a validated regional gateway entry from `region` and `raw_url`.
    ///
    /// # Errors
    ///
    /// [`RegionalGatewayError`] if `region` or `raw_url` is malformed or insecure.
    pub fn new(region: &str, raw_url: &str) -> Result<Self, RegionalGatewayError> {
        let region = region.trim().to_ascii_lowercase();
        if !valid_region(&region) {
            return Err(RegionalGatewayError("bad region name"));
        }
        let parsed =
            url::Url::parse(raw_url.trim()).map_err(|_| RegionalGatewayError("bad URL"))?;
        let host = parsed
            .host_str()
            .ok_or(RegionalGatewayError("missing host"))?;
        match parsed.scheme() {
            "https" => {}
            "http" if is_loopback_host(host) => {}
            _ => {
                return Err(RegionalGatewayError(
                    "URL must use https:// (or loopback http://)",
                ));
            }
        }
        if !parsed.username().is_empty()
            || parsed.password().is_some()
            || parsed.query().is_some()
            || parsed.fragment().is_some()
            || !(parsed.path().is_empty() || parsed.path() == "/")
        {
            return Err(RegionalGatewayError(
                "URL must be an origin without credentials, path, query, or fragment",
            ));
        }
        let origin = parsed.origin().ascii_serialization();
        if origin == "null" {
            return Err(RegionalGatewayError("URL has no origin"));
        }
        Ok(Self {
            region,
            url: origin,
        })
    }

    /// The device WebSocket route (`wss://<host>/v1/sealed/<id>`, or `ws://` for loopback).
    #[must_use]
    pub fn sealed_url(&self, id: &MachineId) -> String {
        let ws = if let Some(rest) = self.url.strip_prefix("https://") {
            format!("wss://{rest}")
        } else if let Some(rest) = self.url.strip_prefix("http://") {
            format!("ws://{rest}")
        } else {
            self.url.clone()
        };
        format!("{ws}/v1/sealed/{id}")
    }

    /// Wire discovery record for `GET /v1/gateways`.
    #[must_use]
    pub fn to_info(&self) -> GatewayInfo {
        GatewayInfo {
            region: self.region.clone(),
            url: self.url.clone(),
        }
    }
}

impl FromStr for RegionalGateway {
    type Err = RegionalGatewayError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let (region, url) = text
            .split_once('=')
            .ok_or(RegionalGatewayError("missing '=' separator"))?;
        Self::new(region, url)
    }
}

impl fmt::Display for RegionalGateway {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}={}", self.region, self.url)
    }
}

/// The directory's settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirectoryConfig {
    /// The relay domain: statements must name it, and machines' fallback relay URLs are on it.
    pub relay_domain: RelayDomain,
    /// The directory's SQLite file.
    pub database: PathBuf,
    /// How many machines one account may link (ADR 0007's open question 5: 5).
    pub account_cap: NonZeroU32,
    /// The request limits.
    pub limits: RequestLimits,
    /// Configured regional gateways (`region` -> public base URL). Empty on a single-node relay.
    pub gateways: Vec<RegionalGateway>,
}

/// The account directory: its settings, database and token checks. Cheap to clone.
pub struct Directory<V> {
    shared: Arc<Shared<V>>,
}

impl<V> Clone for Directory<V> {
    fn clone(&self) -> Self {
        Self {
            shared: Arc::clone(&self.shared),
        }
    }
}

impl<V> fmt::Debug for Directory<V> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Directory")
            .field("config", &self.shared.config)
            .finish_non_exhaustive()
    }
}

/// What every request reaches.
struct Shared<V> {
    config: DirectoryConfig,
    verifier: V,
    store: Store,
    clock: Arc<dyn Clock>,
    unlinks: broadcast::Sender<MachineId>,
    handovers: broadcast::Sender<PrimaryHandoverNotice>,
    per_account: Limiter,
    per_machine: Limiter,
}

impl<V: AccountVerifier> Directory<V> {
    /// The directory of `config`, its database opened (made and migrated if needed), checking
    /// tokens with `verifier` and telling the time by `clock`.
    ///
    /// # Errors
    ///
    /// [`StoreError`] when the database can't be opened or migrated.
    pub async fn open(
        config: DirectoryConfig,
        verifier: V,
        clock: Arc<dyn Clock>,
    ) -> Result<Self, StoreError> {
        let store = Store::open(&config.database).await?;
        let (unlinks, _) = broadcast::channel(gateway::UNLINK_BACKLOG);
        let (handovers, _) = broadcast::channel(gateway::UNLINK_BACKLOG);
        Ok(Self {
            shared: Arc::new(Shared {
                per_account: Limiter::new(config.limits.per_account),
                per_machine: Limiter::new(config.limits.per_machine),
                config,
                verifier,
                store,
                clock,
                unlinks,
                handovers,
            }),
        })
    }

    /// The directory's API, with its CORS for the web app.
    pub fn router(&self) -> axum::Router {
        routes::router(Arc::clone(&self.shared))
    }
}

impl<V> Directory<V> {
    /// The directory, for a gateway in the same process.
    #[must_use]
    pub fn gateway(&self) -> InProcessDirectory {
        InProcessDirectory::new(
            self.shared.store.clone(),
            self.shared.unlinks.clone(),
            Arc::clone(&self.shared.clock),
        )
    }

    /// Broadcasts primary-role handover events as promotions commit.
    #[must_use]
    pub fn handovers(&self) -> broadcast::Receiver<PrimaryHandoverNotice> {
        self.shared.handovers.subscribe()
    }
}

impl<V> Shared<V> {
    /// A stored machine as the API lists it, at `now`.
    fn listed(&self, machine: StoredMachine, now: UnixMillis) -> LinkedMachine {
        let matched = machine.held_by.as_deref().and_then(|held| {
            self.config
                .gateways
                .iter()
                .find(|gw| gw.region.eq_ignore_ascii_case(held))
        });
        let (relay_url, gateway_url, region) = match matched {
            Some(gw) => (
                gw.sealed_url(&machine.id),
                Some(gw.url.clone()),
                Some(gw.region.clone()),
            ),
            None => (
                format!(
                    "wss://{}/v1/sealed/{}",
                    self.config.relay_domain, machine.id
                ),
                None,
                None,
            ),
        };
        LinkedMachine {
            relay_url,
            machine: MachineIdentity::of(machine.public_key),
            name: machine.name,
            connected: machine.connected,
            // A connected machine is up now.
            last_seen: if machine.connected {
                Some(now)
            } else {
                machine.last_seen
            },
            linked_at: machine.linked_at,
            role: match machine.role {
                Role::Home => MachineRole::Home,
                Role::Primary => MachineRole::Primary,
                Role::Device(_) => MachineRole::Device,
                Role::Runner(_) => MachineRole::Runner,
            },
            home_machine_id: machine.role.home(),
            gateway_url,
            region,
        }
    }

    fn handover_record(&self, handover: &StoredHandover) -> PrimaryHandoverRecord {
        PrimaryHandoverRecord {
            old_machine_id: handover.old_machine_id,
            old_public_key: handover.old_public_key,
            new_machine_id: handover.new_machine_id,
            new_public_key: handover.new_public_key,
            new_relay_url: format!(
                "wss://{}/v1/sealed/{}",
                self.config.relay_domain, handover.new_machine_id
            ),
            time: handover.time,
            old_signature: handover.old_signature,
            new_signature: handover.new_signature,
        }
    }

    /// Tells the gateways that `id` was unlinked, so the one holding it closes its uplink.
    fn announce_unlink(&self, id: MachineId) {
        if self.unlinks.send(id).is_err() {
            tracing::debug!("no gateway is listening for unlinks");
        }
    }

    fn announce_handover(&self, notice: PrimaryHandoverNotice) {
        if self.handovers.send(notice).is_err() {
            tracing::debug!("no listener is subscribed for primary handovers");
        }
    }
}

/// The first 8 characters of a machine's id, which is all the logs name.
fn id_prefix(id: &MachineId) -> String {
    id.to_string().chars().take(8).collect()
}

/// `value` as a JSON answer.
fn json<T: serde::Serialize>(value: &T) -> Response {
    match serde_json::to_vec(value) {
        Ok(body) => (
            [(
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/json"),
            )],
            body,
        )
            .into_response(),
        Err(error) => {
            tracing::error!(%error, "an answer couldn't be written as JSON");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}
