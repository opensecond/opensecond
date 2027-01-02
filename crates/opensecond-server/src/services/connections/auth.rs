//! The auth broker (ADR 0046 Section 3): every sign-in of an app or an MCP server is a flow
//! here, its tokens go into the vault, and every access token a connector uses comes from here.
//!
//! - A flow starts on `POST /api/connections/oauth/start` (a new app connection),
//!   `POST /api/connections/{id}/reauth` (signing in again) or `POST /api/connections/mcp` (an
//!   MCP server that signs in with OAuth). Each gets a one-time `state` and a PKCE `S256`
//!   verifier; an MCP server's carries its resource indicator (RFC 8707) too.
//! - The provider sends the owner's browser back to `GET /api/connections/oauth/callback`;
//!   the code is exchanged by `opensecond-connector-oauth`'s `OAuthManager`, whose store and
//!   cipher are the vault ([`ConnectionVault`]).
//! - Each change of a flow is a `connection.flow` event; a flow waits ten minutes at most.
//! - [`AuthBroker::access_token`] hands a fresh access token to the connector that runs the
//!   connection (refreshing it under the library's lock); a refresh the provider refuses marks
//!   the connection's sign-in expired.
//!
//! Signing in again replaces only the tokens: the connection's record, its Spaces and its
//! policies stay.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use super::host::{ConnectionStorage, StoredConnector};
use jiff::{SignedDuration, Timestamp};
use opensecond_api::connections::{
    ConnectionDiscovery, ConnectionEvent, ConnectionFlow, FlowState, OAuthCallbackQuery,
};
use opensecond_connector_core::{BoxFuture, SecretError, SecretStore, TenantKey};
use opensecond_connector_oauth::{
    DEFAULT_OAUTH_ACCESS_TOKEN_KEY, OAuthError, OAuthManager, OAuthProviderConfig, PkceChallenge,
    generate_state_token,
};
use opensecond_core::{Clock, RandomSource};
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;

use super::apps::{self, Endpoints};
use super::vault::{ConnectionVault, OAUTH_RECORD};
use opensecond_plugin_sdk::secrets::Secrets;
use opensecond_plugin_sdk::timestamp_to_api;

// A desktop release may carry a publisher's public application ID. Never
// embed a secret or send a desktop authorization code to a remote Home.
fn outlook_desktop_client(redirect: &str, id: &str) -> Option<(String, String)> {
    let url = url::Url::parse(redirect).ok()?;
    let id = id.trim();
    (!id.is_empty()
        && matches!(url.scheme(), "http" | "https")
        && matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]")))
    .then(|| (id.to_owned(), String::new()))
}

/// How long a sign-in flow waits for the owner.
const FLOW_FOR: SignedDuration = SignedDuration::from_mins(10);
/// Flows kept after they end, for `GET /api/connections/flows/{flowId}`.
const ENDED_KEPT: usize = 32;
/// The vault key of a connection's own OAuth client id (the owner's, or a registered one).
pub const CLIENT_ID: &str = "oauth-client-id";
/// The vault key of a connection's own OAuth client secret.
pub const CLIENT_SECRET: &str = "oauth-client-secret";

/// Why a sign-in couldn't start or finish.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum AuthError {
    /// No such connection or flow.
    #[error("{0}")]
    NotFound(String),
    /// What was asked doesn't work (no OAuth client, an app this server doesn't sign in).
    #[error("{0}")]
    Invalid(String),
    /// It signs in where it is set up, not through the broker.
    #[error("{0}")]
    Conflict(String),
    /// The provider refused, or couldn't be reached.
    #[error("{0}")]
    Provider(String),
    /// The vault or the database failed.
    #[error("{0}")]
    Store(String),
}

/// What a connection keeps that isn't secret: how it signs in and, for an MCP server, how it
/// is reached. Stored as `connector_connections.config`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectorConfig {
    /// The scopes its sign-in asks for.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scopes: Vec<String>,
    /// Sending was requested too.
    #[serde(default)]
    pub send: bool,
    /// It signs in with the owner's own OAuth client (in the vault), not the server's.
    #[serde(default)]
    pub own_client: bool,
    /// An MCP server's authorization server, as discovered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oauth: Option<OAuthEndpoints>,
    /// An MCP server's endpoint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// An MCP server's local command.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// Its arguments.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    /// The names of its environment variables (their values are in the vault).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub env_keys: Vec<String>,
    /// How an MCP server signs in: `oauth`, `api_key` or `none`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_mode: Option<String>,
    /// An MCP server's name and version, from `initialize`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_name: Option<String>,
    /// Its version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_version: Option<String>,
    /// Non-secret IMAP/SMTP mailbox configuration (app password lives strictly in the vault).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imap: Option<ImapStoredConfig>,
    /// Last discovery snapshot kept for offline fallback.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discovery: Option<ConnectionDiscovery>,
}

/// Non-secret configuration for an `IMAP`/`SMTP` mailbox (`imap:<account>`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImapStoredConfig {
    /// Provider preset (`gmail`, `icloud`, `fastmail`, or `custom`).
    pub preset: String,
    /// `IMAP` server endpoint (TLS-only).
    pub imap: opensecond_connector_imap::ServerEndpoint,
    /// Optional `SMTP` submission endpoint (TLS-only; `None` disables sending).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smtp: Option<opensecond_connector_imap::ServerEndpoint>,
    /// Login username.
    pub username: String,
    /// Optional sender address (`From:`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_address: Option<String>,
    /// Optional sender display name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    /// Drafts folder name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drafts_folder: Option<String>,
}

impl ConnectorConfig {
    /// `stored`'s configuration (an unreadable one reads as empty).
    #[must_use]
    pub fn of(stored: &StoredConnector) -> Self {
        serde_json::from_str(&stored.config).unwrap_or_default()
    }

    /// As it is stored.
    #[must_use]
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "{}".to_owned())
    }
}

/// An MCP server's authorization server endpoints (RFC 8414), and the resource it signs in
/// for (RFC 8707).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OAuthEndpoints {
    /// The consent page.
    pub authorize: String,
    /// The token endpoint.
    pub token: String,
    /// The revocation endpoint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revoke: Option<String>,
    /// The resource indicator.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource: Option<String>,
    /// The scopes it asks for.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scopes: Vec<String>,
}

/// What the connection does once a flow completes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AfterSignIn {
    /// An app: it is connected.
    App,
    /// An MCP server: its tools are listed and classified.
    Mcp,
}

#[derive(Clone, Debug)]
struct Flow {
    view: ConnectionFlow,
    state: String,
    verifier: String,
    provider: OAuthProviderConfig,
    after: AfterSignIn,
    expires: Timestamp,
    /// A callback took it: its code is being exchanged. A state works once.
    claimed: bool,
}

/// What a completed callback signed in.
#[derive(Clone, Debug)]
pub struct SignedIn {
    /// The connection.
    pub connection: String,
    /// What follows.
    pub after: AfterSignIn,
    /// The flow, completed.
    pub flow: ConnectionFlow,
}

/// The auth broker. Cheap to clone.
#[derive(Clone, Debug)]
pub struct AuthBroker {
    inner: Arc<Inner>,
}

#[derive(Debug)]
struct Inner {
    vault: ConnectionVault,
    store: Arc<dyn ConnectionStorage>,
    secrets: Secrets,
    endpoints: Endpoints,
    redirect: String,
    google_redirect: String,
    clock: Arc<dyn Clock>,
    random: Arc<dyn RandomSource>,
    flows: Mutex<BTreeMap<String, Flow>>,
    events: broadcast::Sender<ConnectionEvent>,
    /// Wakes the lifecycle watcher when a connection's sign-in state changes.
    nudge: Arc<tokio::sync::Notify>,
}

impl AuthBroker {
    /// The broker: tokens in `vault`, the server's own OAuth clients in `secrets`, coming back to
    /// `redirect` (and, for the server's own Google client, to `google_redirect`: the address
    /// that client was always registered with).
    #[must_use]
    #[expect(
        clippy::too_many_arguments,
        reason = "each part wired once, in one place"
    )]
    pub fn new(
        vault: ConnectionVault,
        secrets: Secrets,
        endpoints: Endpoints,
        redirect: String,
        google_redirect: String,
        clock: Arc<dyn Clock>,
        random: Arc<dyn RandomSource>,
        events: broadcast::Sender<ConnectionEvent>,
        nudge: Arc<tokio::sync::Notify>,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                store: vault.store().clone(),
                vault,
                secrets,
                endpoints,
                redirect,
                google_redirect,
                clock,
                random,
                flows: Mutex::new(BTreeMap::new()),
                events,
                nudge,
            }),
        }
    }

    /// The vault.
    #[must_use]
    pub fn vault(&self) -> &ConnectionVault {
        &self.inner.vault
    }

    /// The providers' endpoints.
    #[must_use]
    pub fn endpoints(&self) -> &Endpoints {
        &self.inner.endpoints
    }

    /// Where the providers send the owner back.
    #[must_use]
    pub fn redirect(&self) -> &str {
        &self.inner.redirect
    }

    fn now(&self) -> Timestamp {
        self.inner.clock.now()
    }

    fn flows(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, Flow>> {
        self.inner
            .flows
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// The server's own OAuth client for `provider`, from the secrets directory.
    pub async fn server_client(&self, provider: apps::Provider) -> Option<(String, String)> {
        let (id, secret) = provider.client_secrets();
        let id = self.inner.secrets.read(id).await;
        let secret = self.inner.secrets.read(secret).await;
        if !id.is_empty() {
            return Some((id, secret));
        }
        if provider != apps::Provider::Microsoft {
            return None;
        }
        let public_id = std::env::var("OPENSECOND_MICROSOFT_CLIENT_ID")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| option_env!("OPENSECOND_MICROSOFT_CLIENT_ID").map(String::from))?;
        outlook_desktop_client(&self.inner.redirect, &public_id)
    }

    /// The OAuth provider `stored` signs in with: its app's, with the owner's own client or the
    /// server's; or an MCP server's discovered authorization server, with its registered client.
    ///
    /// # Errors
    ///
    /// [`AuthError::Invalid`] when there is no client to sign in with.
    pub async fn provider_for(
        &self,
        stored: &StoredConnector,
    ) -> Result<OAuthProviderConfig, AuthError> {
        let config = ConnectorConfig::of(stored);
        let own = |key: &'static str| async move {
            self.inner
                .vault
                .get(&stored.id, key)
                .await
                .map_err(|e| AuthError::Store(e.to_string()))
        };
        if let Some(oauth) = &config.oauth {
            let client_id = own(CLIENT_ID).await?.ok_or_else(|| {
                AuthError::Invalid(format!("{} has no registered OAuth client.", stored.id))
            })?;
            let mut provider = OAuthProviderConfig::new(
                &stored.id,
                &oauth.authorize,
                &oauth.token,
                client_id,
                &self.inner.redirect,
            )
            .with_default_scopes(oauth.scopes.clone());
            provider.revoke_url.clone_from(&oauth.revoke);
            if let Some(resource) = &oauth.resource {
                provider = provider.with_extra_auth_param("resource", resource);
            }
            if let Some(secret) = own(CLIENT_SECRET).await?.filter(|s| !s.is_empty()) {
                provider = provider.with_client_secret(secret);
            }
            return Ok(provider);
        }
        let app = apps::app(&stored.connector).ok_or_else(|| {
            AuthError::Conflict(format!(
                "{} signs in where it is set up, not here.",
                stored.id
            ))
        })?;
        let (client_id, client_secret) = if config.own_client {
            let id = own(CLIENT_ID).await?.ok_or_else(|| {
                AuthError::Invalid(format!("{}'s own OAuth client is missing.", stored.id))
            })?;
            (id, own(CLIENT_SECRET).await?)
        } else {
            let (id, secret) = self.server_client(app.provider).await.ok_or_else(|| {
                if app.provider == apps::Provider::Microsoft {
                    return AuthError::Invalid(
                        "Microsoft sign-in is unavailable on this Home. Ask the Home operator to configure the Microsoft app ID, or use your own OAuth client under advanced settings.".into(),
                    );
                }
                AuthError::Invalid(format!(
                    "There is no OAuth client for {} on this server: bring your own (client) or \
                     set up the server's.",
                    app.title
                ))
            })?;
            (id, Some(secret))
        };
        let scopes = if config.scopes.is_empty() {
            app.scopes(config.send)
        } else {
            config.scopes.clone()
        };
        let redirect = if !config.own_client && app.provider == apps::Provider::Google {
            &self.inner.google_redirect
        } else {
            &self.inner.redirect
        };
        Ok(app.provider_config(
            &self.inner.endpoints,
            &stored.id,
            &client_id,
            client_secret.as_deref(),
            redirect,
            &scopes,
        ))
    }

    fn manager(
        &self,
        provider: OAuthProviderConfig,
    ) -> Result<OAuthManager<ConnectionVault, ConnectionVault>, AuthError> {
        let vault = Arc::new(self.inner.vault.clone());
        let mut manager = OAuthManager::new(Arc::clone(&vault), vault, "opensecond-server")
            .map_err(|e| AuthError::Provider(e.to_string()))?
            .with_clock(Arc::new(LibraryClock(Arc::clone(&self.inner.clock))));
        manager
            .register_provider(provider)
            .map_err(|e| AuthError::Invalid(e.to_string()))?;
        Ok(manager)
    }

    /// Starts a sign-in for `stored` with `provider`; its flow, `pending`.
    ///
    /// # Errors
    ///
    /// [`AuthError`].
    pub fn start(
        &self,
        stored: &StoredConnector,
        provider: OAuthProviderConfig,
        after: AfterSignIn,
    ) -> Result<ConnectionFlow, AuthError> {
        let pkce = PkceChallenge::generate();
        let state = generate_state_token();
        let manager = self.manager(provider.clone())?;
        let authorize_url = manager
            .authorization_url(&stored.id, &state, Some(&pkce), None)
            .map_err(|e| AuthError::Invalid(e.to_string()))?;
        let now = self.now();
        let expires = now + FLOW_FOR;
        let view = ConnectionFlow {
            flow_id: self.flow_id(),
            connection_id: stored.id.clone(),
            authorize_url,
            state: FlowState::Pending,
            error: None,
            started_at: timestamp_to_api(now),
            expires_at: timestamp_to_api(expires),
        };
        let mut flows = self.flows();
        // One pending flow per connection: a new one replaces it.
        let replaced: Vec<String> = flows
            .iter()
            .filter(|(_, f)| {
                f.view.connection_id == stored.id && f.view.state == FlowState::Pending
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in replaced {
            if let Some(flow) = flows.get_mut(&id) {
                flow.view.state = FlowState::Expired;
            }
        }
        flows.insert(
            view.flow_id.clone(),
            Flow {
                view: view.clone(),
                state,
                verifier: pkce.code_verifier.clone(),
                provider,
                after,
                expires,
                claimed: false,
            },
        );
        prune(&mut flows);
        drop(flows);
        self.tell(&view);
        Ok(view)
    }

    fn flow_id(&self) -> String {
        let mut bytes = [0_u8; 12];
        if self.inner.random.fill(&mut bytes).is_err() {
            return format!("flow-{}", self.now().as_nanosecond());
        }
        format!("flow-{}", super::vault::hex(&bytes))
    }

    fn tell(&self, flow: &ConnectionFlow) {
        drop(self.inner.events.send(ConnectionEvent {
            id: flow.connection_id.clone(),
            connection: None,
            flow: Some(flow.clone()),
            lifecycle: None,
            routing: None,
        }));
    }

    /// The flow `id`, as it is now.
    #[must_use]
    pub fn flow(&self, id: &str) -> Option<ConnectionFlow> {
        let now = self.now();
        let mut flows = self.flows();
        let flow = flows.get_mut(id)?;
        if flow.view.state == FlowState::Pending && flow.expires <= now {
            flow.view.state = FlowState::Expired;
            let view = flow.view.clone();
            drop(flows);
            self.tell(&view);
            return Some(view);
        }
        Some(flow.view.clone())
    }

    /// Finishes the flow the provider's answer names: the code exchanged and the tokens sealed
    /// in the vault.
    ///
    /// # Errors
    ///
    /// [`AuthError::NotFound`] for a state no flow has (or one that ended), else what the
    /// provider or the exchange said; the flow is `failed` then.
    pub async fn callback(&self, query: &OAuthCallbackQuery) -> Result<SignedIn, AuthError> {
        let state = query.state.as_deref().unwrap_or_default();
        let now = self.now();
        // Claimed under the lock: of two callbacks with one state, only one goes on.
        let found = {
            let mut flows = self.flows();
            flows
                .values_mut()
                .find(|f| !state.is_empty() && f.state == state)
                .map(|f| {
                    let first = !f.claimed && f.view.state == FlowState::Pending;
                    f.claimed = true;
                    (f.clone(), first)
                })
        };
        let Some((flow, first)) = found else {
            return Err(AuthError::NotFound(
                "This sign-in link isn't one this server started, or it was used already."
                    .to_owned(),
            ));
        };
        if !first {
            return Err(AuthError::NotFound(
                "This sign-in was used already, or it ended. Start it again in Connections."
                    .to_owned(),
            ));
        }
        if flow.expires <= now {
            self.end(&flow.view.flow_id, FlowState::Expired, None);
            return Err(AuthError::Invalid(
                "This sign-in waited too long. Start it again in Connections.".to_owned(),
            ));
        }
        if let Some(error) = query.error.as_deref().filter(|e| !e.is_empty()) {
            let words = query
                .error_description
                .as_deref()
                .map_or_else(|| error.to_owned(), |d| format!("{error}: {d}"));
            self.end(&flow.view.flow_id, FlowState::Failed, Some(words.clone()));
            return Err(AuthError::Invalid(format!(
                "The sign-in was refused ({words}): nothing was saved."
            )));
        }
        let Some(code) = query.code.as_deref().filter(|c| !c.is_empty()) else {
            self.end(
                &flow.view.flow_id,
                FlowState::Failed,
                Some("no code".to_owned()),
            );
            return Err(AuthError::Provider(
                "The provider sent no code back.".to_owned(),
            ));
        };
        let tenant = TenantKey::owner(flow.view.connection_id.clone());
        let exchanged = match self.manager(flow.provider.clone()) {
            Ok(manager) => manager
                .exchange_code(
                    &tenant,
                    &flow.view.connection_id,
                    code,
                    Some(&flow.verifier),
                )
                .await
                .map_err(|e| AuthError::Provider(e.to_string())),
            Err(error) => Err(error),
        };
        if let Err(error) = exchanged {
            self.end(
                &flow.view.flow_id,
                FlowState::Failed,
                Some(error.to_string()),
            );
            return Err(error);
        }
        let view = self
            .end(&flow.view.flow_id, FlowState::Completed, None)
            .unwrap_or(flow.view);
        Ok(SignedIn {
            connection: view.connection_id.clone(),
            after: flow.after,
            flow: view,
        })
    }

    fn end(&self, id: &str, state: FlowState, error: Option<String>) -> Option<ConnectionFlow> {
        let mut flows = self.flows();
        let flow = flows.get_mut(id)?;
        flow.view.state = state;
        flow.view.error = error;
        let view = flow.view.clone();
        drop(flows);
        self.tell(&view);
        Some(view)
    }

    /// A fresh access token for the connection `id`, refreshed when it is about to expire. A
    /// refresh the provider refuses marks the sign-in expired.
    ///
    /// # Errors
    ///
    /// [`AuthError`]: no such connection, not signed in, or the provider refused.
    pub async fn access_token(&self, id: &str) -> Result<String, AuthError> {
        let stored = self
            .inner
            .store
            .connector_get(id)
            .await
            .map_err(|e| AuthError::Store(e.to_string()))?
            .ok_or_else(|| AuthError::NotFound(format!("No connection {id}.")))?;
        let provider = self.provider_for(&stored).await?;
        let manager = self.manager(provider)?;
        match manager.get_fresh_token(&TenantKey::owner(id)).await {
            Ok(token) => Ok(token.access_token.clone()),
            Err(error @ (OAuthError::ReauthRequired(_) | OAuthError::NotFound(_))) => {
                self.mark(&stored, "expired", Some(error.to_string())).await;
                Err(AuthError::Provider(format!(
                    "{id}'s sign-in expired: the owner signs in again in Connections."
                )))
            }
            Err(error) => Err(AuthError::Provider(error.to_string())),
        }
    }

    /// Notes `stored`'s sign-in as `auth` (`connected`, `expired`).
    pub async fn mark(&self, stored: &StoredConnector, auth: &str, error: Option<String>) {
        let mut changed = stored.clone();
        auth.clone_into(&mut changed.auth);
        if auth == "connected" {
            changed.failures = 0;
            changed.last_error = None;
            changed.last_ok_at = Some(self.now());
        } else {
            changed.failures = changed.failures.saturating_add(1);
            changed.last_error = error;
        }
        if let Err(error) = self.inner.store.connector_put(&changed, self.now()).await {
            tracing::warn!(%error, connection = %stored.id, "a connection's sign-in state wasn't kept");
        } else if stored.auth != changed.auth {
            // Expired or back: the lifecycle follows at once.
            self.inner.nudge.notify_one();
        }
    }

    /// Whether the connection `id` has an OAuth record in the vault.
    pub async fn signed_in(&self, id: &str) -> bool {
        self.inner
            .vault
            .get(id, OAUTH_RECORD)
            .await
            .is_ok_and(|r| r.is_some())
    }

    /// Revokes `stored`'s tokens at the provider where it takes that (best effort: a provider
    /// that can't be reached doesn't keep the connection), and deletes them from the vault.
    pub async fn revoke(&self, stored: &StoredConnector) {
        if let Ok(provider) = self.provider_for(stored).await
            && let Ok(manager) = self.manager(provider)
            && let Err(error) = manager.revoke(&TenantKey::owner(stored.id.clone())).await
        {
            tracing::info!(%error, connection = %stored.id, "revoking a connection's tokens at its provider");
        }
    }
}

fn prune(flows: &mut BTreeMap<String, Flow>) {
    let ended: Vec<String> = flows
        .iter()
        .filter(|(_, f)| f.view.state != FlowState::Pending)
        .map(|(id, _)| id.clone())
        .collect();
    let excess = ended.len().saturating_sub(ENDED_KEPT);
    for id in ended.into_iter().take(excess) {
        flows.remove(&id);
    }
}

/// The server's clock, as the OAuth library reads time.
#[derive(Debug)]
struct LibraryClock(Arc<dyn Clock>);

impl opensecond_connector_oauth::OAuthClock for LibraryClock {
    fn now(&self) -> opensecond_connector_core::Timestamp {
        opensecond_connector_core::Timestamp::from_unix_secs(self.0.now().as_second())
    }
}

/// The secrets the library's connectors read: an access token is always a fresh one from the
/// broker; anything else (an API key, a signing secret) is the vault's.
#[derive(Clone, Debug)]
pub struct TokenSecrets {
    broker: AuthBroker,
}

impl TokenSecrets {
    /// Over `broker`.
    #[must_use]
    pub const fn new(broker: AuthBroker) -> Self {
        Self { broker }
    }
}

impl SecretStore for TokenSecrets {
    fn get_secret<'a>(
        &'a self,
        tenant: &'a TenantKey,
        key: &'a str,
    ) -> BoxFuture<'a, Result<String, SecretError>> {
        Box::pin(async move {
            if key == DEFAULT_OAUTH_ACCESS_TOKEN_KEY
                && self.broker.signed_in(&tenant.connection_id).await
            {
                return self
                    .broker
                    .access_token(&tenant.connection_id)
                    .await
                    .map_err(|e| SecretError::Backend(e.to_string()));
            }
            self.broker.vault().get_secret(tenant, key).await
        })
    }

    fn put_secret<'a>(
        &'a self,
        tenant: &'a TenantKey,
        key: &'a str,
        value: &'a str,
    ) -> BoxFuture<'a, Result<(), SecretError>> {
        self.broker.vault().put_secret(tenant, key, value)
    }

    fn delete_secret<'a>(
        &'a self,
        tenant: &'a TenantKey,
        key: &'a str,
    ) -> BoxFuture<'a, Result<(), SecretError>> {
        self.broker.vault().delete_secret(tenant, key)
    }
}

#[cfg(test)]
mod tests {
    use super::outlook_desktop_client;

    #[test]
    fn outlook_public_client_is_secretless_and_local_only() {
        let local = "http://127.0.0.1:18990/api/connections/oauth/callback";
        assert_eq!(
            outlook_desktop_client(local, " desktop-id "),
            Some(("desktop-id".into(), String::new()))
        );
        assert!(outlook_desktop_client(local, "").is_none());
        assert!(outlook_desktop_client("https://localhost.example.org", "id").is_none());
        assert!(outlook_desktop_client("http://localhost@remote.test", "id").is_none());
    }
}
