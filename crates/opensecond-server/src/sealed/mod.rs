//! Serving through the relay: `Sealed<L: Listener>` (ADR 0008, section 4; `docs/sealed.md`).
//!
//! Every stream the uplink accepts carries one sealed session. Its own task runs the handshake
//! ([`opensecond_sealed::Machine`]) with the deadlines, looks the device's identity key up among
//! the active device rows, marks the stream on the uplink, and answers `accept` (with a relay
//! ticket) or `close`. Inside an open session, yamux streams carry one HTTP/1.1 exchange each,
//! and [`SealedListener`] hands them to axum with the same router as on TCP, each with its
//! [`SealedPeer`]. The uplink's raw streams never reach axum.
//!
//! - In a device session, every request still carries the device's access token, and a token
//!   whose row isn't the session's gets 401 with `signIn` (the session check).
//! - A pairing session is served only the two sealed pairing routes (the router's guard).
//! - Signing a row out closes its sessions with `signed-out` and retires its ticket
//!   ([`SealedState`] is the sign-out hook).

mod early_data;
mod listener;
mod peer;
mod registry;
mod session;

use std::sync::{Arc, Mutex, OnceLock, PoisonError, RwLock};
use std::time::Duration;

use axum::extract::Request;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use opensecond_api::relay::Ticket;
use opensecond_api::sealed::{PAIR_ACCOUNT, PAIR_FINISH, PAIR_START};
use opensecond_core::DeviceId;
use opensecond_db::DeviceKeyStore;
use opensecond_identity::{Host, RelayDomain, Role, SecretKey, TicketId, UnixMillis};
use opensecond_sealed::{CloseCode, SharedReplayCache, StaticKey};

pub use listener::SealedListener;
pub(crate) use peer::Pairing;
pub use peer::SealedPeer;
use registry::Registry;
pub(crate) use session::{Timings, serve_stream};

use crate::error::ApiError;
use crate::services::account_directory::AccountDirectory;
use crate::services::auth::SignOutHook;
use crate::uplink::Retirer;

/// What the sealed sessions share with the rest of the server: their registry, the device
/// keys, the relay they come through and the ticket retirements.
#[derive(Clone, Debug)]
pub struct SealedState {
    inner: Arc<Inner>,
}

#[derive(Debug)]
struct Inner {
    registry: Registry,
    keys: DeviceKeyStore,
    retirer: Retirer,
    signing: OnceLock<RelaySigning>,
    active_relay: RwLock<Option<(RelayDomain, Host)>>,
    directory: OnceLock<AccountDirectory>,
    replay_cache: SharedReplayCache,
}

/// The machine's signing key and rotating Noise static key for sealed sessions.
#[derive(Debug)]
struct RelaySigning {
    key: SecretKey,
    statics: Mutex<StaticKey>,
}

/// How long a relay ticket lasts.
const TICKET_LIFETIME: Duration = Duration::from_hours(24);

impl SealedState {
    /// Sealed sessions over the device keys in `keys`, with no relay yet.
    #[must_use]
    pub fn new(keys: DeviceKeyStore) -> Self {
        Self {
            inner: Arc::new(Inner {
                registry: Registry::default(),
                keys,
                retirer: Retirer::default(),
                signing: OnceLock::new(),
                active_relay: RwLock::new(None),
                directory: OnceLock::new(),
                replay_cache: SharedReplayCache::default(),
            }),
        }
    }

    /// The machine is reached through the relay at `domain` (whose prologue host is `host`),
    /// signing with `key`. Sets the signing key once and updates the active relay target.
    pub(crate) fn relay_through(
        &self,
        domain: RelayDomain,
        host: Host,
        key: SecretKey,
        now: UnixMillis,
    ) {
        let Ok(statics) = StaticKey::generate(&key, Role::Machine, now) else {
            tracing::error!("no randomness for the sealed sessions' static key");
            return;
        };
        let signing = RelaySigning {
            key,
            statics: Mutex::new(statics),
        };
        self.inner.signing.set(signing).unwrap_or(());
        self.set_active_relay(domain, host);
    }

    /// Updates the currently connected regional gateway's domain and prologue host.
    pub(crate) fn set_active_relay(&self, domain: RelayDomain, host: Host) {
        *self
            .inner
            .active_relay
            .write()
            .unwrap_or_else(PoisonError::into_inner) = Some((domain, host));
    }

    /// The account directory that vouches for computers joining this machine as Devices
    /// (`POST /api/auth/pair/sealed/account`). Set once: serving through a relay over TLS sets
    /// the relay domain's own when none was set before.
    pub fn use_account_directory(&self, directory: AccountDirectory) {
        self.inner.directory.set(directory).unwrap_or(());
    }

    /// The account directory, once the machine is reached through a relay that has one.
    #[must_use]
    pub fn account_directory(&self) -> Option<&AccountDirectory> {
        self.inner.directory.get()
    }

    pub(crate) fn registry(&self) -> &Registry {
        &self.inner.registry
    }

    /// The devices' identity keys and tickets.
    #[must_use]
    pub fn keys(&self) -> &DeviceKeyStore {
        &self.inner.keys
    }

    pub(crate) fn retirer(&self) -> &Retirer {
        &self.inner.retirer
    }

    /// The shared anti-replay cache guarding `Noise_IK` 0-RTT early data.
    pub(crate) fn replay_cache(&self) -> SharedReplayCache {
        self.inner.replay_cache.clone()
    }

    /// The machine's current X25519 static public key, once configured for a relay.
    #[must_use]
    pub fn static_key_public(&self) -> Option<[u8; 32]> {
        let now = UnixMillis::try_from(std::time::SystemTime::now()).unwrap_or(UnixMillis::MAX);
        self.static_key(now).map(|key| *key.public())
    }

    /// The currently active relay's domain and prologue host, once relayed.
    pub(crate) fn relay(&self) -> Option<(RelayDomain, Host)> {
        self.inner
            .active_relay
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The machine's static key at `now`, made anew once the current one is a day old.
    pub(crate) fn static_key(&self, now: UnixMillis) -> Option<StaticKey> {
        let signing = self.inner.signing.get()?;
        let mut current = signing
            .statics
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if current.is_due(now) {
            match StaticKey::generate(&signing.key, Role::Machine, now) {
                Ok(next) => *current = next,
                Err(error) => tracing::error!(%error, "the sealed static key wasn't renewed"),
            }
        }
        Some(current.clone())
    }

    /// A new relay ticket for `row` scoped to `domain` (or the active relay's domain when `None`),
    /// recorded as its live one; the one it replaces is retired.
    ///
    /// # Errors
    ///
    /// [`ApiError::Internal`] without a relay or randomness; the database's error.
    pub(crate) async fn issue_ticket_for(
        &self,
        row: DeviceId,
        now: UnixMillis,
        domain: Option<&RelayDomain>,
    ) -> Result<Ticket, ApiError> {
        let signing = self.inner.signing.get().ok_or(ApiError::Internal)?;
        let ticket_domain = match domain {
            Some(d) => d.clone(),
            None => self.relay().map(|(d, _)| d).ok_or(ApiError::Internal)?,
        };
        let id = TicketId::generate().map_err(|_| ApiError::Internal)?;
        let expires =
            UnixMillis::new(now.get() + u64::try_from(TICKET_LIFETIME.as_millis()).unwrap_or(0))
                .map_err(|_| ApiError::Internal)?;
        let ticket = Ticket::sign(&signing.key, ticket_domain, id, expires);
        let previous = self
            .inner
            .keys
            .issue_ticket(row, *id.as_bytes())
            .await
            .map_err(|error| {
                tracing::error!(%error, "a relay ticket wasn't recorded");
                ApiError::Internal
            })?;
        if let Some(previous) = previous {
            self.inner.retirer.retire([TicketId::from_bytes(previous)]);
        }
        Ok(ticket)
    }

    /// Rows a pairing replaced or re-keyed: their sessions close, their tickets retire.
    pub(crate) fn displaced(&self, change: opensecond_db::KeyChange) {
        for row in change.replaced {
            self.inner.registry.close_row(row, CloseCode::SignedOut);
        }
        self.inner
            .retirer
            .retire(change.retired.into_iter().map(TicketId::from_bytes));
    }
}

impl SignOutHook for SealedState {
    fn signed_out(&self, device: DeviceId, ticket: Option<[u8; 16]>) {
        self.inner.registry.close_row(device, CloseCode::SignedOut);
        self.inner.retirer.retire(ticket.map(TicketId::from_bytes));
    }
}

/// Starts serving through `relay` with default regional discovery options.
///
/// # Errors
///
/// When the server has no identity, or the relay's CA file can't be read.
pub fn start(
    state: &crate::app::AppState,
    relay: &crate::config::RelayUplink,
    ca: Option<&std::path::Path>,
    request_timeout: Duration,
) -> Result<Vec<tokio::task::JoinHandle<()>>, String> {
    start_with_options(state, relay, ca, request_timeout, None, None)
}

/// Starts serving through `relay` with optional regional gateway pinning and explicit central
/// directory URL: discovers `/v1/gateways`, probes RTT in parallel, runs a task per sealed
/// session, and serves axum on their inner streams behind the sealed guard.
///
/// # Errors
///
/// When the server has no identity, or the relay's CA file can't be read.
pub fn start_with_options(
    state: &crate::app::AppState,
    relay: &crate::config::RelayUplink,
    ca: Option<&std::path::Path>,
    request_timeout: Duration,
    relay_region: Option<&str>,
    directory_url: Option<&str>,
) -> Result<Vec<tokio::task::JoinHandle<()>>, String> {
    let machine = state
        .machine()
        .ok_or_else(|| "the server has no machine key".to_owned())?;
    let now = UnixMillis::try_from(std::time::SystemTime::now()).unwrap_or(UnixMillis::MAX);
    let key = || SecretKey::from_bytes(&machine.key().to_bytes());
    state
        .sealed()
        .relay_through(relay.domain().clone(), relay.host().clone(), key(), now);
    let explicit_directory = directory_url.and_then(|raw| {
        let parsed = url::Url::parse(raw.trim()).ok()?;
        let host = parsed.host_str()?;
        let loopback = host == "localhost"
            || host
                .trim_start_matches('[')
                .trim_end_matches(']')
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.is_loopback());
        (parsed.scheme() == "https" || (parsed.scheme() == "http" && loopback)).then_some(parsed)
    });
    let has_directory = (relay.is_tls() && ca.is_none()) || explicit_directory.is_some();
    let directory_base = if has_directory {
        explicit_directory.or_else(|| relay.directory_base_url().ok())
    } else {
        None
    };
    // The directory stays on the central relay domain (or configured directory URL). A self-hosted
    // relay with its own CA lets machines in by its allow list and has none.
    if let (Some(base), Ok(http)) = (directory_base.clone(), crate::http::shared_client()) {
        state
            .sealed()
            .use_account_directory(AccountDirectory::new(base, http));
    }
    let tls = if relay.is_tls() {
        Some(crate::uplink::tls_config(ca)?)
    } else {
        None
    };
    let probe_http = if directory_base.is_some() {
        Some(crate::uplink::probe_http_client(ca)?)
    } else {
        None
    };
    let sealed_for_cb = state.sealed().clone();
    let on_connected: Arc<dyn Fn(RelayDomain, Host) + Send + Sync> =
        Arc::new(move |domain, host| {
            sealed_for_cb.set_active_relay(domain, host);
        });
    let stop = state.stopping().clone();
    let (raw_tx, mut raw_rx) = tokio::sync::mpsc::channel(64);
    let (inner_tx, inner_rx) = tokio::sync::mpsc::channel(256);
    let uplink = crate::uplink::Uplink {
        relay: relay.clone(),
        directory_base,
        relay_region: relay_region.map(str::to_owned),
        probe_http,
        tls,
        key: key(),
        name: machine.name().clone(),
        on_connected: Some(on_connected),
    };
    let dialling =
        tokio::spawn(uplink.keep_connected(raw_tx, state.sealed().retirer().clone(), stop.clone()));
    let sessions_state = state.clone();
    let sessions_stop = stop.clone();
    let sessions = tokio::spawn(async move {
        while let Some(accepted) = raw_rx.recv().await {
            tokio::spawn(serve_stream(
                accepted.io,
                session::StreamOrigin {
                    stream: accepted.stream,
                    uplink: accepted.uplink,
                    relay_domain: accepted.relay_domain,
                    relay_host: accepted.relay_host,
                },
                sessions_state.clone(),
                inner_tx.clone(),
                Timings::default(),
                sessions_stop.clone(),
            ));
        }
    });
    let app =
        crate::app::router(state.clone(), request_timeout).layer(axum::middleware::from_fn(guard));
    let serving = tokio::spawn(async move {
        let served = axum::serve(
            SealedListener::new(inner_rx),
            app.into_make_service_with_connect_info::<SealedPeer>(),
        )
        .with_graceful_shutdown(stop.cancelled_owned())
        .await;
        if let Err(error) = served {
            tracing::error!(%error, "serving sealed sessions stopped");
        }
    });
    Ok(vec![dialling, sessions, serving])
}

/// The sealed router's guard: a request of a sealed session carries its [`SealedPeer`] as an
/// extension (the session check reads it), and a pairing session reaches only the sealed
/// pairing routes and the account join; every other request in one gets 401 with `signIn`.
pub(crate) async fn guard(mut request: Request, next: Next) -> Response {
    let peer = request
        .extensions()
        .get::<axum::extract::ConnectInfo<SealedPeer>>()
        .map(|axum::extract::ConnectInfo(peer)| peer.clone());
    let Some(peer) = peer else {
        // Only the sealed listener serves this router; a request without its peer is refused.
        return ApiError::SignInRequired.into_response();
    };
    if let Some(early) = peer.early_data()
        && (early.replay_rejected.is_some()
            || !early_data::is_allowed_0rtt_request(request.method(), request.uri().path()))
    {
        return early_data::too_early_response();
    }
    if peer.row().is_none() {
        let path = request.uri().path();
        if request.method() != axum::http::Method::POST
            || (path != PAIR_START && path != PAIR_FINISH && path != PAIR_ACCOUNT)
        {
            return ApiError::SignInRequired.into_response();
        }
    }
    request.extensions_mut().insert(peer);
    next.run(request).await
}
