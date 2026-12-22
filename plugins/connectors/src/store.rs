//! Scoped SQLite persistence over `PluginStoreHandle` (`plugin_jisr_connections` table and
//! `plugin:jisr:config` setting). Never stores API tokens or webhook signing secrets.

use opensecond_connector_core::{ConnectionMeta, TenantKey, Timestamp};
use opensecond_plugin_sdk::{PluginError, PluginStoreHandle, SqlParam, SqlRow};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::dto::JisrConfigView;

const KEY_CONFIG: &str = "config";
pub(crate) const DEFAULT_POLL_INTERVAL_SECS: u64 = 60;
pub(crate) const DEFAULT_IDLE_POLL_INTERVAL_SECS: u64 = 300;
pub(crate) const DEFAULT_MAX_CONTEXT_TOKENS: usize = 240;

/// Returns the fail-open, disabled-by-default configuration for fresh installs.
#[must_use]
pub(crate) fn default_config() -> JisrConfigView {
    JisrConfigView {
        enabled: false,
        background_polling: false,
        inject_turn_context: false,
        poll_interval_secs: DEFAULT_POLL_INTERVAL_SECS,
        idle_poll_interval_secs: DEFAULT_IDLE_POLL_INTERVAL_SECS,
        max_context_tokens: DEFAULT_MAX_CONTEXT_TOKENS,
        sqlite_path: None,
    }
}

/// Non-sensitive per-connection settings persisted in `plugin_jisr_connections`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[expect(
    clippy::struct_excessive_bools,
    reason = "persisted mirror of GitHubTargetConfig stream booleans"
)]
pub(crate) struct StoredConnectionRecord {
    pub(crate) connection_id: String,
    pub(crate) connector_id: String,
    pub(crate) enabled: bool,
    pub(crate) api_base_url: String,
    pub(crate) repos: Vec<String>,
    pub(crate) poll_issues: bool,
    pub(crate) poll_pulls: bool,
    pub(crate) poll_issue_comments: bool,
    pub(crate) poll_notifications: bool,
    pub(crate) notifications_include_read: bool,
    pub(crate) per_page: u8,
    pub(crate) token_env: String,
    pub(crate) webhook_secret_env: String,
    pub(crate) allow_unauthenticated: bool,
    pub(crate) rate_limit_floor: u32,
    pub(crate) updated_at_secs: i64,
    pub(crate) lifecycle: StoredLifecycle,
}

/// The connection's lifecycle (ADR 0046): its label, the owner's pause, a snooze and its
/// resource scope. Kept apart from the credentials, so signing in again keeps it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StoredLifecycle {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) paused_at_secs: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) paused_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) snoozed_until_secs: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) scope: Option<Value>,
}

impl StoredConnectionRecord {
    pub(crate) fn tenant(&self) -> TenantKey {
        TenantKey::owner(&self.connection_id)
    }

    /// The record as the connector library's [`ConnectionMeta`].
    pub(crate) fn meta(&self) -> ConnectionMeta {
        let mut meta = ConnectionMeta::new(
            self.tenant(),
            self.connector_id.clone(),
            Timestamp::from_unix_secs(self.updated_at_secs),
        );
        meta.enabled = self.enabled;
        meta.account_label = (!self.repos.is_empty()).then(|| self.repos.join(", "));
        meta.label.clone_from(&self.lifecycle.label);
        meta.paused_at_utc = self.lifecycle.paused_at_secs.map(Timestamp::from_unix_secs);
        meta.paused_by.clone_from(&self.lifecycle.paused_by);
        meta.snoozed_until_utc = self
            .lifecycle
            .snoozed_until_secs
            .map(Timestamp::from_unix_secs);
        meta.scope.clone_from(&self.lifecycle.scope);
        meta
    }

    /// Keeps `meta`'s lifecycle fields on the record.
    pub(crate) fn set_meta(&mut self, meta: &ConnectionMeta) {
        self.lifecycle = StoredLifecycle {
            label: meta.label.clone(),
            paused_at_secs: meta.paused_at_utc.map(Timestamp::unix_secs),
            paused_by: meta.paused_by.clone(),
            snoozed_until_secs: meta.snoozed_until_utc.map(Timestamp::unix_secs),
            scope: meta.scope.clone(),
        };
        self.updated_at_secs = meta.updated_at_utc.unix_secs();
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[expect(
    clippy::struct_excessive_bools,
    reason = "JSON payload persisted inside plugin_jisr_connections.config_json"
)]
struct StoredConnectionJson {
    api_base_url: String,
    repos: Vec<String>,
    poll_issues: bool,
    poll_pulls: bool,
    poll_issue_comments: bool,
    poll_notifications: bool,
    notifications_include_read: bool,
    per_page: u8,
    token_env: String,
    webhook_secret_env: String,
    allow_unauthenticated: bool,
    rate_limit_floor: u32,
    #[serde(default, skip_serializing_if = "is_default_lifecycle")]
    lifecycle: StoredLifecycle,
}

fn is_default_lifecycle(lifecycle: &StoredLifecycle) -> bool {
    *lifecycle == StoredLifecycle::default()
}

#[derive(Clone, Debug)]
pub(crate) struct JisrPluginStore {
    handle: PluginStoreHandle,
}

impl JisrPluginStore {
    pub(crate) fn new(handle: PluginStoreHandle) -> Self {
        Self { handle }
    }

    pub(crate) async fn load_config(&self) -> Result<JisrConfigView, PluginError> {
        let mut cfg = match self
            .handle
            .get_setting_as::<JisrConfigView>(KEY_CONFIG)
            .await?
        {
            Some(saved) => saved,
            None => default_config(),
        };
        cfg.poll_interval_secs = cfg.poll_interval_secs.clamp(5, 86_400);
        cfg.idle_poll_interval_secs = cfg
            .idle_poll_interval_secs
            .clamp(cfg.poll_interval_secs, 86_400);
        cfg.max_context_tokens = cfg.max_context_tokens.clamp(32, 2_048);
        cfg.sqlite_path = cfg
            .sqlite_path
            .map(|p| p.trim().to_owned())
            .filter(|p| !p.is_empty());
        Ok(cfg)
    }

    pub(crate) async fn save_config(&self, cfg: &JisrConfigView) -> Result<(), PluginError> {
        self.handle.set_setting_as(KEY_CONFIG, cfg).await
    }

    pub(crate) async fn list_connections(
        &self,
    ) -> Result<Vec<StoredConnectionRecord>, PluginError> {
        let rows = self
            .handle
            .query(
                "SELECT connection_id, connector_id, enabled, config_json, updated_at_secs \
                 FROM plugin_jisr_connections \
                 ORDER BY updated_at_secs DESC, connection_id ASC",
                Vec::new(),
            )
            .await?;

        rows.iter().map(decode_connection_row).collect()
    }

    pub(crate) async fn upsert_connection(
        &self,
        record: &StoredConnectionRecord,
    ) -> Result<(), PluginError> {
        let payload = StoredConnectionJson {
            api_base_url: record.api_base_url.clone(),
            repos: record.repos.clone(),
            poll_issues: record.poll_issues,
            poll_pulls: record.poll_pulls,
            poll_issue_comments: record.poll_issue_comments,
            poll_notifications: record.poll_notifications,
            notifications_include_read: record.notifications_include_read,
            per_page: record.per_page,
            token_env: record.token_env.clone(),
            webhook_secret_env: record.webhook_secret_env.clone(),
            allow_unauthenticated: record.allow_unauthenticated,
            rate_limit_floor: record.rate_limit_floor,
            lifecycle: record.lifecycle.clone(),
        };
        let json = serde_json::to_string(&payload).map_err(|err| {
            PluginError::Storage(format!("failed serializing jisr connection config: {err}"))
        })?;

        self.handle
            .execute(
                "INSERT OR REPLACE INTO plugin_jisr_connections \
                 (connection_id, connector_id, enabled, config_json, updated_at_secs) \
                 VALUES (?, ?, ?, ?, ?)",
                vec![
                    SqlParam::Text(record.connection_id.clone()),
                    SqlParam::Text(record.connector_id.clone()),
                    SqlParam::Integer(i64::from(record.enabled)),
                    SqlParam::Text(json),
                    SqlParam::Integer(record.updated_at_secs),
                ],
            )
            .await?;
        Ok(())
    }

    pub(crate) async fn delete_connection(&self, connection_id: &str) -> Result<bool, PluginError> {
        let affected = self
            .handle
            .execute(
                "DELETE FROM plugin_jisr_connections WHERE connection_id = ?",
                vec![SqlParam::Text(connection_id.to_owned())],
            )
            .await?;
        Ok(affected > 0)
    }
}

fn decode_connection_row(row: &SqlRow) -> Result<StoredConnectionRecord, PluginError> {
    let connection_id = row_str(row, "connection_id")?;
    let connector_id = row_str(row, "connector_id")?;
    let enabled = row_int(row, "enabled")? != 0;
    let config_raw = row_str(row, "config_json")?;
    let updated_at_secs = row_int(row, "updated_at_secs")?;
    let cfg: StoredConnectionJson = serde_json::from_str(&config_raw).map_err(|err| {
        PluginError::Storage(format!(
            "corrupt jisr connection config for '{connection_id}': {err}"
        ))
    })?;
    Ok(StoredConnectionRecord {
        connection_id,
        connector_id,
        enabled,
        api_base_url: cfg.api_base_url,
        repos: cfg.repos,
        poll_issues: cfg.poll_issues,
        poll_pulls: cfg.poll_pulls,
        poll_issue_comments: cfg.poll_issue_comments,
        poll_notifications: cfg.poll_notifications,
        notifications_include_read: cfg.notifications_include_read,
        per_page: cfg.per_page,
        token_env: cfg.token_env,
        webhook_secret_env: cfg.webhook_secret_env,
        allow_unauthenticated: cfg.allow_unauthenticated,
        rate_limit_floor: cfg.rate_limit_floor,
        updated_at_secs,
        lifecycle: cfg.lifecycle,
    })
}

fn row_str(row: &SqlRow, key: &str) -> Result<String, PluginError> {
    match row.get(key) {
        Some(Value::String(s)) => Ok(s.clone()),
        Some(other) => Err(PluginError::Storage(format!(
            "expected string column '{key}', got {other}"
        ))),
        None => Err(PluginError::Storage(format!(
            "missing column '{key}' in jisr store row"
        ))),
    }
}

fn row_int(row: &SqlRow, key: &str) -> Result<i64, PluginError> {
    match row.get(key) {
        Some(Value::Number(num)) => num.as_i64().ok_or_else(|| {
            PluginError::Storage(format!("expected integer column '{key}', got {num}"))
        }),
        Some(other) => Err(PluginError::Storage(format!(
            "expected integer column '{key}', got {other}"
        ))),
        None => Err(PluginError::Storage(format!(
            "missing column '{key}' in jisr store row"
        ))),
    }
}
