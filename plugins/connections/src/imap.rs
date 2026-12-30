//! App-password `IMAP` / `SMTP` mailboxes (`imap:<account>`): preset and custom TLS setup,
//! vault-sealed passwords, upstream folder discovery, folder `scope` checks, and gated read,
//! search, draft, and send actions.

use std::fmt;

use jiff::Timestamp;
use opensecond_api::connections::{
    ConnectionDiscovery, ConnectionView, ImapConnectRequest, ImapEndpointInput, ImapTlsMode,
};
use opensecond_connector_core::{
    ActionConnector as _, ActionRequest, BoxFuture, DiscoveryConnector as _, IngestConnector as _,
    RetryDirective, SecretError, SecretStore, TenantKey,
};
use opensecond_connector_imap::{
    ACTION_CREATE_DRAFT, ACTION_SEARCH_MAIL, ACTION_SEND_EMAIL, DEFAULT_PASSWORD_SECRET_KEY,
    ImapConfig, ImapConnector, ImapConnectorConfig, ImapPreset, ServerEndpoint, TlsMode,
};
use opensecond_core::SpaceId;
use serde_json::{Value, json};

use crate::port::{
    ConnectionsCorePort, ImapStoredConfig, PortError, PortStoredConnectionState,
    PortStoredConnector, config_discovery, config_imap, discovery_to_api, short_name,
    update_imap_config,
};

fn nonempty(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// A throwaway in-memory password store used only to verify credentials before sealing anything.
struct ProbePasswordStore {
    password: String,
}

impl fmt::Debug for ProbePasswordStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProbePasswordStore")
            .field("password", &"[REDACTED]")
            .finish()
    }
}

impl SecretStore for ProbePasswordStore {
    fn get_secret<'a>(
        &'a self,
        _tenant: &'a TenantKey,
        key: &'a str,
    ) -> BoxFuture<'a, Result<String, SecretError>> {
        let key = key.to_owned();
        let password = self.password.clone();
        Box::pin(async move {
            if key == DEFAULT_PASSWORD_SECRET_KEY {
                Ok(password)
            } else {
                Err(SecretError::NotFound {
                    tenant: TenantKey::owner("probe"),
                    key,
                })
            }
        })
    }

    fn put_secret<'a>(
        &'a self,
        _tenant: &'a TenantKey,
        _key: &'a str,
        _value: &'a str,
    ) -> BoxFuture<'a, Result<(), SecretError>> {
        Box::pin(std::future::ready(Ok(())))
    }

    fn delete_secret<'a>(
        &'a self,
        _tenant: &'a TenantKey,
        _key: &'a str,
    ) -> BoxFuture<'a, Result<(), SecretError>> {
        Box::pin(std::future::ready(Ok(())))
    }
}

fn parse_preset(raw: &str) -> Result<ImapPreset, PortError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "gmail" => Ok(ImapPreset::Gmail),
        "icloud" => Ok(ImapPreset::ICloud),
        "fastmail" => Ok(ImapPreset::Fastmail),
        "custom" => Ok(ImapPreset::Custom),
        other => Err(PortError::Invalid(format!(
            "Unsupported IMAP preset `{other}` (use gmail, icloud, fastmail, or custom)."
        ))),
    }
}

fn to_endpoint(input: &ImapEndpointInput) -> ServerEndpoint {
    let tls = match input.tls {
        ImapTlsMode::Implicit => TlsMode::Implicit,
        ImapTlsMode::StartTls => TlsMode::StartTls,
    };
    ServerEndpoint::new(input.host.trim(), input.port, tls)
}

/// Validates an IMAP mailbox folder `scope` JSON value.
///
/// # Errors
///
/// [`PortError::Invalid`] if the scope shape or entries are invalid.
pub fn validate_imap_scope(scope: &Value) -> Result<(), PortError> {
    let mut cfg = ImapConfig::preset(ImapPreset::Fastmail, "scope-check@example.com");
    cfg.apply_scope(scope)
        .map_err(|err| PortError::Invalid(err.to_string()))
}

fn build_imap_config(request: &ImapConnectRequest) -> Result<ImapConfig, PortError> {
    let preset = parse_preset(&request.preset)?;
    let username = request.username.trim();
    if username.is_empty() {
        return Err(PortError::Invalid("username must not be empty.".to_owned()));
    }
    if request.app_password.trim().is_empty() {
        return Err(PortError::Invalid(
            "appPassword must not be empty.".to_owned(),
        ));
    }

    let mut cfg = match preset {
        ImapPreset::Custom => {
            let imap = request.imap.as_ref().ok_or_else(|| {
                PortError::Invalid(
                    "custom IMAP preset requires an imap endpoint (host, port, tls).".to_owned(),
                )
            })?;
            let smtp = match request.enable_smtp {
                Some(false) => None,
                _ => request.smtp.as_ref().map(to_endpoint),
            };
            ImapConfig::custom(username, to_endpoint(imap), smtp)
        }
        known => {
            let mut base = ImapConfig::preset(known, username);
            if let Some(imap) = &request.imap {
                base = base.with_imap_endpoint(to_endpoint(imap));
            }
            match request.enable_smtp {
                Some(false) => base.smtp = None,
                _ => {
                    if let Some(smtp) = &request.smtp {
                        base = base.with_smtp_endpoint(to_endpoint(smtp));
                    }
                }
            }
            base
        }
    };

    if let Some(from) = nonempty(request.from_address.as_deref()) {
        cfg = cfg.with_from_address(from);
    }
    if let Some(display) = nonempty(request.display_name.as_deref()) {
        cfg = cfg.with_display_name(display);
    }
    if let Some(drafts) = nonempty(request.drafts_folder.as_deref()) {
        cfg = cfg.with_drafts_folder(drafts);
    }
    if let Some(scope) = &request.scope {
        cfg.apply_scope(scope)
            .map_err(|err| PortError::Invalid(err.to_string()))?;
    }
    cfg.validate()
        .map_err(|err| PortError::Invalid(err.to_string()))?;
    Ok(cfg)
}

fn config_from_stored(
    stored: &PortStoredConnector,
    scope: Option<&Value>,
) -> Result<ImapConfig, String> {
    let stored_imap = config_imap(&stored.config)
        .ok_or_else(|| format!("{} has no IMAP mailbox configuration.", stored.id))?;
    let preset = match stored_imap.preset.as_str() {
        "gmail" => ImapPreset::Gmail,
        "icloud" => ImapPreset::ICloud,
        "fastmail" => ImapPreset::Fastmail,
        _ => ImapPreset::Custom,
    };
    let mut imap = ImapConfig::custom(stored_imap.username, stored_imap.imap, stored_imap.smtp);
    imap.preset = preset;
    imap.from_address = stored_imap.from_address;
    imap.display_name = stored_imap.display_name;
    if let Some(drafts) = stored_imap.drafts_folder {
        imap.drafts_folder = drafts;
    } else {
        preset.drafts_folder().clone_into(&mut imap.drafts_folder);
    }
    if let Some(scope) = scope {
        imap.apply_scope(scope).map_err(|err| err.to_string())?;
    }
    imap.validate().map_err(|err| err.to_string())?;
    Ok(imap)
}

fn to_stored_imap(cfg: &ImapConfig) -> ImapStoredConfig {
    ImapStoredConfig {
        preset: cfg.preset.as_str().to_owned(),
        imap: cfg.imap.clone(),
        smtp: cfg.smtp.clone(),
        username: cfg.username.clone(),
        from_address: cfg.from_address.clone(),
        display_name: cfg.display_name.clone(),
        drafts_folder: Some(cfg.drafts_folder.clone()),
    }
}

fn folder_allowed(configured: &[String], requested: &str, scoped: bool) -> bool {
    if !scoped {
        return true;
    }
    configured
        .iter()
        .any(|folder| folder.eq_ignore_ascii_case(requested))
}

fn imap_connector(
    port: &dyn ConnectionsCorePort,
    tenant: TenantKey,
    config: ImapConfig,
) -> Result<ImapConnector, String> {
    let connector_cfg = ImapConnectorConfig::new().with_tenant_target(tenant, config);
    match port.mail_transport() {
        Some(transport) => {
            ImapConnector::with_transport(connector_cfg, transport).map_err(|err| err.to_string())
        }
        None => ImapConnector::new(connector_cfg).map_err(|err| err.to_string()),
    }
}

async fn imap_target(
    port: &dyn ConnectionsCorePort,
    id: &str,
) -> Result<(PortStoredConnector, ImapConfig, bool), String> {
    let stored = port
        .connector_get(id)
        .await
        .map_err(|err| err.to_string())?
        .filter(|s| s.connector == "imap")
        .ok_or_else(|| format!("There is no IMAP connection {id}."))?;
    let state = port.state(id).await.map_err(|err| err.to_string())?;
    let scope_val = state
        .as_ref()
        .and_then(|s| s.scope.as_deref())
        .and_then(|raw| serde_json::from_str::<Value>(raw).ok());
    let scoped = scope_val
        .as_ref()
        .is_some_and(|v| !v.is_null() && v.as_array().is_none_or(|a| !a.is_empty()));
    let config = config_from_stored(&stored, scope_val.as_ref())?;
    Ok((stored, config, scoped))
}

/// Validates, tests, and connects an `IMAP`/`SMTP` mailbox, sealing its app password in the vault.
///
/// # Errors
///
/// [`PortError::Invalid`] for invalid host/port/preset/scope/credentials or unknown Spaces,
/// [`PortError::Upstream`] if the mail server cannot be reached, or store/database errors.
pub async fn connect_imap(
    port: &dyn ConnectionsCorePort,
    request: &ImapConnectRequest,
) -> Result<ConnectionView, PortError> {
    let config = build_imap_config(request)?;
    let spaces = port.spaces_named(request.spaces.as_ref()).await?;
    let (copied_policies, _) = port
        .resolve_starter_policies(
            "imap",
            request.starter_rules,
            request.copy_rules_from.as_deref(),
        )
        .await?;

    let name = match request.name.as_deref() {
        Some(raw) => short_name(raw).ok_or_else(|| {
            PortError::Invalid("name is lowercase letters, digits and dashes.".to_owned())
        })?,
        None => free_imap_name(port, &config.username).await?,
    };
    let id = format!("imap:{name}");
    let tenant = TenantKey::owner(id.clone());

    let connector =
        imap_connector(port, tenant.clone(), config.clone()).map_err(PortError::Invalid)?;
    let probe_secrets = ProbePasswordStore {
        password: request.app_password.clone(),
    };
    let summary = connector
        .discover(&tenant, &probe_secrets)
        .await
        .map_err(|err| match err.directive {
            RetryDirective::AuthExpired => {
                PortError::Invalid(format!("IMAP login failed: {}", err.message))
            }
            RetryDirective::Fatal => PortError::Invalid(err.message),
            RetryDirective::Transient | RetryDirective::RateLimited { .. } => {
                PortError::Upstream(err.message)
            }
        })?;

    let discovery = discovery_to_api(summary);
    port.vault_put(&id, DEFAULT_PASSWORD_SECRET_KEY, &request.app_password)
        .await
        .map_err(PortError::Store)?;

    let now = port.now();
    let existing = port.connector_get(&id).await?;
    let mut stored = existing.unwrap_or_else(|| PortStoredConnector {
        id: id.clone(),
        connector: "imap".to_owned(),
        created_at: Some(now),
        ..PortStoredConnector::default()
    });
    stored.account = Some(config.username.clone());
    stored.label = nonempty(request.label.as_deref())
        .or(stored.label)
        .or_else(|| Some(config.username.clone()));
    "connected".clone_into(&mut stored.auth);
    stored.failures = 0;
    stored.last_error = None;
    stored.last_ok_at = Some(now);
    stored.config = update_imap_config(&stored.config, to_stored_imap(&config), discovery.clone());
    port.connector_put(&stored, now).await?;

    save_imap_scope_and_bindings(port, &id, request, spaces, now).await?;
    port.apply_starter_rules_and_projects(
        "imap",
        &id,
        request.starter_rules,
        &copied_policies,
        request.projects.as_deref(),
    )
    .await?;

    let mut view = port.get_view(&id).await?;
    view.discovery = Some(discovery);
    port.emit_connection_changed(view.clone());
    if let Err(error) = port.reconcile().await {
        tracing::warn!(%error, connection = %id, "connections: IMAP connect reconcile warning");
    }
    let mut detail = port.detail(&id).await?;
    detail.discovery = view.discovery;
    Ok(detail)
}

async fn save_imap_scope_and_bindings(
    port: &dyn ConnectionsCorePort,
    id: &str,
    request: &ImapConnectRequest,
    spaces: Option<Vec<SpaceId>>,
    now: Timestamp,
) -> Result<(), PortError> {
    if let Some(scope) = &request.scope {
        let mut state = port
            .state(id)
            .await?
            .unwrap_or_else(|| PortStoredConnectionState {
                connection_id: id.to_owned(),
                ..PortStoredConnectionState::default()
            });
        state.scope = (!scope.is_null()).then(|| scope.to_string());
        port.put_state(&state, now).await?;
    }

    if let Some(spaces) = spaces
        && let Some(object_id) = port.object_id_for(id)
    {
        port.set_bindings(&object_id, &spaces, now).await?;
    }
    Ok(())
}

async fn free_imap_name(
    port: &dyn ConnectionsCorePort,
    username: &str,
) -> Result<String, PortError> {
    let base = short_name(username).unwrap_or_else(|| "mailbox".to_owned());
    let existing = port.connector_list().await?;
    let candidate = format!("imap:{base}");
    match existing.iter().find(|c| c.id == candidate) {
        None => Ok(base),
        Some(row) if row.account.as_deref() == Some(username) => Ok(base),
        Some(_) => {
            for n in 2_u32.. {
                let suffixed = format!("{base}-{n}");
                let key = format!("imap:{suffixed}");
                if !existing.iter().any(|c| c.id == key) {
                    return Ok(suffixed);
                }
            }
            Ok(base)
        }
    }
}

/// Runs read-only upstream mailbox discovery for `stored`, returning `(discovery, flipped_expired)`.
pub async fn discover_imap(
    port: &dyn ConnectionsCorePort,
    stored: &PortStoredConnector,
    paused: bool,
) -> (Option<ConnectionDiscovery>, bool) {
    let cached = config_discovery(&stored.config);
    if stored.auth != "connected" || paused {
        return (cached, false);
    }
    let Ok((_, config, _)) = imap_target(port, &stored.id).await else {
        return (cached, false);
    };
    let tenant = TenantKey::owner(stored.id.clone());
    let Ok(connector) = imap_connector(port, tenant.clone(), config) else {
        return (cached, false);
    };
    let secrets = port.token_secrets();
    match connector.discover(&tenant, secrets.as_ref()).await {
        Ok(summary) => (Some(discovery_to_api(summary)), false),
        Err(err) if err.directive == RetryDirective::AuthExpired => {
            port.mark_auth(stored, "expired", Some(err.message)).await;
            (None, true)
        }
        Err(_) => (cached, false),
    }
}

/// Resolves which IMAP connection id (`imap:<account>`) a tool call targets.
pub async fn resolve_imap(
    port: &dyn ConnectionsCorePort,
    explicit: Option<&str>,
    space: SpaceId,
) -> Option<String> {
    if let Some(raw) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
        let account = raw.strip_prefix("imap:").unwrap_or(raw);
        if account.is_empty() {
            return None;
        }
        return Some(format!("imap:{account}"));
    }
    let connectors = port.connector_list().await.ok()?;
    let mut fallback: Option<String> = None;
    for stored in connectors {
        if stored.connector != "imap" {
            continue;
        }
        if fallback.is_none() {
            fallback = Some(stored.id.clone());
        }
        let paused = port
            .state(&stored.id)
            .await
            .ok()
            .flatten()
            .is_some_and(|s| s.paused_at.is_some());
        if stored.auth == "connected"
            && !paused
            && port.usable(&stored.id, space).await.unwrap_or(false)
        {
            return Some(stored.id);
        }
    }
    fallback
}

/// Lists folders with message and unread counts via `DiscoveryConnector`.
///
/// # Errors
///
/// Returns the connector's error message if discovery fails.
pub async fn imap_list_folders(port: &dyn ConnectionsCorePort, id: &str) -> Result<String, String> {
    let (stored, config, _) = imap_target(port, id).await?;
    let tenant = TenantKey::owner(stored.id.clone());
    let connector = imap_connector(port, tenant.clone(), config)?;
    let secrets = port.token_secrets();
    let summary = match connector.discover(&tenant, secrets.as_ref()).await {
        Ok(summary) => summary,
        Err(err) => return Err(handle_imap_error(port, &stored, err).await),
    };
    serde_json::to_string_pretty(&discovery_to_api(summary)).map_err(|e| e.to_string())
}

/// Reads recent messages from `folder` (or the connection's configured folders).
///
/// # Errors
///
/// Returns an error if the requested folder is outside scope or `IMAP` pull fails.
pub async fn imap_read(
    port: &dyn ConnectionsCorePort,
    id: &str,
    folder: Option<&str>,
    limit: Option<u32>,
) -> Result<String, String> {
    let (stored, mut config, scoped) = imap_target(port, id).await?;
    if let Some(folder) = folder.map(str::trim).filter(|f| !f.is_empty()) {
        if !folder_allowed(&config.folders, folder, scoped) {
            return Err(format!(
                "Folder `{folder}` is outside {id}'s configured scope ({:?}).",
                config.folders
            ));
        }
        config.folders = vec![folder.to_owned()];
    }
    let max = limit.unwrap_or(10).clamp(1, 50);
    config.initial_backfill = max;
    config.max_messages_per_pull = max;
    let tenant = TenantKey::owner(stored.id.clone());
    let connector = imap_connector(port, tenant.clone(), config)?;
    let secrets = port.token_secrets();
    let batch = match connector.pull(&tenant, None, secrets.as_ref()).await {
        Ok(batch) => batch,
        Err(err) => return Err(handle_imap_error(port, &stored, err).await),
    };
    let items: Vec<Value> = batch
        .events
        .iter()
        .map(|ev| {
            json!({
                "id": ev.external_id,
                "occurredAt": ev.occurred_at_utc.to_string(),
                "from": ev.headers.get("from"),
                "to": ev.headers.get("to"),
                "subject": ev.headers.get("subject"),
                "folder": ev.headers.get("folder"),
                "body": ev.body,
            })
        })
        .collect();
    serde_json::to_string_pretty(&json!({
        "connection": id,
        "count": items.len(),
        "messages": items,
    }))
    .map_err(|e| e.to_string())
}

/// Searches messages in a scoped `IMAP` folder.
///
/// # Errors
///
/// Returns an error if the folder is outside scope or search fails.
pub async fn imap_search(
    port: &dyn ConnectionsCorePort,
    id: &str,
    payload: Value,
) -> Result<String, String> {
    let (stored, config, scoped) = imap_target(port, id).await?;
    if let Some(folder) = payload
        .get("folder")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|f| !f.is_empty())
        && !folder_allowed(&config.folders, folder, scoped)
    {
        return Err(format!(
            "Folder `{folder}` is outside {id}'s configured scope ({:?}).",
            config.folders
        ));
    }
    let tenant = TenantKey::owner(stored.id.clone());
    let connector = imap_connector(port, tenant.clone(), config)?;
    let secrets = port.token_secrets();
    let key = format!("imap-search-{}", port.next_idempotency_suffix());
    let request = ActionRequest::new(tenant, key, ACTION_SEARCH_MAIL, payload);
    let receipt = match connector.execute(&request, secrets.as_ref()).await {
        Ok(receipt) => receipt,
        Err(err) => return Err(handle_imap_error(port, &stored, err).await),
    };
    serde_json::to_string_pretty(&receipt.metadata).map_err(|e| e.to_string())
}

/// Saves a draft message to the connection's drafts folder.
///
/// # Errors
///
/// Returns an error if composition or `IMAP APPEND` fails.
pub async fn imap_draft(
    port: &dyn ConnectionsCorePort,
    id: &str,
    payload: Value,
) -> Result<String, String> {
    let (stored, config, _) = imap_target(port, id).await?;
    let tenant = TenantKey::owner(stored.id.clone());
    let connector = imap_connector(port, tenant.clone(), config)?;
    let secrets = port.token_secrets();
    let key = format!("imap-draft-{}", port.next_idempotency_suffix());
    let request = ActionRequest::new(tenant, key, ACTION_CREATE_DRAFT, payload);
    let receipt = match connector.execute(&request, secrets.as_ref()).await {
        Ok(receipt) => receipt,
        Err(err) => return Err(handle_imap_error(port, &stored, err).await),
    };
    serde_json::to_string_pretty(&receipt.metadata).map_err(|e| e.to_string())
}

/// Sends an email over `SMTP` (only reached after `ConnectionGate` admission).
///
/// # Errors
///
/// Returns an error if `SMTP` is not configured or submission fails.
pub async fn imap_send(
    port: &dyn ConnectionsCorePort,
    id: &str,
    payload: Value,
) -> Result<String, String> {
    let (stored, config, _) = imap_target(port, id).await?;
    if config.smtp.is_none() {
        return Err(format!("SMTP sending is not configured on {id}."));
    }
    let tenant = TenantKey::owner(stored.id.clone());
    let connector = imap_connector(port, tenant.clone(), config)?;
    let secrets = port.token_secrets();
    let key = format!("imap-send-{}", port.next_idempotency_suffix());
    let request = ActionRequest::new(tenant, key, ACTION_SEND_EMAIL, payload);
    let receipt = match connector.execute(&request, secrets.as_ref()).await {
        Ok(receipt) => receipt,
        Err(err) => return Err(handle_imap_error(port, &stored, err).await),
    };
    serde_json::to_string_pretty(&receipt.metadata).map_err(|e| e.to_string())
}

async fn handle_imap_error(
    port: &dyn ConnectionsCorePort,
    stored: &PortStoredConnector,
    err: opensecond_connector_core::ConnectorError,
) -> String {
    if err.directive == RetryDirective::AuthExpired {
        port.mark_auth(stored, "expired", Some(err.message.clone()))
            .await;
    }
    err.message
}

#[cfg(test)]
mod tests {
    use opensecond_api::connections::{ImapConnectRequest, ImapEndpointInput, ImapTlsMode};

    use super::*;

    #[test]
    fn custom_preset_requires_tls_endpoint_and_redacts_password() {
        let mut req = ImapConnectRequest {
            preset: "custom".to_owned(),
            username: "alice@example.com".to_owned(),
            app_password: "secret-app-password".to_owned(),
            ..ImapConnectRequest::default()
        };
        let debug = format!("{req:?}");
        assert!(!debug.contains("secret-app-password"));
        assert!(debug.contains("[REDACTED]"));
        assert!(build_imap_config(&req).is_err());

        req.imap = Some(ImapEndpointInput {
            host: "mail.example.com".to_owned(),
            port: 993,
            tls: ImapTlsMode::Implicit,
        });
        req.smtp = Some(ImapEndpointInput {
            host: "smtp.example.com".to_owned(),
            port: 587,
            tls: ImapTlsMode::StartTls,
        });
        let cfg = build_imap_config(&req).unwrap();
        assert_eq!(cfg.imap.port, 993);
        assert_eq!(cfg.smtp.as_ref().map(|s| s.port), Some(587));
    }

    #[test]
    fn preset_can_disable_smtp() {
        let req = ImapConnectRequest {
            preset: "fastmail".to_owned(),
            username: "alice@example.com".to_owned(),
            app_password: "secret-app-password".to_owned(),
            enable_smtp: Some(false),
            ..ImapConnectRequest::default()
        };
        let cfg = build_imap_config(&req).unwrap();
        assert_eq!(cfg.imap.host, "imap.fastmail.com");
        assert!(cfg.smtp.is_none());
    }
}
