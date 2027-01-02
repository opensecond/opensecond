//! Connections (ADR 0046): the composite view over the connector bridge, the AI accounts and
//! pools and the owner's devices; the owner's Spaces; and the one gate every connection-bound
//! tool call goes through.
//!
//! The server keeps no connector table: each connection is read from where it lives
//! ([`catalog::Source`]) on each request. What it keeps is only what composes them: the Space
//! bindings (`opensecond-rebac` tuples), each group's policy (`opensecond-capability` scoped
//! rules), the lifecycle of connections whose own subsystem keeps none, and the append-only
//! action ledger.
//!
//! - [`catalog`]: ids, kinds, groups and their defaults.
//! - [`super::access`]: Space isolation.
//! - [`gate`]: lifecycle → Space → policy → execute → ledger.
//! - [`super::vault`]: every connection secret, sealed by `opensecond-vault`.
//! - [`super::auth`]: the auth broker: sign-in flows, tokens, revocation.
//! - [`super::apps`]: the apps signed in through OAuth (Gmail, Google Calendar, Outlook, Slack).
//! - [`super::mcp`]: the MCP client host.
//! - [`dependencies`]: what waits on which connection (`dependency_links`).
//! - [`lifecycle`]: a connection going out and coming back: steps blocked and resumed, its
//!   Needs-you item raised and withdrawn.
//! - [`inbound`]: the `/mcp/external` gateway's callers: client grants and account tokens.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use super::host::{
    ConnectionHost, ConnectionStorage, ConnectionStorageError, HostMacHealth, LedgerEntry,
    NewSpace, SpaceChange, SpaceRemoval, StoredConnectionState, StoredPolicy,
};
use jiff::{SignedDuration, Timestamp};
use opensecond_api::connections::{
    ConnectionActivity, ConnectionActivityPage, ConnectionEvent, ConnectionGroupView,
    ConnectionHealthView, ConnectionKind, ConnectionKpis, ConnectionPatch, ConnectionPause,
    ConnectionStatus, ConnectionView, ConnectionsPage, ConnectionsQuery,
};
use opensecond_api::providers::ProviderAuth;
use opensecond_api::spaces::{SpacePatch, SpaceView, SpaceWrite, SpacesPage};
use opensecond_connector_core::{ConnectionHealth, ConnectionMeta, HealthStatus};
use opensecond_connector_oauth::UrlPolicy;
use opensecond_core::RandomSource;
use opensecond_core::space::Space;
use opensecond_core::{Clock, SpaceId};
use serde_json::Value;
use tokio::sync::broadcast;

use super::access::SpaceAccess;
use super::apps::Endpoints;
use super::auth::{AuthBroker, TokenSecrets};
use super::catalog::{self, Kind, Policy, Source};
use super::dependencies;
use super::gate::{self, GateCall, Verdict};
use super::inbound;
use super::lifecycle;
use super::mcp::{LocalLauncher, McpHost, ProcessLauncher};
use super::vault::ConnectionVault;
use opensecond_plugin_sdk::timestamp_to_api;

/// How many events a slow `/api/connections/events` subscriber may fall behind.
const EVENTS_CAPACITY: usize = 64;
/// The ledger window of the view's numbers.
const WEEK: SignedDuration = SignedDuration::from_hours(24 * 7);
/// The rows one activity page holds.
const ACTIVITY_PAGE: u64 = 50;

/// Why a connection request was refused.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ConnectionError {
    /// There is no such connection.
    #[error("No such connection.")]
    NotFound,
    /// The change is not one this connection takes.
    #[error("{0}")]
    Invalid(String),
    /// A fixed-core group set to `allow`.
    #[error("{0}")]
    FixedCore(String),
    /// A group the connection doesn't have, or a policy this server doesn't know.
    #[error("{0}")]
    UnknownGroup(String),
    /// It can't be disconnected here.
    #[error("{0}")]
    Conflict(String),
    /// Refused as unsafe or not taken (a private address, a plain `http` server).
    #[error("{0}")]
    Refused(String),
    /// It needs the owner's explicit OK first (a local MCP server is an install).
    #[error("{0}")]
    NeedsOk(String),
    /// The provider or the server couldn't be reached, or refused.
    #[error("{0}")]
    Upstream(String),
    /// The vault or the store failed.
    #[error("{0}")]
    Store(String),
    /// The database failed.
    #[error("database error")]
    Database(#[from] ConnectionStorageError),
}

pub use super::library::Added;

/// Why a Space request was refused.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SpaceError {
    /// There is no such Space.
    #[error("No such Space.")]
    NotFound,
    /// It can't be deleted (the Personal Space, or rooms still belong to it).
    #[error("{0}")]
    Conflict(String),
    /// The database failed.
    #[error("database error")]
    Database(#[from] ConnectionStorageError),
}

/// What the gate let through: the ledger row to write once the call has run, and the task
/// it was for, to link to the connection once it ended well.
#[derive(Debug)]
pub struct Pass {
    pub(crate) entry: Option<Box<LedgerEntry>>,
    pub(crate) observed: Option<dependencies::Observed>,
}

/// The gate's answer to one call.
#[derive(Debug)]
pub enum Admission {
    /// Run it, then [`ConnectionService::finish`] it.
    Run(Pass),
    /// Refused, with the words for the agent.
    Refused(String),
}

/// One connection as its source says, before the server's own parts are joined in.
#[derive(Clone, Debug)]
pub(crate) struct Entry {
    pub(crate) source: Source,
    pub(crate) connector: String,
    pub(crate) label: String,
    pub(crate) account: Option<String>,
    pub(crate) auth: &'static str,
    pub(crate) health: Option<ConnectionHealthView>,
    pub(crate) paused: Option<ConnectionPause>,
    pub(crate) snoozed_until: Option<Timestamp>,
    pub(crate) scope: Option<Value>,
    pub(crate) asleep: bool,
    pub(crate) legacy: bool,
}

impl Entry {
    pub(crate) fn new(
        source: Source,
        connector: impl Into<String>,
        label: impl Into<String>,
    ) -> Self {
        Self {
            legacy: source_legacy(&source),
            source,
            connector: connector.into(),
            label: label.into(),
            account: None,
            auth: "connected",
            health: None,
            paused: None,
            snoozed_until: None,
            scope: None,
            asleep: false,
        }
    }

    /// Joins in the lifecycle the server keeps for it (for the sources that keep none).
    pub(crate) fn with_state(mut self, state: Option<&StoredConnectionState>) -> Self {
        if let Some(state) = state {
            if let Some(label) = state.label.clone().filter(|l| !l.is_empty()) {
                self.label = label;
            }
            if let Some(at) = state.paused_at {
                self.paused = Some(ConnectionPause {
                    at: Some(timestamp_to_api(at)),
                    by: state.paused_by.clone(),
                });
            }
            self.snoozed_until = state.snoozed_until;
            self.scope = state
                .scope
                .as_deref()
                .and_then(|s| serde_json::from_str(s).ok());
        }
        self
    }
}

/// What the gate's first step reads.
#[derive(Clone, Copy, Debug, Default)]
struct Lifecycle {
    paused: bool,
    auth_expired: bool,
}

/// The connections and Spaces service.
#[derive(Clone, Debug)]
pub struct ConnectionService {
    pub(crate) inner: Arc<Inner>,
}

#[derive(Debug)]
pub(crate) struct Inner {
    pub(crate) storage: Arc<dyn ConnectionStorage>,
    pub(crate) host_port: Arc<dyn ConnectionHost>,
    pub(crate) access: SpaceAccess,
    pub(crate) clock: Arc<dyn Clock>,
    pub(crate) events: broadcast::Sender<ConnectionEvent>,
    pub(crate) broker: AuthBroker,
    pub(crate) host: McpHost,
    pub(crate) whatsapp_web: std::sync::atomic::AtomicBool,
    pub(crate) secrets_dir: std::path::PathBuf,
    pub(crate) migrated: tokio::sync::OnceCell<()>,
    /// One lifecycle pass at a time.
    pub(crate) watching: tokio::sync::Mutex<()>,
    /// Wakes the watcher when a sign-in state changes.
    pub(crate) nudge: Arc<tokio::sync::Notify>,
    /// Where the inbound clients' tokens get their randomness.
    pub(crate) random: Arc<dyn RandomSource>,
    /// The `/mcp/external` gateway: its address, the account's issuer and its keys.
    pub(crate) inbound: inbound::InboundAuth,
    /// Optional custom mail transport (`MockMailTransport` in tests; `None` uses TLS sockets).
    pub(crate) mail_transport: Option<Arc<dyn opensecond_connector_imap::MailTransport>>,
    /// Optional external `SaaS` connectors + browse catalog plugin bridge.
    pub(crate) external: Arc<std::sync::OnceLock<Arc<dyn super::ExternalConnectors>>>,
}

/// What connections reach outside the server, and how: what a test swaps.
#[derive(Clone, Debug)]
pub struct ConnectionDeps {
    /// Where the OAuth providers and the apps' APIs are.
    pub endpoints: Endpoints,
    /// How a local MCP server's command runs.
    pub launcher: Arc<dyn ProcessLauncher>,
    /// Remote MCP servers on loopback addresses (and plain `http` there) too: tests only.
    pub allow_loopback: bool,
    /// How old an MCP server's tool list may be before it is read (and classified) again.
    pub mcp_tool_list_ttl_secs: u64,
    /// The account's authorization server, whose tokens `/mcp/external` takes besides the
    /// client grants (none: client grants only).
    pub inbound_issuer: Option<inbound::InboundIssuer>,
    /// Optional custom `IMAP`/`SMTP` transport for offline tests (`None` uses real TLS).
    pub mail_transport: Option<Arc<dyn opensecond_connector_imap::MailTransport>>,
}

impl Default for ConnectionDeps {
    /// The real providers, local MCP servers as child processes, public `https` servers only.
    fn default() -> Self {
        Self {
            endpoints: Endpoints::default(),
            launcher: Arc::new(LocalLauncher),
            allow_loopback: false,
            mcp_tool_list_ttl_secs: 60,
            inbound_issuer: None,
            mail_transport: None,
        }
    }
}

/// What the connections service is built from besides the database.
#[derive(Clone, Debug)]
pub struct ConnectionParts {
    /// What time it is.
    pub clock: Arc<dyn Clock>,
    /// Where flow ids and the vault's keys get their randomness.
    pub random: Arc<dyn RandomSource>,
    /// The secrets directory: the vault's key, and the server's own OAuth clients.
    pub secrets_dir: std::path::PathBuf,
    /// Where the owner's browser reaches this server, without a final `/`.
    pub public_url: String,
    /// Where Google sends the owner back when the server's own Google client signs in; none:
    /// `<public url>/gmail/callback`, the address that client was always registered with.
    pub google_redirect: Option<String>,
    /// The outside world.
    pub deps: ConnectionDeps,
}

impl ConnectionService {
    /// The service over `db`, telling time by `clock`.
    ///
    /// # Panics
    ///
    /// Never: the Space schema is fixed, and the library takes it.
    #[must_use]
    pub fn new(
        storage: Arc<dyn ConnectionStorage>,
        host_port: Arc<dyn ConnectionHost>,
        parts: ConnectionParts,
    ) -> Self {
        let (events, _) = broadcast::channel(EVENTS_CAPACITY);
        let nudge = Arc::new(tokio::sync::Notify::new());
        #[expect(
            clippy::expect_used,
            reason = "a fixed schema the library always takes"
        )]
        let access = SpaceAccess::new().expect("the Space schema is valid");
        let vault = ConnectionVault::new(
            Arc::clone(&storage),
            parts.secrets_dir.clone(),
            Arc::clone(&parts.random),
            Arc::clone(&parts.clock),
        );
        let broker = AuthBroker::new(
            vault,
            opensecond_plugin_sdk::secrets::Secrets::new(parts.secrets_dir.clone()),
            parts.deps.endpoints,
            format!(
                "{}{}",
                parts.public_url.trim_end_matches('/'),
                opensecond_api::paths::CONNECTION_OAUTH_CALLBACK
            ),
            parts.google_redirect.unwrap_or_else(|| {
                format!("{}/gmail/callback", parts.public_url.trim_end_matches('/'))
            }),
            Arc::clone(&parts.clock),
            Arc::clone(&parts.random),
            events.clone(),
            Arc::clone(&nudge),
        );
        let policy = if parts.deps.allow_loopback {
            UrlPolicy::allow_loopback()
        } else {
            UrlPolicy::strict()
        };
        Self {
            inner: Arc::new(Inner {
                storage,
                host_port,
                access,
                clock: parts.clock,
                events,
                broker,
                host: McpHost::new(
                    parts.deps.launcher,
                    policy,
                    parts.deps.mcp_tool_list_ttl_secs,
                ),
                whatsapp_web: std::sync::atomic::AtomicBool::new(false),
                secrets_dir: parts.secrets_dir,
                migrated: tokio::sync::OnceCell::new(),
                watching: tokio::sync::Mutex::new(()),
                nudge,
                random: parts.random,
                inbound: inbound::InboundAuth::new(&parts.public_url, parts.deps.inbound_issuer),
                mail_transport: parts.deps.mail_transport,
                external: Arc::new(std::sync::OnceLock::new()),
            }),
        }
    }

    /// The auth broker.
    #[must_use]
    pub fn broker(&self) -> &AuthBroker {
        &self.inner.broker
    }

    /// The MCP host.
    #[must_use]
    pub fn host(&self) -> &McpHost {
        &self.inner.host
    }

    /// The secrets the library's connectors read (fresh access tokens, sealed keys).
    #[must_use]
    pub fn token_secrets(&self) -> TokenSecrets {
        TokenSecrets::new(self.inner.broker.clone())
    }

    /// Binds the external `SaaS` connectors + App Browse plugin bridge.
    pub fn bind_external_connectors(&self, bridge: Arc<dyn super::ExternalConnectors>) {
        drop(self.inner.external.set(bridge));
    }

    /// Returns the bound external `SaaS` connectors + App Browse plugin bridge, if enabled.
    #[must_use]
    pub fn external_connectors(&self) -> Option<&Arc<dyn super::ExternalConnectors>> {
        self.inner.external.get()
    }

    /// Generates a short random suffix for connector idempotency keys.
    #[must_use]
    pub fn next_idempotency_suffix(&self) -> String {
        let mut bytes = [0_u8; 8];
        if self.inner.random.fill(&mut bytes).is_ok() {
            super::vault::hex(&bytes)
        } else {
            self.now().as_nanosecond().to_string()
        }
    }

    /// The kernel host port used for cross-service and sibling-plugin calls.
    #[must_use]
    pub fn host_port(&self) -> &Arc<dyn ConnectionHost> {
        &self.inner.host_port
    }

    /// The backing storage port.
    #[must_use]
    pub fn storage(&self) -> &Arc<dyn ConnectionStorage> {
        &self.inner.storage
    }

    /// Notifies the onboarding plugin that workspace readiness may have changed.
    pub async fn notify_onboarding_changed(&self) {
        self.inner.host_port.notify_onboarding_changed().await;
    }

    /// Server shutdown token used to terminate live SSE streams.
    #[must_use]
    pub fn stopping(&self) -> tokio_util::sync::CancellationToken {
        self.inner.host_port.stopping()
    }

    /// Lists all Scope metadata records.
    ///
    /// # Errors
    ///
    /// [`ConnectionStorageError`].
    pub async fn scopes_all_meta(
        &self,
    ) -> Result<Vec<opensecond_core::scope::ScopeMeta>, ConnectionStorageError> {
        self.inner.storage.scopes_all_meta().await
    }

    /// Fetches Scope metadata for `room`.
    ///
    /// # Errors
    ///
    /// [`ConnectionStorageError`].
    pub async fn scope_meta(
        &self,
        room: opensecond_core::RoomId,
    ) -> Result<Option<opensecond_core::scope::ScopeMeta>, ConnectionStorageError> {
        self.inner.storage.scope_meta(room).await
    }

    /// Notes whether the owner's WhatsApp can be sent through WhatsApp Web in the server's
    /// browser; without it, `whatsapp:owner` reads `read_only`.
    pub fn set_whatsapp_web(&self, available: bool) {
        self.inner
            .whatsapp_web
            .store(available, std::sync::atomic::Ordering::Relaxed);
    }

    /// Tells the live stream `event`.
    pub(crate) fn tell(&self, event: ConnectionEvent) {
        drop(self.inner.events.send(event));
    }

    /// The live `connection.*` events.
    #[must_use]
    pub fn subscribe(&self) -> broadcast::Receiver<ConnectionEvent> {
        self.inner.events.subscribe()
    }

    pub(crate) fn now(&self) -> Timestamp {
        self.inner.clock.now()
    }

    // ── Spaces ──

    /// Every Space, the Personal Space first.
    ///
    /// # Errors
    ///
    /// [`ConnectionStorageError`].
    pub async fn spaces(&self) -> Result<SpacesPage, ConnectionStorageError> {
        Ok(SpacesPage {
            spaces: self
                .inner
                .storage
                .spaces_list()
                .await?
                .iter()
                .map(space_view)
                .collect(),
        })
    }

    /// Makes a shared Space.
    ///
    /// # Errors
    ///
    /// [`ConnectionStorageError`].
    pub async fn create_space(
        &self,
        write: &SpaceWrite,
    ) -> Result<SpaceView, ConnectionStorageError> {
        let space = self
            .inner
            .storage
            .space_create(
                &NewSpace {
                    name: write.name.trim().to_owned(),
                    slug: nonempty(write.slug.as_deref()),
                    description: nonempty(write.description.as_deref()),
                    accent: nonempty(write.accent.as_deref()),
                    default_model: nonempty(write.default_model.as_deref()),
                },
                self.now(),
            )
            .await?;
        Ok(space_view(&space))
    }

    /// Changes the Space `id`.
    ///
    /// # Errors
    ///
    /// [`SpaceError`].
    pub async fn update_space(&self, id: i64, patch: &SpacePatch) -> Result<SpaceView, SpaceError> {
        let clear = |value: &Option<String>| value.as_deref().map(|v| nonempty(Some(v)));
        let change = SpaceChange {
            name: patch
                .name
                .as_deref()
                .map(str::trim)
                .filter(|n| !n.is_empty())
                .map(str::to_owned),
            slug: clear(&patch.slug),
            description: clear(&patch.description),
            accent: clear(&patch.accent),
            default_model: clear(&patch.default_model),
        };
        self.inner
            .storage
            .space_update(SpaceId::new(id), &change)
            .await?
            .map(|space| space_view(&space))
            .ok_or(SpaceError::NotFound)
    }

    /// Deletes the Space `id` and its bindings; never the Personal Space.
    ///
    /// # Errors
    ///
    /// [`SpaceError`].
    pub async fn delete_space(&self, id: i64) -> Result<(), SpaceError> {
        match self.inner.storage.space_delete(SpaceId::new(id)).await {
            Ok(true) => Ok(()),
            Ok(false) => Err(SpaceError::NotFound),
            Err(SpaceRemoval::Storage(error)) => Err(SpaceError::Database(error)),
            Err(other) => Err(SpaceError::Conflict(capitalized(&other.to_string()))),
        }
    }

    // ── The composite view ──

    /// Every connection that matches `query`, and the week's numbers over all of them.
    ///
    /// # Errors
    ///
    /// [`ConnectionError::Database`].
    pub async fn list(&self, query: &ConnectionsQuery) -> Result<ConnectionsPage, ConnectionError> {
        let views = self.views().await?;
        let now = self.now();
        let mut kpis = ConnectionKpis::default();
        for view in &views {
            match view.state {
                ConnectionStatus::Connected => kpis.connected += 1,
                ConnectionStatus::NeedsYou
                    if view
                        .snoozed_until
                        .as_ref()
                        .and_then(|t| t.as_str().parse::<Timestamp>().ok())
                        .is_none_or(|until| until <= now) =>
                {
                    kpis.needs_you += 1;
                }
                _ => {}
            }
        }
        let counts = self.inner.storage.counts_since(now - WEEK).await?;
        kpis.actions_this_week = counts.actions;
        kpis.sent_without_ok = counts.sent_without_ok;
        kpis.sent_under_standing_ok = counts.sent_under_standing_ok;
        let connections = views
            .into_iter()
            .filter(|view| {
                query
                    .kind
                    .as_deref()
                    .is_none_or(|kind| view.kind.as_str() == kind)
                    && query.space.is_none_or(|space| view.spaces.contains(&space))
            })
            .collect();
        Ok(ConnectionsPage { connections, kpis })
    }

    /// The connection `id`.
    ///
    /// # Errors
    ///
    /// [`ConnectionError::NotFound`], or the database's.
    pub async fn get(&self, id: &str) -> Result<ConnectionView, ConnectionError> {
        self.views()
            .await?
            .into_iter()
            .find(|view| view.id == id)
            .ok_or(ConnectionError::NotFound)
    }

    /// The connection `id` with what waits on it in detail (`impact`).
    ///
    /// # Errors
    ///
    /// [`ConnectionError::NotFound`], or the database's.
    pub async fn detail(&self, id: &str) -> Result<ConnectionView, ConnectionError> {
        let mut view = self.get(id).await?;
        let (discovery, flipped_expired) =
            self.discover_connection(id, view.paused.is_some()).await;
        if flipped_expired {
            view = self.get(id).await?;
        }
        view.impact = Some(self.impact(&view).await?);
        view.discovery = discovery;
        Ok(view)
    }

    async fn discover_connection(
        &self,
        id: &str,
        paused: bool,
    ) -> (
        Option<opensecond_api::connections::ConnectionDiscovery>,
        bool,
    ) {
        let Ok(Some(stored)) = self.inner.storage.connector_get(id).await else {
            return (None, false);
        };
        let Some(external) = self.external_connectors() else {
            return (None, false);
        };
        match stored.connector.as_str() {
            "imap" => external.discover_imap(&stored, paused).await,
            "google-drive" => external.discover_gdrive(&stored, paused).await,
            _ => (None, false),
        }
    }

    /// Changes the connection `id` as `patch` says, each part where it lives, and tells the
    /// live stream.
    ///
    /// # Errors
    ///
    /// [`ConnectionError`].
    #[expect(
        clippy::too_many_lines,
        reason = "checks every part, then changes each where it lives"
    )]
    pub async fn patch(
        &self,
        id: &str,
        patch: &ConnectionPatch,
    ) -> Result<ConnectionView, ConnectionError> {
        let current = self.get(id).await?;
        let source = Source::of(&current.id).ok_or(ConnectionError::NotFound)?;
        let now = self.now();

        // Check everything first, so a refused part changes nothing.
        let mut rules = Vec::new();
        if let Some(groups) = &patch.groups {
            for (group_id, policy) in groups {
                let spec = source.group(group_id).ok_or_else(|| {
                    ConnectionError::UnknownGroup(format!(
                        "{} has no action group \"{group_id}\".",
                        current.label
                    ))
                })?;
                let policy = Policy::from_api(policy).ok_or_else(|| {
                    ConnectionError::UnknownGroup(format!(
                        "\"{}\" is not a policy: allow, ask or never.",
                        policy.as_str()
                    ))
                })?;
                let rule = gate::scoped_rule(&source, spec, policy)
                    .map_err(|why| ConnectionError::FixedCore(capitalized(&why)))?;
                let rule = serde_json::to_string(&rule)
                    .map_err(|e| ConnectionError::Invalid(e.to_string()))?;
                rules.push(StoredPolicy {
                    connection_id: current.id.clone(),
                    action_group: spec.id.to_owned(),
                    policy: policy.as_str().to_owned(),
                    rule,
                    updated_at: now,
                });
            }
        }
        let spaces = self.spaces_to_bind(patch).await?;
        let snooze = match patch.snoozed_until.as_deref().map(str::trim) {
            None => None,
            Some("") => Some(None),
            Some(text) => Some(Some(text.parse::<Timestamp>().map_err(|_| {
                ConnectionError::Invalid(format!("snoozedUntil {text:?} is not an instant."))
            })?)),
        };
        let label = patch.label.as_deref().map(|l| nonempty(Some(l)));
        if let Some(scope) = &patch.scope
            && let Some(external) = self.external_connectors()
        {
            if matches!(source, Source::Imap(_)) {
                external
                    .validate_imap_scope(scope)
                    .map_err(ConnectionError::Invalid)?;
            } else if matches!(source, Source::GoogleDrive(_)) {
                external
                    .validate_gdrive_scope(scope)
                    .map_err(ConnectionError::Invalid)?;
            }
        }

        // Then change each part where it lives.
        for rule in &rules {
            self.inner.storage.set_policy(rule).await?;
        }
        if let Some(spaces) = spaces {
            self.inner
                .storage
                .set_bindings(&source.object(), &spaces, now)
                .await?;
        }
        match &source {
            Source::Bridge { connection, .. } => {
                self.patch_bridge(connection, patch, label.clone(), snooze)
                    .await?;
            }
            Source::Provider { device, instance } => {
                if patch.scope.is_some() || snooze.is_some() {
                    return Err(ConnectionError::Invalid(
                        "An AI account has no scope or snooze.".to_owned(),
                    ));
                }
                let enabled = patch.paused.map(|paused| !paused);
                let next_label = label.clone().flatten();
                if enabled.is_some() || next_label.is_some() {
                    self.inner
                        .host_port
                        .provider_patch(device, instance, enabled, next_label)
                        .await
                        .map_err(ConnectionError::Invalid)?;
                }
            }
            _ => {
                let mut state = self
                    .inner
                    .storage
                    .state(&current.id)
                    .await?
                    .unwrap_or_else(|| StoredConnectionState {
                        connection_id: current.id.clone(),
                        ..StoredConnectionState::default()
                    });
                if let Some(label) = label {
                    state.label = label;
                }
                match patch.paused {
                    Some(true) if state.paused_at.is_none() => {
                        state.paused_at = Some(now);
                        state.paused_by = Some("owner".to_owned());
                    }
                    Some(false) => {
                        state.paused_at = None;
                        state.paused_by = None;
                        state.snoozed_until = None;
                    }
                    _ => {}
                }
                if let Some(snooze) = snooze {
                    state.snoozed_until = snooze;
                }
                if let Some(scope) = &patch.scope {
                    state.scope = (!scope.is_null()).then(|| scope.to_string());
                }
                self.inner.storage.put_state(&state, now).await?;
            }
        }
        let view = self.get(id).await?;
        drop(self.inner.events.send(ConnectionEvent {
            id: view.id.clone(),
            connection: Some(view.clone()),
            flow: None,
            lifecycle: None,
            routing: None,
        }));
        // A pause, a resume, a snooze or a Space binding: what waits on it follows at once.
        if let Err(error) = Box::pin(self.reconcile()).await {
            tracing::warn!(%error, connection = %id, "connections: the change wasn't followed through");
            return Ok(view);
        }
        self.get(id).await
    }

    #[expect(
        clippy::option_option,
        reason = "left out (unchanged), cleared and a value are three different changes"
    )]
    async fn patch_bridge(
        &self,
        connection: &str,
        patch: &ConnectionPatch,
        label: Option<Option<String>>,
        snooze: Option<Option<Timestamp>>,
    ) -> Result<(), ConnectionError> {
        let now = opensecond_connector_core::Timestamp::from_unix_secs(self.now().as_second());
        let paused = patch.paused;
        let scope = patch.scope.clone();
        let update = move |meta: &mut ConnectionMeta| {
            match paused {
                Some(true) => meta.pause(Some("owner".to_owned()), now),
                Some(false) => meta.resume(now),
                None => {}
            }
            if let Some(label) = &label {
                meta.label.clone_from(label);
                meta.updated_at_utc = now;
            }
            if let Some(snooze) = snooze {
                meta.snooze(
                    snooze.map(|t| {
                        opensecond_connector_core::Timestamp::from_unix_secs(t.as_second())
                    }),
                    now,
                );
            }
            if let Some(scope) = &scope {
                meta.set_scope((!scope.is_null()).then(|| scope.clone()), now);
            }
        };
        if !self
            .inner
            .host_port
            .jisr_update_connection(connection, &update)
            .await
            .map_err(ConnectionError::Invalid)?
        {
            return Err(ConnectionError::NotFound);
        }
        Ok(())
    }

    /// The Spaces `patch` binds to, checked to exist; none when it doesn't bind.
    /// Binds `source` to `spaces` (every one must exist) and tells the live stream: how a
    /// connection signed in with a Space selected beforehand lands in it.
    ///
    /// # Errors
    ///
    /// [`ConnectionError::Invalid`] for a Space that doesn't exist, or the database's.
    /// Replaces `source`'s Space bindings with `spaces` and notifies subscribers.
    ///
    /// # Errors
    ///
    /// [`ConnectionError::Invalid`] for an unknown Space, or storage errors.
    pub async fn bind_spaces(
        &self,
        source: &Source,
        spaces: &[SpaceId],
    ) -> Result<(), ConnectionError> {
        let known: Vec<SpaceId> = self
            .inner
            .storage
            .spaces_list()
            .await?
            .into_iter()
            .map(|s| s.id)
            .collect();
        if let Some(missing) = spaces.iter().find(|s| !known.contains(s)) {
            return Err(ConnectionError::Invalid(format!(
                "No Space {}.",
                missing.get()
            )));
        }
        self.inner
            .storage
            .set_bindings(&source.object(), spaces, self.now())
            .await?;
        if let Ok(view) = self.get(&source.id()).await {
            drop(self.inner.events.send(ConnectionEvent {
                id: view.id.clone(),
                connection: Some(view),
                flow: None,
                lifecycle: None,
                routing: None,
            }));
        }
        Ok(())
    }

    /// Which of `ids` are not Spaces.
    ///
    /// # Errors
    ///
    /// [`ConnectionStorageError`].
    pub async fn unknown_spaces(&self, ids: &[i64]) -> Result<Vec<i64>, ConnectionStorageError> {
        let known: Vec<i64> = self
            .inner
            .storage
            .spaces_list()
            .await?
            .into_iter()
            .map(|s| s.id.get())
            .collect();
        Ok(ids
            .iter()
            .copied()
            .filter(|id| !known.contains(id))
            .collect())
    }

    async fn spaces_to_bind(
        &self,
        patch: &ConnectionPatch,
    ) -> Result<Option<Vec<SpaceId>>, ConnectionError> {
        let all: Vec<SpaceId> = self
            .inner
            .storage
            .spaces_list()
            .await?
            .into_iter()
            .map(|s| s.id)
            .collect();
        if patch.all_spaces == Some(true) {
            return Ok(Some(all));
        }
        let Some(wanted) = &patch.spaces else {
            return Ok(None);
        };
        let mut spaces = Vec::new();
        for id in wanted {
            let space = SpaceId::new(*id);
            if !all.contains(&space) {
                return Err(ConnectionError::Invalid(format!("No Space {id}.")));
            }
            if !spaces.contains(&space) {
                spaces.push(space);
            }
        }
        Ok(Some(spaces))
    }

    /// Disconnects the connection `id` where it lives and forgets what the server kept of it
    /// but its ledger.
    ///
    /// # Errors
    ///
    /// [`ConnectionError::NotFound`]; [`ConnectionError::Conflict`] for one that is
    /// disconnected where it lives (an AI account, the Mac, the legacy messaging accounts).
    pub async fn delete(&self, id: &str) -> Result<(), ConnectionError> {
        let current = self.get(id).await?;
        let source = Source::of(&current.id).ok_or(ConnectionError::NotFound)?;
        let library = self.inner.storage.connector_get(&current.id).await?;
        match &source {
            _ if library.is_some() => {
                if let Some(stored) = &library {
                    self.disconnect_library(stored).await;
                }
            }
            Source::Bridge { connection, .. } => {
                if !self
                    .inner
                    .host_port
                    .jisr_remove_connection(connection)
                    .await
                    .map_err(ConnectionError::Invalid)?
                {
                    return Err(ConnectionError::NotFound);
                }
            }
            Source::Chrome(profile) => {
                if !self
                    .inner
                    .host_port
                    .chrome_disconnect(*profile)
                    .await
                    .map_err(ConnectionError::Invalid)?
                {
                    return Err(ConnectionError::NotFound);
                }
            }
            _ => {
                return Err(ConnectionError::Conflict(format!(
                    "{} is disconnected where it is set up, not here.",
                    current.label
                )));
            }
        }
        self.inner
            .storage
            .forget(&current.id, &source.object())
            .await?;
        self.prune_from_routing(&current.connector, &current.id)
            .await;
        self.forget_dependencies(&current.id, &current.label).await;
        drop(self.inner.events.send(ConnectionEvent {
            id: current.id,
            connection: None,
            flow: None,
            lifecycle: None,
            routing: None,
        }));
        Ok(())
    }

    /// The connection `id`'s ledger rows before the row `before`, newest first.
    ///
    /// # Errors
    ///
    /// [`ConnectionError::NotFound`] for an id that names no connection, or the database's.
    pub async fn activity(
        &self,
        id: &str,
        before: Option<i64>,
    ) -> Result<ConnectionActivityPage, ConnectionError> {
        if id != inbound::EXTERNAL_MEMORY_CONNECTION_ID && Source::of(id).is_none() {
            return Err(ConnectionError::NotFound);
        }
        let rows = self
            .inner
            .storage
            .ledger(id, before, ACTIVITY_PAGE)
            .await?
            .into_iter()
            .map(|row| ConnectionActivity {
                id: row.id,
                at: timestamp_to_api(row.entry.at),
                group: row.entry.action_group,
                tool: row.entry.tool,
                space: row.entry.space_id,
                decision: row.entry.decision,
                task: row.entry.task_id,
                agent: row.entry.agent_id,
                inbound_client: row.entry.inbound_client,
                standing_ok: row.entry.standing_ok,
                as_owner: row.entry.as_owner,
            })
            .collect();
        Ok(ConnectionActivityPage { rows })
    }

    /// Every connection, joined with its Spaces, policies and the week's actions.
    pub(crate) async fn views(&self) -> Result<Vec<ConnectionView>, ConnectionError> {
        let entries = self.entries().await?;
        let all_spaces: BTreeSet<i64> = self
            .inner
            .storage
            .spaces_list()
            .await?
            .into_iter()
            .map(|s| s.id.get())
            .collect();
        let mut bindings: BTreeMap<String, Vec<i64>> = BTreeMap::new();
        for (object, space) in self.inner.storage.bindings().await? {
            bindings.entry(object).or_default().push(space.get());
        }
        let mut policies: BTreeMap<(String, String), Policy> = BTreeMap::new();
        for stored in self.inner.storage.policies().await? {
            // A rule the library refuses reads as the strictest.
            let policy = gate::stored_policy(&stored.rule).unwrap_or(Policy::Never);
            policies.insert((stored.connection_id, stored.action_group), policy);
        }
        let actions = self
            .inner
            .storage
            .actions_by_connection(self.now() - WEEK)
            .await?;
        let dependents = self.dependents().await?;
        let alerts: BTreeMap<String, opensecond_api::connections::ConnectionAlert> = self
            .inner
            .storage
            .dep_outages()
            .await?
            .iter()
            .filter_map(|o| Some((o.connection_id.clone(), lifecycle::alert_of(o)?)))
            .collect();
        Ok(entries
            .into_iter()
            .map(|entry| {
                let id = entry.source.id();
                let spaces = bindings
                    .get(&entry.source.object())
                    .cloned()
                    .unwrap_or_else(|| vec![SpaceId::PERSONAL.get()]);
                let groups: Vec<ConnectionGroupView> = entry
                    .source
                    .groups()
                    .iter()
                    .map(|spec| {
                        let policy = policies
                            .get(&(id.clone(), spec.id.to_owned()))
                            .copied()
                            .unwrap_or(spec.default);
                        ConnectionGroupView {
                            id: spec.id.to_owned(),
                            label: spec.label.to_owned(),
                            policy: policy.to_api(),
                            default_policy: spec.default.to_api(),
                            fixed_core: spec.fixed_core,
                        }
                    })
                    .collect();
                let mut state = state_of(&entry, &groups);
                if entry.source == Source::WhatsAppOwner
                    && state != ConnectionStatus::Paused
                    && !self
                        .inner
                        .whatsapp_web
                        .load(std::sync::atomic::Ordering::Relaxed)
                {
                    // No browser for WhatsApp Web here: nothing can be sent as the owner.
                    state = ConnectionStatus::ReadOnly;
                }
                ConnectionView {
                    kind: kind_api(entry.source.kind()),
                    connector: entry.connector.clone(),
                    label: entry.label.clone(),
                    account: entry.account.clone(),
                    all_spaces: all_spaces.iter().all(|s| spaces.contains(s)),
                    spaces,
                    state,
                    auth: entry.auth.to_owned(),
                    paused: entry.paused.clone(),
                    snoozed_until: entry.snoozed_until.map(timestamp_to_api),
                    health: entry.health.clone(),
                    groups,
                    scope: entry.scope.clone(),
                    actions_this_week: actions.get(&id).copied().unwrap_or(0),
                    legacy: entry.legacy,
                    dependents: dependents.get(&id).copied().unwrap_or_default(),
                    alert: alerts.get(&id).cloned(),
                    impact: None,
                    discovery: None,
                    id,
                }
            })
            .collect())
    }

    /// Every connection, as each source says.
    #[expect(
        clippy::too_many_lines,
        reason = "one block per source, in the view's order"
    )]
    async fn entries(&self) -> Result<Vec<Entry>, ConnectionError> {
        self.migrate_legacy().await;
        let states: BTreeMap<String, StoredConnectionState> = self
            .inner
            .storage
            .states()
            .await?
            .into_iter()
            .map(|s| (s.connection_id.clone(), s))
            .collect();
        let kept = |source: &Source| states.get(&source.id());
        let mut out = Vec::new();

        // Apps: the connector bridge.
        for connection in self.inner.host_port.jisr_connections().await {
            let meta = &connection.meta;
            if meta.connector_id != catalog::BRIDGE_CONNECTOR {
                continue;
            }
            let source = Source::Bridge {
                connector: meta.connector_id.clone(),
                connection: meta.tenant.connection_id.clone(),
            };
            let mut entry = Entry::new(
                source,
                meta.connector_id.clone(),
                meta.label
                    .clone()
                    .unwrap_or_else(|| meta.tenant.connection_id.clone()),
            );
            entry.account.clone_from(&meta.account_label);
            let down = connection
                .health
                .as_ref()
                .is_some_and(|h| h.status == HealthStatus::Down);
            entry.auth = if down {
                "expired"
            } else if connection.token_configured {
                "connected"
            } else {
                "needs_setup"
            };
            entry.health = connection.health.as_ref().map(health_view);
            entry.paused = meta.paused_at_utc.map(|at| ConnectionPause {
                at: Some(timestamp_to_api(from_secs(at.unix_secs()))),
                by: meta.paused_by.clone(),
            });
            entry.snoozed_until = meta.snoozed_until_utc.map(|t| from_secs(t.unix_secs()));
            entry.scope.clone_from(&meta.scope);
            out.push(entry);
        }

        // AI accounts and pools.
        for instance in self.inner.host_port.provider_instances().await {
            let source = Source::Provider {
                device: instance.device.clone(),
                instance: instance.id.clone(),
            };
            let mut entry = Entry::new(source, instance.driver.as_str(), instance.label.clone());
            entry.account.clone_from(&instance.auth_detail);
            entry.auth = match instance.auth {
                ProviderAuth::Authenticated => "connected",
                ProviderAuth::Unauthenticated => "needs_setup",
                _ => "unknown",
            };
            entry.health = Some(ConnectionHealthView {
                status: if instance.error.is_some() {
                    "down"
                } else if instance.auth == ProviderAuth::Authenticated {
                    "ok"
                } else {
                    "unknown"
                }
                .to_owned(),
                last_ok_at: instance
                    .checked_at
                    .as_deref()
                    .and_then(|s| s.parse::<Timestamp>().ok())
                    .map(timestamp_to_api),
                consecutive_failures: 0,
                next_retry_at: instance
                    .limited_until
                    .as_deref()
                    .and_then(|s| s.parse::<Timestamp>().ok())
                    .map(timestamp_to_api),
                last_error: instance.error.clone(),
            });
            if !instance.enabled {
                entry.paused = Some(ConnectionPause { at: None, by: None });
            }
            out.push(entry);
        }
        for pool in self.inner.host_port.pools_list().await {
            let source = Source::Pool(pool.id.clone());
            let entry =
                Entry::new(source.clone(), "pool", pool.label.clone()).with_state(kept(&source));
            out.push(entry);
        }

        // Devices: Chrome profiles and the Mac.
        for profile in self
            .inner
            .host_port
            .chrome_summary()
            .await
            .map_err(ConnectionError::Store)?
        {
            let source = Source::Chrome(profile.id);
            let mut entry = Entry::new(source.clone(), "chrome", profile.label.clone())
                .with_state(kept(&source));
            entry.account.clone_from(&profile.email);
            entry.asleep = !profile.connected;
            entry.health = Some(ConnectionHealthView {
                status: if profile.connected { "ok" } else { "unknown" }.to_owned(),
                last_ok_at: profile
                    .seen
                    .as_deref()
                    .and_then(|s| s.parse::<Timestamp>().ok())
                    .map(timestamp_to_api),
                consecutive_failures: 0,
                next_retry_at: None,
                last_error: None,
            });
            out.push(entry);
        }
        match self.inner.host_port.mac_health().await {
            HostMacHealth::NotSetUp => {}
            answer => {
                let online = answer == HostMacHealth::Online;
                let mut entry =
                    Entry::new(Source::Hands, "hands", "Your Mac").with_state(kept(&Source::Hands));
                entry.asleep = !online;
                entry.health = Some(ConnectionHealthView {
                    status: if online { "ok" } else { "unknown" }.to_owned(),
                    last_ok_at: None,
                    consecutive_failures: 0,
                    next_retry_at: None,
                    last_error: None,
                });
                out.push(entry);
            }
        }

        // The connector library's: apps signed in through the broker, MCP servers through the
        // host, and the Slack workspaces whose tokens moved into the vault.
        let kept_owned = |source: &Source| kept(source).cloned();
        let library = self.library_entries(&kept_owned).await?;
        let mut ids: BTreeSet<String> = library.iter().map(|e| e.source.id()).collect();
        for mut entry in library {
            if let Source::Gmail(account) = &entry.source
                && entry.auth == "connected"
                && let Some(status) = self.inner.host_port.gmail_status(account).await
            {
                if entry.account.is_none() {
                    entry.account = status.email;
                }
                if let Some(error) = status.error {
                    entry.health = Some(down(error));
                }
            }
            out.push(entry);
        }
        // Slack workspaces the owner's Mac reads, with no token here: reading only.
        for workspace in self.inner.host_port.slack_saved_workspaces().await {
            let source = Source::Slack(workspace.to_lowercase());
            if ids.insert(source.id()) {
                out.push(Entry::new(source.clone(), "slack", workspace).with_state(kept(&source)));
            }
        }
        let whatsapp = self.inner.host_port.whatsapp_connection().await;
        if whatsapp.set_up {
            let source = Source::WhatsAppAssistant;
            let mut entry = Entry::new(source.clone(), "whatsapp", "The assistant's WhatsApp")
                .with_state(kept(&source));
            entry.account.clone_from(&whatsapp.number);
            if whatsapp.state != "open" {
                entry.auth = "needs_setup";
                if let Some(error) = whatsapp.error.filter(|e| !e.is_empty()) {
                    entry.health = Some(down(error));
                }
            }
            out.push(entry);
        }
        let owner = Source::WhatsAppOwner;
        out.push(Entry::new(owner.clone(), "whatsapp", "Your WhatsApp").with_state(kept(&owner)));
        // MCP servers the agent sessions report (their own engine reaches them).
        for server in self.inner.host_port.switch_mcp_servers().await {
            let source = Source::Mcp(server.name.clone());
            if !ids.insert(source.id()) {
                continue;
            }
            let mut entry =
                Entry::new(source.clone(), "mcp", server.name.clone()).with_state(kept(&source));
            entry.legacy = true;
            match server.state.as_str() {
                "connected" => {}
                "needs-auth" => entry.auth = "needs_setup",
                "failed" => entry.health = Some(down(server.error.clone().unwrap_or_default())),
                _ => entry.asleep = true,
            }
            if !server.on && entry.paused.is_none() {
                entry.paused = Some(ConnectionPause { at: None, by: None });
            }
            out.push(entry);
        }
        Ok(out)
    }

    // ── The gate ──

    /// Steps 1 to 3 of the gate for `call`, writing the ledger row of every refusal and ask;
    /// a call let through is [`Self::finish`]ed once it has run.
    #[expect(clippy::too_many_lines, reason = "the gate's steps, in their order")]
    pub async fn admit(&self, call: &GateCall) -> Admission {
        let now = self.now();
        let group = call.source.group(call.group);
        let entry = LedgerEntry {
            at: now,
            connection_id: call.source.id(),
            kind: call.source.kind().as_str().to_owned(),
            action_group: call.group.to_owned(),
            tool: call.tool.clone(),
            space_id: call.space.get().to_string(),
            scope_id: call.scope.map(|r| r.get().to_string()),
            task_id: call.task.map(opensecond_core::task::TaskId::key),
            agent_id: call.agent.clone(),
            as_owner: group.is_some_and(|g| g.as_owner),
            payload_digest: Some(gate::payload_digest(call)),
            inbound_client: call.inbound.as_ref().map(|i| i.client_id.clone()),
            ..LedgerEntry::default()
        };
        let name = call.source.id();

        // Check an outside client's grant boundaries (granted Spaces and scopes) before reading
        // or reconciling the connection's own lifecycle state.
        if let Some(inbound) = &call.inbound {
            if !inbound.spaces.contains(&call.space) {
                return self
                    .refuse(
                        entry,
                        "space_denied",
                        format!(
                            "inbound_space_denied: this client may act only in the Spaces the \
                             owner granted it, and Space {} isn't one.",
                            call.space.get()
                        ),
                    )
                    .await;
            }
            if call.group == "read" && !inbound.may_read {
                return self
                    .refuse(
                        entry,
                        "never",
                        format!(
                            "inbound_scope: reading {name} needs the mcp:read or mcp:tools scope, \
                             which only the owner can grant."
                        ),
                    )
                    .await;
            }
            if call.group != "read" && !inbound.may_change {
                return self
                    .refuse(
                        entry,
                        "never",
                        format!(
                            "inbound_scope: this client may only read; {} on {name} needs the \
                             mcp:tools scope, which only the owner can grant.",
                            group.map_or(call.group, |g| g.label)
                        ),
                    )
                    .await;
            }
        }

        // 1. Lifecycle.
        let life = match self.lifecycle(&call.source).await {
            Ok(life) => life,
            Err(error) => return self.refuse(entry, "paused", checked_failed(&error)).await,
        };
        if life.paused || life.auth_expired {
            // What waits on it follows (steps blocked, its Needs-you item up), once.
            if let Err(error) = Box::pin(self.reconcile()).await {
                tracing::warn!(%error, connection = %name, "connections: an outage wasn't followed through");
            }
        }
        if life.paused {
            return self
                .refuse(
                    entry,
                    "paused",
                    format!(
                        "connection_paused: the owner paused {name}. Nothing goes through it until \
                         they resume it in Connections; tell them if this task needs it."
                    ),
                )
                .await;
        }
        if life.auth_expired {
            return self
                .refuse(
                    entry,
                    "auth_expired",
                    format!(
                        "connection_auth_expired: {name}'s sign-in expired. The owner signs in \
                         again in Connections."
                    ),
                )
                .await;
        }

        // 2. Space.
        match self.usable(&call.source, call.space).await {
            Ok(true) => {}
            Ok(false) => {
                return self
                    .refuse(
                        entry,
                        "space_denied",
                        format!(
                            "connection_space_denied: {name} isn't in this room's Space. Only the \
                             owner can bind it to this Space, in Connections; don't work around it."
                        ),
                    )
                    .await;
            }
            Err(error) => {
                return self
                    .refuse(entry, "space_denied", checked_failed(&error))
                    .await;
            }
        }

        // 3. Policy.
        let rules = match self.rules_of(&name).await {
            Ok(rules) => rules,
            Err(error) => return self.refuse(entry, "never", checked_failed(&error)).await,
        };
        let now_secs = u64::try_from(now.as_second()).unwrap_or_default();
        let observed = call.task.map(|task| dependencies::Observed {
            connection: name.clone(),
            group: call.group.to_owned(),
            task,
        });
        match gate::evaluate(call, &rules, now_secs) {
            Verdict::Allow => Admission::Run(Pass {
                entry: Some(Box::new(LedgerEntry {
                    decision: "allowed".to_owned(),
                    ..entry
                })),
                observed,
            }),
            Verdict::Ask if call.self_asks => {
                // The tool asks the owner for this exact payload itself, before it acts.
                self.append(LedgerEntry {
                    decision: "asked".to_owned(),
                    ..entry
                })
                .await;
                Admission::Run(Pass {
                    entry: None,
                    observed,
                })
            }
            Verdict::Ask => {
                let label = group.map_or(call.group, |g| g.label);
                self.refuse(
                    entry,
                    "asked",
                    format!(
                        "connection_needs_ok: the owner asks to be asked before \"{label}\" on \
                         {name}. Ask them (task_ask, or in this chat) and wait: they allow it in \
                         Connections."
                    ),
                )
                .await
            }
            Verdict::Never(why) => {
                self.refuse(
                    entry,
                    "never",
                    format!(
                        "connection_never: {} on {name} is never allowed ({why}). No approval can \
                         change that; don't try another way.",
                        group.map_or(call.group, |g| g.label)
                    ),
                )
                .await
            }
        }
    }

    /// Step 5 for a call the gate let through: its ledger row, with how it ended.
    pub async fn finish(&self, pass: Pass, error: Option<String>) {
        if error.is_none()
            && let Some(observed) = Self::observed_of(&pass)
        {
            self.observe(observed).await;
        }
        if let Some(entry) = pass.entry {
            self.append(LedgerEntry {
                outcome: Some(if error.is_some() { "error" } else { "ok" }.to_owned()),
                error,
                ..*entry
            })
            .await;
        }
    }

    pub(crate) async fn refuse(
        &self,
        entry: LedgerEntry,
        decision: &str,
        text: String,
    ) -> Admission {
        self.append(LedgerEntry {
            decision: decision.to_owned(),
            ..entry
        })
        .await;
        Admission::Refused(text)
    }

    pub(crate) async fn append(&self, entry: LedgerEntry) {
        if let Err(error) = self.inner.storage.append_ledger(&entry).await {
            tracing::error!(%error, connection = %entry.connection_id, "action ledger: a row was not written");
        }
    }

    async fn lifecycle(&self, source: &Source) -> Result<Lifecycle, ConnectionStorageError> {
        match source {
            Source::Bridge { connection, .. } => {
                let found = self
                    .inner
                    .host_port
                    .jisr_connections()
                    .await
                    .into_iter()
                    .find(|c| c.meta.tenant.connection_id == *connection);
                Ok(found.map_or_else(Lifecycle::default, |c| Lifecycle {
                    paused: c.meta.is_paused(),
                    auth_expired: c
                        .health
                        .as_ref()
                        .is_some_and(|h| h.status == HealthStatus::Down),
                }))
            }
            Source::Provider { device, instance } => Ok(Lifecycle {
                paused: self
                    .inner
                    .host_port
                    .provider_instances()
                    .await
                    .iter()
                    .any(|i| i.device == *device && i.id == *instance && !i.enabled),
                auth_expired: false,
            }),
            other => Ok(Lifecycle {
                paused: self
                    .inner
                    .storage
                    .state(&other.id())
                    .await?
                    .is_some_and(|s| s.paused_at.is_some()),
                auth_expired: self.library_expired(&other.id()).await?.unwrap_or(false),
            }),
        }
    }

    /// Step 2: whether `source` is usable from `space` (`opensecond-rebac`).
    ///
    /// # Errors
    ///
    /// The database's, or the library's; the gate refuses then.
    pub async fn usable(&self, source: &Source, space: SpaceId) -> Result<bool, String> {
        let bindings = self
            .inner
            .storage
            .bindings()
            .await
            .map_err(|e| e.to_string())?;
        let (tuples, bound) = SpaceAccess::hydrate(&bindings).map_err(|e| e.to_string())?;
        self.inner
            .access
            .usable_from(&tuples, &bound, &source.object(), space)
            .map_err(|e| e.to_string())
    }

    pub(crate) async fn rules_of(
        &self,
        id: &str,
    ) -> Result<Vec<(String, String)>, ConnectionStorageError> {
        Ok(self
            .inner
            .storage
            .policies()
            .await?
            .into_iter()
            .filter(|p| p.connection_id == id)
            .map(|p| (p.action_group, p.rule))
            .collect())
    }
}

/// A connection's state, computed in one place (ADR 0046 Section 3).
/// Whether a connection of `source` comes from a module that hasn't moved onto the libraries.
const fn source_legacy(source: &Source) -> bool {
    source.legacy()
}

fn state_of(entry: &Entry, groups: &[ConnectionGroupView]) -> ConnectionStatus {
    use opensecond_api::connections::GroupPolicy;

    if entry.paused.is_some() {
        return ConnectionStatus::Paused;
    }
    if entry.auth == "expired" || entry.health.as_ref().is_some_and(|h| h.status == "down") {
        return ConnectionStatus::NeedsYou;
    }
    let writes: Vec<&ConnectionGroupView> = groups.iter().filter(|g| g.id != "read").collect();
    if !writes.is_empty() && writes.iter().all(|g| g.policy == GroupPolicy::Never) {
        return ConnectionStatus::ReadOnly;
    }
    if entry.asleep {
        return ConnectionStatus::Asleep;
    }
    ConnectionStatus::Connected
}

fn kind_api(kind: Kind) -> ConnectionKind {
    match kind {
        Kind::App => ConnectionKind::App,
        Kind::Mcp => ConnectionKind::Mcp,
        Kind::Ai => ConnectionKind::Ai,
        Kind::Device => ConnectionKind::Device,
    }
}

fn health_view(health: &ConnectionHealth) -> ConnectionHealthView {
    ConnectionHealthView {
        status: match health.status {
            HealthStatus::Ok => "ok",
            HealthStatus::Warn => "degraded",
            HealthStatus::Down => "down",
            HealthStatus::Off => "unknown",
        }
        .to_owned(),
        last_ok_at: health
            .last_synced_at_utc
            .map(|t| timestamp_to_api(from_secs(t.unix_secs()))),
        consecutive_failures: health.consecutive_failures,
        next_retry_at: health
            .next_retry_at_utc
            .map(|t| timestamp_to_api(from_secs(t.unix_secs()))),
        last_error: health.last_error.clone(),
    }
}

fn down(error: String) -> ConnectionHealthView {
    ConnectionHealthView {
        status: "down".to_owned(),
        last_ok_at: None,
        consecutive_failures: 0,
        next_retry_at: None,
        last_error: Some(error),
    }
}

fn from_secs(secs: i64) -> Timestamp {
    Timestamp::from_second(secs).unwrap_or(Timestamp::UNIX_EPOCH)
}

fn space_view(space: &Space) -> SpaceView {
    SpaceView {
        id: space.id.get(),
        name: space.name.clone(),
        kind: space.kind.as_str().to_owned(),
        personal: space.is_personal(),
        slug: space.slug.clone(),
        description: space.description.clone(),
        accent: space.accent.clone(),
        default_model: space.default_model.clone(),
        home: space.home.map(opensecond_core::RoomId::get),
        created_at: timestamp_to_api(space.created_at),
    }
}

pub(crate) fn nonempty(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_owned)
}

fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    let mut out: String = chars
        .next()
        .map_or_else(String::new, |c| c.to_uppercase().collect());
    out.push_str(chars.as_str());
    if !out.ends_with('.') {
        out.push('.');
    }
    out
}

fn checked_failed(error: &impl std::fmt::Display) -> String {
    format!(
        "connection_check_failed: the connection couldn't be checked ({error}); nothing was done."
    )
}
