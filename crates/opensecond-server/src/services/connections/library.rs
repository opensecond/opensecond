//! The connections the connector library runs, as the service composes them: signing apps in
//! through the auth broker, adding MCP servers through the host, their part of the composite
//! view, their tools behind the gate, and disconnecting them.

use super::host::{ConnectionStorageError, LedgerEntry, StoredConnector};
use opensecond_api::connections::{
    ConnectionEvent, ConnectionFlow, ConnectionHealthView, ConnectionStart, ConnectionView,
    McpAddRequest, McpProbe, McpProbeRequest, OAuthCallbackQuery,
};
use opensecond_core::SpaceId;
use serde_json::Value;

use super::apps::{self, short_name};
use super::auth::{AfterSignIn, AuthError, CLIENT_ID, CLIENT_SECRET, ConnectorConfig};
use super::catalog::Source;
use super::mcp::{self as host, API_KEY, Classified, Found, KeptTool, McpError, env_key};
use super::service::{ConnectionError, ConnectionService, Entry, nonempty};
use opensecond_plugin_sdk::timestamp_to_api;

/// What adding an MCP server came to.
#[derive(Debug)]
pub enum Added {
    /// Connected: the connection as it is now.
    Ready(Box<ConnectionView>),
    /// It signs in first: the flow to finish.
    SignIn(ConnectionFlow),
}

/// The connectors whose connections live in the library's store.
pub const LIBRARY: [&str; 7] = [
    "gmail",
    "imap",
    "google-calendar",
    "google-drive",
    "outlook",
    "slack",
    "mcp",
];

impl From<AuthError> for ConnectionError {
    fn from(error: AuthError) -> Self {
        match error {
            AuthError::NotFound(_) => Self::NotFound,
            AuthError::Invalid(why) => Self::Invalid(why),
            AuthError::Conflict(why) => Self::Conflict(why),
            AuthError::Provider(why) => Self::Upstream(why),
            AuthError::Store(why) => Self::Store(why),
        }
    }
}

impl From<McpError> for ConnectionError {
    fn from(error: McpError) -> Self {
        match error {
            McpError::Invalid(why) => Self::Invalid(why),
            McpError::Unsafe(why) => Self::Refused(why),
            McpError::NeedsOk(why) => Self::NeedsOk(why),
            McpError::Unreachable(why) => Self::Upstream(why),
        }
    }
}

// Save the exact scopes the broker will also use on reauthorization. A copied
// OpenSecond policy must never grant Microsoft permissions on another account.
fn set_app_grant(
    config: &mut ConnectorConfig,
    app: apps::AppSpec,
    start: &ConnectionStart,
    copied_send: bool,
) -> Result<(), ConnectionError> {
    if app != apps::OUTLOOK {
        config.send = start
            .write
            .or(start.send)
            .unwrap_or(copied_send || config.send);
        config.scopes = app.scopes(config.send);
        return Ok(());
    }

    let send = start.send.unwrap_or(false);
    let mut scopes = app.scopes(send);
    if start.read_body.unwrap_or(false) {
        scopes.retain(|scope| scope != "Mail.ReadBasic");
        scopes.push("Mail.Read".to_owned());
    }
    match start.calendar.as_deref().unwrap_or("none") {
        "none" => {}
        "read" => scopes.push("Calendars.Read".to_owned()),
        "write" => scopes.push("Calendars.ReadWrite".to_owned()),
        _ => {
            return Err(ConnectionError::Invalid(
                "Outlook calendar access must be none, read or write.".to_owned(),
            ));
        }
    }
    if start.background_sync.unwrap_or(false) {
        scopes.push("offline_access".to_owned());
    }
    config.send = send;
    config.scopes = scopes;
    Ok(())
}

impl ConnectionService {
    // ── Signing in ──

    fn validate_start_scope(
        &self,
        connector: &str,
        scope: Option<&Value>,
    ) -> Result<(), ConnectionError> {
        let Some(scope) = scope else {
            return Ok(());
        };
        if connector != "google-drive" {
            return Err(ConnectionError::Invalid(format!(
                "{connector} does not accept a folder scope before sign-in.",
            )));
        }
        if let Some(external) = self.external_connectors() {
            external
                .validate_gdrive_scope(scope)
                .map_err(ConnectionError::Invalid)?;
        }
        Ok(())
    }

    /// Starts signing in a new app connection (or another account of one): its flow.
    ///
    /// # Errors
    ///
    /// [`ConnectionError`]: an app the server doesn't sign in, a taken name, an unknown Space,
    /// no OAuth client.
    pub async fn start_app(
        &self,
        start: &ConnectionStart,
    ) -> Result<ConnectionFlow, ConnectionError> {
        let app = apps::app(start.connector.trim()).ok_or_else(|| {
            ConnectionError::Invalid(format!(
                "{} isn't an app signed in here: gmail, google-calendar, google-drive or outlook.",
                start.connector.trim()
            ))
        })?;
        self.validate_start_scope(app.connector, start.scope.as_ref())?;
        let spaces = self.spaces_named(start.spaces.as_ref()).await?;
        let (copied_policies, copied_send) = self
            .resolve_starter_policies(
                app.connector,
                start.starter_rules,
                start.copy_rules_from.as_deref(),
            )
            .await?;
        let name = match start.name.as_deref() {
            Some(raw) => short_name(raw).ok_or_else(|| {
                ConnectionError::Invalid("name is lowercase letters, digits and dashes.".to_owned())
            })?,
            None => self.free_name(app.connector).await?,
        };
        let id = format!("{}:{name}", app.connector);
        let now = self.now();
        let mut stored = self
            .inner
            .storage
            .connector_get(&id)
            .await?
            .unwrap_or_else(|| StoredConnector {
                id: id.clone(),
                connector: app.connector.to_owned(),
                auth: "needs_setup".to_owned(),
                created_at: Some(now),
                ..StoredConnector::default()
            });
        let mut config = ConnectorConfig::of(&stored);
        set_app_grant(&mut config, app, start, copied_send)?;
        if let Some(client) = &start.client {
            let vault = self.inner.broker.vault();
            vault
                .put(&id, CLIENT_ID, client.client_id.trim())
                .await
                .map_err(|e| ConnectionError::Store(e.to_string()))?;
            match client.client_secret.as_deref().map(str::trim) {
                Some(secret) if !secret.is_empty() => vault.put(&id, CLIENT_SECRET, secret).await,
                _ => vault.delete(&id, CLIENT_SECRET).await,
            }
            .map_err(|e| ConnectionError::Store(e.to_string()))?;
            config.own_client = true;
        }
        if let Some(label) = nonempty(start.label.as_deref()) {
            stored.label = Some(label);
        }
        stored.config = config.to_json();
        let provider = self.inner.broker.provider_for(&stored).await?;
        self.inner.storage.connector_put(&stored, now).await?;
        if let Some(scope) = &start.scope {
            let mut state = self.inner.storage.state(&id).await?.unwrap_or_else(|| {
                super::host::StoredConnectionState {
                    connection_id: id.clone(),
                    ..super::host::StoredConnectionState::default()
                }
            });
            state.scope = (!scope.is_null()).then(|| scope.to_string());
            self.inner.storage.put_state(&state, now).await?;
        }
        // The Spaces are bound before the sign-in, so the account is usable from them the
        // moment it is signed in.
        if let Some(spaces) = spaces {
            let source = Source::of(&id).ok_or(ConnectionError::NotFound)?;
            self.inner
                .storage
                .set_bindings(&source.object(), &spaces, now)
                .await?;
        }
        self.apply_starter_rules_and_projects(
            app.connector,
            &id,
            start.starter_rules,
            &copied_policies,
            start.projects.as_deref(),
        )
        .await?;
        Ok(self
            .inner
            .broker
            .start(&stored, provider, AfterSignIn::App)?)
    }

    /// Starts signing the connection `id` in again: only its tokens change.
    ///
    /// # Errors
    ///
    /// [`ConnectionError::Conflict`] for a connection that signs in where it is set up.
    pub async fn reauth(&self, id: &str) -> Result<ConnectionFlow, ConnectionError> {
        let Some(stored) = self.inner.storage.connector_get(id).await? else {
            return Err(if Source::of(id).is_some() {
                ConnectionError::Conflict(format!(
                    "{id} signs in where it is set up (its device, its account or its plugin), \
                     not here."
                ))
            } else {
                ConnectionError::NotFound
            });
        };
        let config = ConnectorConfig::of(&stored);
        let after = if stored.connector == "mcp" {
            if config.oauth.is_none() {
                return Err(ConnectionError::Conflict(format!(
                    "{id} doesn't sign in with OAuth: change its key by adding it again."
                )));
            }
            AfterSignIn::Mcp
        } else if apps::app(&stored.connector).is_some() {
            AfterSignIn::App
        } else if stored.connector == "imap" {
            return Err(ConnectionError::Conflict(format!(
                "{id} uses an app password: update it via POST /api/connections/imap."
            )));
        } else {
            return Err(ConnectionError::Conflict(format!(
                "{id} signs in with a token given on a secret page, not here."
            )));
        };
        let provider = self.inner.broker.provider_for(&stored).await?;
        Ok(self.inner.broker.start(&stored, provider, after)?)
    }

    /// The sign-in flow `id`.
    #[must_use]
    pub fn flow(&self, id: &str) -> Option<ConnectionFlow> {
        self.inner.broker.flow(id)
    }

    /// Finishes the flow the provider's answer names, and what follows it: an app is connected,
    /// an MCP server's tools are listed and classified. The connection's id.
    ///
    /// # Errors
    ///
    /// [`ConnectionError`].
    pub async fn callback(&self, query: &OAuthCallbackQuery) -> Result<String, ConnectionError> {
        let signed = self.inner.broker.callback(query).await?;
        let stored = self
            .inner
            .storage
            .connector_get(&signed.connection)
            .await?
            .ok_or(ConnectionError::NotFound)?;
        match signed.after {
            AfterSignIn::App => {
                self.inner.broker.mark(&stored, "connected", None).await;
                if stored.connector == "google-drive"
                    && let Some(external) = self.external_connectors()
                    && let Ok(Some(mut connected)) =
                        self.inner.storage.connector_get(&stored.id).await
                {
                    let (discovery, _) = external.discover_gdrive(&connected, false).await;
                    if let Some(discovery) = discovery {
                        let mut cfg = ConnectorConfig::of(&connected);
                        cfg.discovery = Some(discovery);
                        connected.config = cfg.to_json();
                        if let Err(error) = self
                            .inner
                            .storage
                            .connector_put(&connected, self.now())
                            .await
                        {
                            tracing::warn!(
                                %error,
                                connection = %stored.id,
                                "failed to cache Google Drive discovery"
                            );
                        }
                    }
                }
            }
            AfterSignIn::Mcp => {
                let config = ConnectorConfig::of(&stored);
                self.inner
                    .host
                    .bind(&stored.id, &config, self.inner.broker.vault())
                    .await?;
                let secrets = self.token_secrets();
                let tools = self.inner.host.tools(&stored.id, &secrets).await?;
                let mut connected = stored.clone();
                keep_tools(&mut connected, &tools);
                self.inner
                    .storage
                    .connector_put(&connected, self.now())
                    .await?;
                self.inner.broker.mark(&connected, "connected", None).await;
            }
        }
        self.changed(&signed.connection).await;
        Ok(signed.connection)
    }

    async fn changed(&self, id: &str) {
        if let Ok(view) = self.get(id).await {
            self.tell(ConnectionEvent {
                id: view.id.clone(),
                connection: Some(view),
                flow: None,
                lifecycle: None,
                routing: None,
            });
        }
        // Signed in (again): what waited on it carries on, its Needs-you item withdrawn.
        if let Err(error) = Box::pin(self.reconcile()).await {
            tracing::warn!(%error, connection = %id, "connections: a sign-in wasn't followed through");
        }
    }

    async fn free_name(&self, connector: &str) -> Result<String, ConnectionStorageError> {
        let taken: Vec<String> = self
            .inner
            .storage
            .connector_list()
            .await?
            .into_iter()
            .map(|c| c.id)
            .collect();
        for n in 1_u32.. {
            let name = if n == 1 {
                "main".to_owned()
            } else {
                format!("main-{n}")
            };
            if !taken.contains(&format!("{connector}:{name}")) {
                return Ok(name);
            }
        }
        Ok("main".to_owned())
    }

    /// The Spaces `wanted` names, each checked; none when none were named.
    pub(crate) async fn spaces_named(
        &self,
        wanted: Option<&Vec<i64>>,
    ) -> Result<Option<Vec<SpaceId>>, ConnectionError> {
        let Some(wanted) = wanted else {
            return Ok(None);
        };
        let all: Vec<SpaceId> = self
            .inner
            .storage
            .spaces_list()
            .await?
            .into_iter()
            .map(|s| s.id)
            .collect();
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

    // ── MCP servers ──

    /// What the MCP server `request` names is and offers; nothing is kept.
    ///
    /// # Errors
    ///
    /// [`ConnectionError`].
    pub async fn probe(&self, request: &McpProbeRequest) -> Result<McpProbe, ConnectionError> {
        let secrets = self.token_secrets();
        Ok(self.inner.host.probe(request, &secrets).await?)
    }

    /// Adds the MCP server `request` names.
    ///
    /// # Errors
    ///
    /// [`ConnectionError`]: an unsafe address, a local command without the owner's OK, a taken
    /// name, an unknown Space, a server that couldn't be reached.
    #[expect(clippy::too_many_lines, reason = "remote and local, step by step")]
    pub async fn add_mcp(&self, request: &McpAddRequest) -> Result<Added, ConnectionError> {
        let (url, command) = host::target(&request.server)?;
        let spaces = self.spaces_named(request.spaces.as_ref()).await?;
        let now = self.now();
        let vault = self.inner.broker.vault();
        let secrets = self.token_secrets();

        let mut config = ConnectorConfig::default();
        let mut found_tools: Option<(opensecond_api::connections::McpServerInfoView, Classified)> =
            None;
        let mut discovery = None;
        if let Some(url) = url {
            let url = self.inner.host.guard_url(url).await?;
            config.url = Some(url.to_string());
            let key = request
                .api_key
                .as_deref()
                .map(str::trim)
                .filter(|k| !k.is_empty());
            // The key goes in under a throwaway id while the server is tried, so a refused one
            // keeps nothing.
            let trial = format!("mcp-trial:{}", self.now().as_nanosecond());
            if let Some(key) = key {
                vault
                    .put(&trial, API_KEY, key)
                    .await
                    .map_err(|e| ConnectionError::Store(e.to_string()))?;
            }
            let trial_secrets = TrialSecrets {
                id: trial.clone(),
                inner: secrets.clone(),
            };
            let found = self
                .inner
                .host
                .find(url.as_str(), key.map(|_| API_KEY), &trial_secrets)
                .await;
            drop(vault.purge(&trial).await);
            match found? {
                Found::Open { info, tools } => {
                    config.auth_mode =
                        Some(if key.is_some() { "api_key" } else { "none" }.to_owned());
                    found_tools = Some((info, tools));
                }
                Found::OAuth(found) => {
                    config.auth_mode = Some("oauth".to_owned());
                    discovery = Some(found);
                }
                Found::ApiKey => {
                    return Err(ConnectionError::Invalid(
                        "This MCP server takes a key: add it again with apiKey.".to_owned(),
                    ));
                }
            }
        } else if let Some(command) = command {
            let line = std::iter::once(command)
                .chain(request.server.args.iter().map(String::as_str))
                .collect::<Vec<_>>()
                .join(" ");
            if request.confirm_install != Some(true) {
                self.ledger_install(&line, "asked", None).await;
                return Err(ConnectionError::NeedsOk(format!(
                    "install_needs_ok: running a local MCP server is an install, so it always \
                     asks: confirm running `{line}` (confirmInstall)."
                )));
            }
            config.command = Some(command.to_owned());
            config.args.clone_from(&request.server.args);
            config.env_keys = request.server.env.keys().cloned().collect();
            config.auth_mode = Some("none".to_owned());
            let probe = self.inner.host.probe(&request.server, &secrets).await?;
            let info = probe.server_info.clone().ok_or_else(|| {
                ConnectionError::Upstream("The local server didn't say who it is.".to_owned())
            })?;
            let tools = Classified {
                hash: String::new(),
                tools: Vec::new(),
            };
            found_tools = Some((info, tools));
        }

        // Its id: the name asked for, else the server's own name, else its host.
        let fallback = found_tools
            .as_ref()
            .map(|(info, _)| info.name.clone())
            .or_else(|| {
                config
                    .url
                    .as_deref()
                    .and_then(|u| url::Url::parse(u).ok())
                    .and_then(|u| u.host_str().map(str::to_owned))
            })
            .unwrap_or_else(|| "server".to_owned());
        let name = request
            .name
            .as_deref()
            .and_then(short_name)
            .or_else(|| short_name(&fallback))
            .unwrap_or_else(|| "server".to_owned());
        let id = format!("mcp:{name}");
        if self.inner.storage.connector_get(&id).await?.is_some() {
            return Err(ConnectionError::Conflict(format!(
                "There is an MCP server {id} already: pick another name."
            )));
        }
        if let Some((info, _)) = &found_tools {
            config.server_name = Some(info.name.clone());
            config.server_version.clone_from(&info.version);
        }
        let mut stored = StoredConnector {
            id: id.clone(),
            connector: "mcp".to_owned(),
            account: config.url.clone().or_else(|| config.command.clone()),
            label: nonempty(request.label.as_deref()).or_else(|| {
                found_tools
                    .as_ref()
                    .map(|(info, _)| info.title.clone().unwrap_or_else(|| info.name.clone()))
            }),
            auth: "needs_setup".to_owned(),
            created_at: Some(now),
            ..StoredConnector::default()
        };
        // Its secrets, under its own id now.
        if let Some(key) = request
            .api_key
            .as_deref()
            .map(str::trim)
            .filter(|k| !k.is_empty())
        {
            vault
                .put(&id, API_KEY, key)
                .await
                .map_err(|e| ConnectionError::Store(e.to_string()))?;
        }
        for (key, value) in &request.server.env {
            vault
                .put(&id, &env_key(key), value)
                .await
                .map_err(|e| ConnectionError::Store(e.to_string()))?;
        }

        let sign_in = if let Some(found) = discovery {
            let (endpoints, client_id, client_secret) = self
                .inner
                .host
                .register(&found, self.inner.broker.redirect())
                .await?;
            config.oauth = Some(endpoints);
            vault
                .put(&id, CLIENT_ID, &client_id)
                .await
                .map_err(|e| ConnectionError::Store(e.to_string()))?;
            if let Some(secret) = client_secret.filter(|s| !s.is_empty()) {
                vault
                    .put(&id, CLIENT_SECRET, &secret)
                    .await
                    .map_err(|e| ConnectionError::Store(e.to_string()))?;
            }
            stored.config = config.to_json();
            self.inner.storage.connector_put(&stored, now).await?;
            let provider = self.inner.broker.provider_for(&stored).await?;
            Some(
                self.inner
                    .broker
                    .start(&stored, provider, AfterSignIn::Mcp)?,
            )
        } else {
            stored.config = config.to_json();
            self.inner.host.bind(&id, &config, vault).await?;
            let tools = self.inner.host.tools(&id, &secrets).await;
            let tools = match tools {
                Ok(tools) => tools,
                Err(error) => {
                    self.inner.host.close(&id).await;
                    drop(vault.purge(&id).await);
                    return Err(error.into());
                }
            };
            keep_tools(&mut stored, &tools);
            "connected".clone_into(&mut stored.auth);
            stored.last_ok_at = Some(now);
            self.inner.storage.connector_put(&stored, now).await?;
            if command.is_some() {
                self.ledger_install(
                    stored.account.as_deref().unwrap_or_default(),
                    "approved",
                    Some(&id),
                )
                .await;
            }
            None
        };
        if let Some(spaces) = spaces {
            let source = Source::Mcp(name);
            self.inner
                .storage
                .set_bindings(&source.object(), &spaces, now)
                .await?;
        }
        if let Some(flow) = sign_in {
            return Ok(Added::SignIn(flow));
        }
        let view = self.get(&id).await?;
        self.tell(ConnectionEvent {
            id: id.clone(),
            connection: Some(view.clone()),
            flow: None,
            lifecycle: None,
            routing: None,
        });
        Ok(Added::Ready(Box::new(view)))
    }

    /// Writes the ledger row of a local server's install: `asked` without the owner's OK,
    /// `approved` with it.
    async fn ledger_install(&self, line: &str, decision: &str, id: Option<&str>) {
        let digest = opensecond_capability::PayloadDigest::sha256_raw(line.as_bytes())
            .as_bytes()
            .to_vec();
        self.append(LedgerEntry {
            at: self.now(),
            connection_id: id.unwrap_or("mcp:install").to_owned(),
            kind: "mcp".to_owned(),
            action_group: "install".to_owned(),
            tool: "stdio".to_owned(),
            space_id: SpaceId::PERSONAL.get().to_string(),
            agent_id: "owner".to_owned(),
            decision: decision.to_owned(),
            as_owner: false,
            payload_digest: Some(digest),
            ..LedgerEntry::default()
        })
        .await;
    }

    /// Binds the MCP connection `stored` when the host doesn't have it yet.
    async fn ensure_bound(&self, stored: &StoredConnector) -> Result<(), String> {
        if self.inner.host.is_bound(&stored.id) {
            return Ok(());
        }
        self.inner
            .host
            .bind(
                &stored.id,
                &ConnectorConfig::of(stored),
                self.inner.broker.vault(),
            )
            .await
            .map_err(|e| e.to_string())
    }

    /// The group of `tool` on the MCP connection `id`, from its server's tool list as it is
    /// now: a changed list (its hash) is classified again and kept before the gate decides.
    ///
    /// # Errors
    ///
    /// Why the tool or its server couldn't be found.
    pub(crate) async fn mcp_group(&self, id: &str, tool: &str) -> Result<&'static str, String> {
        let stored = self
            .inner
            .storage
            .connector_get(id)
            .await
            .map_err(|e| e.to_string())?
            .filter(|s| s.connector == "mcp")
            .ok_or_else(|| format!("There is no MCP server {id} (mcp_tools lists them)."))?;
        self.ensure_bound(&stored).await?;
        let secrets = self.token_secrets();
        let fresh = self
            .inner
            .host
            .tools(id, &secrets)
            .await
            .map_err(|e| e.to_string())?;
        if stored.tools_hash.as_deref() != Some(fresh.hash.as_str()) {
            let mut changed = stored.clone();
            keep_tools(&mut changed, &fresh);
            self.inner
                .storage
                .connector_put(&changed, self.now())
                .await
                .map_err(|e| e.to_string())?;
            self.changed(id).await;
        }
        let group = fresh
            .tools
            .iter()
            .find(|t| t.name == tool)
            .map(|t| t.group.as_str())
            .ok_or_else(|| format!("{id} has no tool {tool} (mcp_tools lists them)."))?;
        Ok(match group {
            "read" => "read",
            "delete" => "delete",
            _ => "change",
        })
    }

    /// Calls `tool` on the MCP connection `id` (the gate admitted it).
    ///
    /// # Errors
    ///
    /// The server's or the transport's words.
    pub(crate) async fn mcp_call(
        &self,
        id: &str,
        tool: &str,
        arguments: Value,
    ) -> Result<Value, String> {
        let stored = self
            .inner
            .storage
            .connector_get(id)
            .await
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("There is no MCP server {id}."))?;
        self.ensure_bound(&stored).await?;
        let secrets = self.token_secrets();
        self.inner
            .host
            .call(id, tool, arguments, &secrets)
            .await
            .map_err(|e| e.message)
    }

    /// The MCP connections usable from `space`, each with its tools as last classified.
    ///
    /// # Errors
    ///
    /// [`ConnectionStorageError`].
    pub(crate) async fn mcp_servers(
        &self,
        space: SpaceId,
    ) -> Result<Vec<(StoredConnector, Vec<KeptTool>)>, ConnectionStorageError> {
        let mut out = Vec::new();
        for stored in self.inner.storage.connector_list().await? {
            if stored.connector != "mcp" {
                continue;
            }
            let Some(source) = Source::of(&stored.id) else {
                continue;
            };
            if !self.usable(&source, space).await.unwrap_or(false) {
                continue;
            }
            let tools = stored
                .tool_groups
                .as_deref()
                .and_then(|t| serde_json::from_str(t).ok())
                .unwrap_or_default();
            out.push((stored, tools));
        }
        Ok(out)
    }

    // ── The composite view ──

    /// The library's connections, as the view's entries.
    pub(crate) async fn library_entries(
        &self,
        kept: &impl Fn(&Source) -> Option<super::host::StoredConnectionState>,
    ) -> Result<Vec<Entry>, ConnectionStorageError> {
        let mut out = Vec::new();
        for stored in self.inner.storage.connector_list().await? {
            let Some(source) = Source::of(&stored.id) else {
                continue;
            };
            let label = stored
                .label
                .clone()
                .or_else(|| stored.account.clone())
                .unwrap_or_else(|| stored.id.clone());
            let state = kept(&source);
            let mut entry =
                Entry::new(source, stored.connector.clone(), label).with_state(state.as_ref());
            entry.account.clone_from(&stored.account);
            entry.auth = match stored.auth.as_str() {
                "connected" => "connected",
                "expired" => "expired",
                _ => "needs_setup",
            };
            if stored.failures > 0 || stored.last_ok_at.is_some() {
                entry.health = Some(ConnectionHealthView {
                    status: if stored.auth == "expired" {
                        "down"
                    } else if stored.failures > 0 {
                        "degraded"
                    } else {
                        "ok"
                    }
                    .to_owned(),
                    last_ok_at: stored.last_ok_at.map(timestamp_to_api),
                    consecutive_failures: stored.failures,
                    next_retry_at: None,
                    last_error: stored.last_error.clone(),
                });
            }
            out.push(entry);
        }
        Ok(out)
    }

    /// Whether the library's connection `id` has to sign in again.
    pub(crate) async fn library_expired(
        &self,
        id: &str,
    ) -> Result<Option<bool>, ConnectionStorageError> {
        Ok(self
            .inner
            .storage
            .connector_get(id)
            .await?
            .map(|s| s.auth == "expired"))
    }

    // ── Disconnecting ──

    /// Disconnects the library's connection `stored`: its tokens revoked at the provider where
    /// it takes that (best effort), its process stopped, its secrets and its record deleted.
    /// The ledger stays.
    pub(crate) async fn disconnect_library(&self, stored: &StoredConnector) {
        let vault = self.inner.broker.vault();
        if self.inner.broker.signed_in(&stored.id).await {
            self.inner.broker.revoke(stored).await;
        } else if stored.connector == "slack"
            && let Ok(Some(token)) = vault
                .get(
                    &stored.id,
                    opensecond_connector_oauth::DEFAULT_OAUTH_ACCESS_TOKEN_KEY,
                )
                .await
        {
            revoke_slack(&self.inner.broker.endpoints().slack_revoke, &token).await;
        }
        if stored.connector == "mcp" {
            self.inner.host.close(&stored.id).await;
        }
        if let Err(error) = vault.purge(&stored.id).await {
            tracing::warn!(%error, connection = %stored.id, "a disconnected connection's secrets weren't all deleted");
        }
        if let Err(error) = self.inner.storage.connector_delete(&stored.id).await {
            tracing::warn!(%error, connection = %stored.id, "a disconnected connection's record wasn't deleted");
        }
    }
}

/// Keeps `tools` (their hash and groups) on `stored`.
fn keep_tools(stored: &mut StoredConnector, tools: &Classified) {
    stored.tools_hash = Some(tools.hash.clone()).filter(|h| !h.is_empty());
    stored.tool_groups = serde_json::to_string(&tools.tools).ok();
}

/// Revokes a Slack token, best effort.
async fn revoke_slack(url: &str, token: &str) {
    let answer = reqwest::Client::new()
        .post(url)
        .bearer_auth(token)
        .timeout(std::time::Duration::from_secs(10))
        .send()
        .await;
    if let Err(error) = answer {
        tracing::info!(%error, "revoking a Slack token");
    }
}

/// The secrets of a server being tried: its key under a throwaway id, read as its own.
#[derive(Clone, Debug)]
struct TrialSecrets {
    id: String,
    inner: super::auth::TokenSecrets,
}

impl opensecond_connector_core::SecretStore for TrialSecrets {
    fn get_secret<'a>(
        &'a self,
        _: &'a opensecond_connector_core::TenantKey,
        key: &'a str,
    ) -> opensecond_connector_core::BoxFuture<
        'a,
        Result<String, opensecond_connector_core::SecretError>,
    > {
        Box::pin(async move {
            let tenant = opensecond_connector_core::TenantKey::owner(self.id.clone());
            self.inner.get_secret(&tenant, key).await
        })
    }

    fn put_secret<'a>(
        &'a self,
        _: &'a opensecond_connector_core::TenantKey,
        _: &'a str,
        _: &'a str,
    ) -> opensecond_connector_core::BoxFuture<'a, Result<(), opensecond_connector_core::SecretError>>
    {
        Box::pin(std::future::ready(Ok(())))
    }

    fn delete_secret<'a>(
        &'a self,
        _: &'a opensecond_connector_core::TenantKey,
        _: &'a str,
    ) -> opensecond_connector_core::BoxFuture<'a, Result<(), opensecond_connector_core::SecretError>>
    {
        Box::pin(std::future::ready(Ok(())))
    }
}

impl ConnectionService {
    /// Records an outbound send executed by the messaging plugin in the action ledger.
    pub async fn record_send_ledger(
        &self,
        connection: &str,
        tool: &str,
        standing: bool,
        task: Option<i64>,
        error: Option<&str>,
    ) {
        let Some(source) = Source::of(connection) else {
            return;
        };
        // An OK of this exact message is `approved`; a standing OK lets it through
        // without one (`allowed`, `standing_ok`): the strip counts those apart.
        self.append(LedgerEntry {
            at: self.now(),
            connection_id: source.id(),
            kind: source.kind().as_str().to_owned(),
            action_group: "send".to_owned(),
            tool: tool.to_owned(),
            space_id: SpaceId::PERSONAL.get().to_string(),
            task_id: task.map(|t| opensecond_core::task::TaskId::new(t).key()),
            agent_id: "assistant".to_owned(),
            decision: if standing { "allowed" } else { "approved" }.to_owned(),
            standing_ok: standing,
            as_owner: true,
            outcome: Some(if error.is_some() { "error" } else { "ok" }.to_owned()),
            error: error.map(str::to_owned),
            ..LedgerEntry::default()
        })
        .await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn outlook_does_not_inherit_elevated_permissions() {
        let mut config = ConnectorConfig {
            send: true,
            scopes: vec!["Calendars.ReadWrite".to_owned()],
            ..Default::default()
        };
        let start: ConnectionStart =
            serde_json::from_value(json!({"connector": "outlook", "write": true})).unwrap();
        set_app_grant(&mut config, apps::OUTLOOK, &start, true).unwrap();
        assert!(!config.send);
        assert_eq!(config.scopes, ["User.Read", "Mail.ReadBasic"]);
    }

    #[test]
    fn outlook_stores_only_the_permissions_requested_for_reauthorization() {
        let mut config = ConnectorConfig::default();
        for (options, additional) in [
            (json!({"calendar":"none"}), vec![]),
            (json!({"calendar":"read"}), vec!["Calendars.Read"]),
            (json!({"calendar":"write"}), vec!["Calendars.ReadWrite"]),
            (json!({"backgroundSync":true}), vec!["offline_access"]),
            (json!({"send":true}), vec!["Mail.Send"]),
        ] {
            let mut request = options;
            request["connector"] = json!("outlook");
            let start = serde_json::from_value(request).unwrap();
            set_app_grant(&mut config, apps::OUTLOOK, &start, false).unwrap();
            let stored = StoredConnector {
                config: config.to_json(),
                ..Default::default()
            };
            let mut expected = vec!["User.Read", "Mail.ReadBasic"];
            expected.extend(additional);
            assert_eq!(ConnectorConfig::of(&stored).scopes, expected);
        }
        let start = serde_json::from_value(json!({
            "connector":"outlook", "readBody":true, "calendar":"read"
        }))
        .unwrap();
        set_app_grant(&mut config, apps::OUTLOOK, &start, false).unwrap();
        assert_eq!(config.scopes, ["User.Read", "Mail.Read", "Calendars.Read"]);
        let invalid = ConnectionStart {
            calendar: Some("full".to_owned()),
            ..start
        };
        assert!(set_app_grant(&mut config, apps::OUTLOOK, &invalid, false).is_err());
    }
}
