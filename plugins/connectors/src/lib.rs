//! Built-in OpenSecond microkernel plugin (`ADR 0043` / `ADR 0042` Phase 2e) wrapping
//! `opensecond-connector-core`, `opensecond-connector-runtime`, and `opensecond-connector-github` with async `sqlx` SQLite persistence as a
//! strictly inbound-only, vendor-neutral connector bridge.

mod bridge;
pub mod dto;
mod github_api;
mod hooks;
mod routes;
mod secrets;
mod service;
mod sqlite_store;
mod store;
mod tools;
mod work_evidence;

use std::any::Any;
use std::borrow::Cow;
use std::sync::Arc;

use futures_util::future::BoxFuture;
use opensecond_plugin_sdk::{
    BeforeTurnContextHook, Capability, HookKind, HookRegistrar, MigrationMeta, OpenSecondPlugin,
    PluginContext, PluginError, PluginHealth, PluginManifest, PluginMigration, PluginRouter,
    PluginSlotKind, PluginToolRegistrar, UiSlotDecl,
};

use crate::hooks::JisrHooks;
use crate::service::JisrService;

pub use opensecond_connector_github::compute_signature_256;

/// Canonical plugin identifier for Jisr (`plugin_jisr_*` tables, `/api/plugins/jisr/*` routes).
pub const JISR_PLUGIN_ID: &str = "jisr";

const JISR_CAPABILITIES: &[Capability] = &[
    Capability::InjectTurnContext,
    Capability::RegisterTools,
    Capability::RegisterRoutes,
    Capability::EmitEvents,
    Capability::PluginStorage,
    Capability::WriteWorkEvidence,
];

const JISR_HOOKS: &[HookKind] = &[HookKind::BeforeTurnContext];

const JISR_MIGRATIONS: &[MigrationMeta] = &[MigrationMeta {
    version: 1,
    name: Cow::Borrowed("jisr_tables"),
}];

const JISR_UI_SLOTS: &[UiSlotDecl] = &[UiSlotDecl {
    slot: PluginSlotKind::SettingsPanel,
    slot_id: Cow::Borrowed("jisr-settings"),
    title: Cow::Borrowed("Jisr Bridges"),
    description: Some(Cow::Borrowed(
        "Strictly inbound external connector bridge (GitHub webhooks, ETag cursor polling, and \
         SQLite resume).",
    )),
    route: Some(Cow::Borrowed("/api/plugins/jisr/status")),
    priority: 60,
}];

const JISR_SETTINGS_SCHEMA: &str = r#"{"type":"object","properties":{"enabled":{"type":"boolean","default":false},"backgroundPolling":{"type":"boolean","default":false},"injectTurnContext":{"type":"boolean","default":false},"pollIntervalSecs":{"type":"integer","minimum":5,"maximum":86400,"default":60},"idlePollIntervalSecs":{"type":"integer","minimum":5,"maximum":86400,"default":300},"maxContextTokens":{"type":"integer","minimum":32,"maximum":2048,"default":240},"sqlitePath":{"type":"string"}}}"#;

/// Static microkernel manifest declared by [`JisrPlugin`].
pub const JISR_MANIFEST: PluginManifest = PluginManifest {
    id: Cow::Borrowed(JISR_PLUGIN_ID),
    name: Cow::Borrowed("Jisr Bridges"),
    version: Cow::Borrowed(env!("CARGO_PKG_VERSION")),
    description: Cow::Borrowed(
        "Strictly inbound-only external connector bridge wrapping opensecond-connector-core, \
                  opensecond-connector-runtime, and opensecond-connector-github with SQLite resume.",
    ),
    capabilities: Cow::Borrowed(JISR_CAPABILITIES),
    hooks: Cow::Borrowed(JISR_HOOKS),
    migrations: Cow::Borrowed(JISR_MIGRATIONS),
    ui_slots: Cow::Borrowed(JISR_UI_SLOTS),
    settings_schema: Some(Cow::Borrowed(JISR_SETTINGS_SCHEMA)),
    default_enabled: true,
};

const MIGRATION_0001: &str = include_str!("../migrations/0001_jisr_tables.sql");

/// Built-in OpenSecond microkernel plugin wrapping `opensecond-connector-*` inbound connector primitives.
#[derive(Clone, Debug, Default)]
pub struct JisrPlugin {
    service: JisrService,
}

impl JisrPlugin {
    /// Creates an uninitialized [`JisrPlugin`] with fail-open, disabled-by-default settings.
    #[must_use]
    pub fn new() -> Self {
        Self {
            service: JisrService::new(),
        }
    }

    /// Binds an ephemeral in-memory secret override for `connection_id` and logical `key`
    /// (for example `"github_token"` or `"github_webhook_secret"`). Never written to SQLite.
    pub fn set_runtime_secret(&self, connection_id: &str, key: &str, value: impl Into<String>) {
        self.service.set_runtime_secret(connection_id, key, value);
    }

    /// Clears a previously bound in-memory secret override.
    pub fn clear_runtime_secret(&self, connection_id: &str, key: &str) {
        self.service.clear_runtime_secret(connection_id, key);
    }

    /// Every configured connection with its lifecycle and last health, for the host's
    /// composite connections view (ADR 0046).
    pub async fn connections(&self) -> Vec<dto::ConnectorConnection> {
        self.service.connector_connections().await
    }

    /// Changes `connection_id`'s lifecycle through the connector library's
    /// [`ConnectionMeta`](opensecond_connector_core::ConnectionMeta) operations (pause, resume,
    /// snooze, scope, label) and keeps it.
    ///
    /// The connection after, or `None` for an unknown one.
    ///
    /// # Errors
    ///
    /// [`PluginError::ToolInvalid`] for a change the library refuses, or a storage error.
    pub async fn update_connection(
        &self,
        connection_id: &str,
        update: &(dyn Fn(&mut opensecond_connector_core::ConnectionMeta) + Send + Sync),
    ) -> Result<Option<dto::ConnectorConnection>, PluginError> {
        match self
            .service
            .update_connector_connection(connection_id, update)
            .await
        {
            Ok(connection) => Ok(Some(connection)),
            Err(service::JisrOpError::NotFound(_)) => Ok(None),
            Err(error) => Err(service::into_plugin_error(error)),
        }
    }

    /// Disconnects `connection_id`: forgets its record and in-memory secrets; whether it
    /// existed.
    ///
    /// # Errors
    ///
    /// A storage error.
    pub async fn remove_connection(&self, connection_id: &str) -> Result<bool, PluginError> {
        match self.service.delete_connection(connection_id).await {
            Ok(_) => Ok(true),
            Err(service::JisrOpError::NotFound(_)) => Ok(false),
            Err(error) => Err(service::into_plugin_error(error)),
        }
    }

    /// Reconciles one pull request bound to `thread_id` against the matching configured GitHub
    /// connection (read-only REST + optional `GraphQL` merge queue lookup).
    ///
    /// Returns `Ok(false)` when Jisr is disabled, no `WorkEvidenceSink` is bound, or no enabled
    /// connection covers `repo` and allows `thread_id`'s Space.
    ///
    /// # Errors
    ///
    /// Returns [`PluginError`] when the sink lookup fails.
    pub async fn reconcile_pr_for_thread(
        &self,
        repo: &str,
        pr_number: u64,
        thread_id: opensecond_core::RoomId,
    ) -> Result<bool, PluginError> {
        self.service
            .reconcile_pr_for_thread(repo, pr_number, thread_id)
            .await
    }
}

impl OpenSecondPlugin for JisrPlugin {
    fn manifest(&self) -> &PluginManifest {
        &JISR_MANIFEST
    }

    fn migrations(&self) -> Vec<PluginMigration> {
        vec![PluginMigration::named(1, "jisr_tables", MIGRATION_0001)]
    }

    fn init<'a>(&'a self, ctx: &'a PluginContext) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move { self.service.init(ctx).await })
    }

    fn register_tools(&self, registry: &mut PluginToolRegistrar<'_>) -> Result<(), PluginError> {
        tools::register(registry, &self.service)
    }

    fn register_routes(&self, router: PluginRouter) -> PluginRouter {
        router.merge(routes::router(self.service.clone()))
    }

    fn register_hooks(&self, hooks: &mut HookRegistrar<'_>) -> Result<(), PluginError> {
        let handler = Arc::new(JisrHooks::new(self.service.clone()));
        hooks.on_before_turn_context(handler as Arc<dyn BeforeTurnContextHook>)?;
        Ok(())
    }

    fn health(&self) -> BoxFuture<'_, PluginHealth> {
        Box::pin(async move { self.service.health().await })
    }

    fn shutdown(&self) -> BoxFuture<'_, Result<(), PluginError>> {
        Box::pin(async move { self.service.shutdown().await })
    }

    fn as_any(&self) -> Option<&dyn Any> {
        Some(self)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::{Arc, Mutex};

    use axum::Json;
    use axum::Router;
    use axum::extract::State;
    use axum::http::{HeaderMap, StatusCode};
    use axum::response::IntoResponse;
    use axum::routing::get;
    use futures_util::future::BoxFuture;
    use opensecond_connector_github::{WebhookHeaders, compute_signature_256};
    use opensecond_core::{MessageId, RoomId};
    use opensecond_plugin_sdk::{
        EventPublisher, KernelEventPublisher, PluginEvent, PluginHealthStatus,
        PluginStorageBackend, PluginStoreHandle, SqlParam, SqlRow, TurnContextInput,
        is_valid_plugin_id,
    };
    use serde_json::{Value, json};

    use super::*;
    use crate::dto::{
        JisrConfigUpdateRequest, JisrEventsQuery, JisrSyncOutcomeKind, JisrSyncRequest,
        JisrUpsertConnectionRequest, JisrWebhookStatus,
    };

    #[derive(Debug, Default)]
    struct MemoryPluginStorage {
        settings: Mutex<BTreeMap<String, Value>>,
        connections: Mutex<BTreeMap<String, (String, bool, String, i64)>>,
    }

    impl PluginStorageBackend for MemoryPluginStorage {
        fn plugin_id(&self) -> &str {
            JISR_PLUGIN_ID
        }

        #[expect(
            clippy::unnecessary_literal_bound,
            reason = "matches PluginStorageBackend::table_prefix lifetime signature"
        )]
        fn table_prefix(&self) -> &str {
            "plugin_jisr_"
        }

        fn execute<'a>(
            &'a self,
            sql: &'a str,
            params: Vec<SqlParam>,
        ) -> BoxFuture<'a, Result<u64, PluginError>> {
            Box::pin(async move {
                if sql.starts_with("INSERT OR REPLACE INTO plugin_jisr_connections") {
                    let [
                        SqlParam::Text(id),
                        SqlParam::Text(connector_id),
                        SqlParam::Integer(enabled),
                        SqlParam::Text(cfg),
                        SqlParam::Integer(ts),
                    ] = params.as_slice()
                    else {
                        return Err(PluginError::Storage("unexpected insert params".to_owned()));
                    };
                    self.connections.lock().unwrap().insert(
                        id.clone(),
                        (connector_id.clone(), *enabled != 0, cfg.clone(), *ts),
                    );
                    return Ok(1);
                }
                if sql.starts_with("DELETE FROM plugin_jisr_connections") {
                    let [SqlParam::Text(id)] = params.as_slice() else {
                        return Err(PluginError::Storage("unexpected delete params".to_owned()));
                    };
                    let removed = self.connections.lock().unwrap().remove(id).is_some();
                    return Ok(u64::from(removed));
                }
                Ok(0)
            })
        }

        fn query<'a>(
            &'a self,
            sql: &'a str,
            _params: Vec<SqlParam>,
        ) -> BoxFuture<'a, Result<Vec<SqlRow>, PluginError>> {
            Box::pin(async move {
                if sql.contains("FROM plugin_jisr_connections") {
                    let guard = self.connections.lock().unwrap();
                    let rows = guard
                        .iter()
                        .map(|(id, (connector_id, enabled, cfg, ts))| {
                            let mut row = SqlRow::new();
                            row.insert("connection_id".to_owned(), json!(id));
                            row.insert("connector_id".to_owned(), json!(connector_id));
                            row.insert("enabled".to_owned(), json!(i64::from(*enabled)));
                            row.insert("config_json".to_owned(), json!(cfg));
                            row.insert("updated_at_secs".to_owned(), json!(ts));
                            row
                        })
                        .collect();
                    return Ok(rows);
                }
                Ok(Vec::new())
            })
        }

        fn get_setting<'a>(
            &'a self,
            key: &'a str,
        ) -> BoxFuture<'a, Result<Option<Value>, PluginError>> {
            Box::pin(async move { Ok(self.settings.lock().unwrap().get(key).cloned()) })
        }

        fn set_setting<'a>(
            &'a self,
            key: &'a str,
            value: Value,
        ) -> BoxFuture<'a, Result<(), PluginError>> {
            Box::pin(async move {
                self.settings.lock().unwrap().insert(key.to_owned(), value);
                Ok(())
            })
        }

        fn delete_setting<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<(), PluginError>> {
            Box::pin(async move {
                self.settings.lock().unwrap().remove(key);
                Ok(())
            })
        }
    }

    #[derive(Debug, Default)]
    struct CapturingPublisher {
        events: Mutex<Vec<PluginEvent>>,
    }

    impl EventPublisher for CapturingPublisher {
        fn publish(&self, event: PluginEvent) -> Result<(), PluginError> {
            self.events.lock().unwrap().push(event);
            Ok(())
        }
    }

    fn test_ctx(
        storage: Arc<MemoryPluginStorage>,
        publisher: Arc<CapturingPublisher>,
    ) -> PluginContext {
        PluginContext::builder(JISR_MANIFEST)
            .with_plugin_store(PluginStoreHandle::new(storage))
            .with_event_publisher(KernelEventPublisher::new(JISR_PLUGIN_ID, publisher))
            .build()
    }

    #[test]
    fn manifest_declares_expected_capabilities_hooks_and_slots() {
        let plugin = JisrPlugin::new();
        let manifest = plugin.manifest();
        assert_eq!(manifest.id, "jisr");
        assert!(is_valid_plugin_id(&manifest.id));
        assert!(manifest.default_enabled);
        assert_eq!(manifest.capabilities.len(), 6);
        assert!(manifest.has_capability(Capability::WriteWorkEvidence));
        assert_eq!(manifest.hooks.len(), 1);
        assert_eq!(manifest.ui_slots.len(), 1);
        assert_eq!(manifest.ui_slots[0].slot_id, "jisr-settings");
        assert_eq!(plugin.migrations().len(), 1);
    }

    #[test]
    fn migration_targets_only_plugin_jisr_tables() {
        assert!(MIGRATION_0001.contains("plugin_jisr_connections"));
        assert!(!MIGRATION_0001.contains("ON CONFLICT"));
    }

    #[tokio::test]
    async fn disabled_by_default_reports_healthy_and_emits_zero_frames() {
        let plugin = JisrPlugin::new();
        assert_eq!(plugin.health().await.status, PluginHealthStatus::Degraded);

        let storage = Arc::new(MemoryPluginStorage::default());
        let pub_sink = Arc::new(CapturingPublisher::default());
        plugin.init(&test_ctx(storage, pub_sink)).await.unwrap();

        let health = plugin.health().await;
        assert_eq!(health.status, PluginHealthStatus::Healthy);
        let status = plugin.service.status().await.unwrap();
        assert!(!status.config.enabled);
        assert!(status.inbound_only);
        assert_eq!(status.connectors.configured_count, 0);

        let frames = plugin.service.before_turn_context(&TurnContextInput {
            room: RoomId::MAIN,
            message_id: MessageId::new(1),
            prompt_preview: "sync status".to_owned(),
            active_task_id: None,
            project: None,
            remaining_token_budget: 500,
            actor_agent_id: None,
            readable_scope: opensecond_core::memory::recall::ReadableScope::Space {
                space: opensecond_core::SpaceId::PERSONAL,
                room_cutoff: None,
            },
            has_guests_in_room: false,
        });
        assert_eq!(frames.len(), 0);
    }

    #[derive(Default)]
    struct MockGitHubState {
        issue_calls: Mutex<u32>,
        saw_if_none_match: Mutex<Option<String>>,
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "local loopback mock GitHub server in unit test"
    )]
    async fn start_mock_github(
        state: Arc<MockGitHubState>,
    ) -> (std::net::SocketAddr, tokio::task::JoinHandle<()>) {
        let app = Router::new()
            .route(
                "/repos/acme-org/widget-api/issues",
                get(
                    |State(st): State<Arc<MockGitHubState>>, headers: HeaderMap| async move {
                        *st.issue_calls.lock().unwrap() += 1;
                        let inm = headers
                            .get("if-none-match")
                            .and_then(|v| v.to_str().ok())
                            .map(str::to_owned);
                        *st.saw_if_none_match.lock().unwrap() = inm.clone();
                        if inm.as_deref() == Some("\"etag-v1\"") {
                            return StatusCode::NOT_MODIFIED.into_response();
                        }
                        let body = json!([{
                            "id": 9001,
                            "number": 11,
                            "title": "Persist Jisr cursor",
                            "body": "Respect ETag 304",
                            "state": "open",
                            "html_url": "https://github.com/acme-org/widget-api/issues/11",
                            "user": { "login": "alice-dev" },
                            "labels": [{ "name": "enhancement" }],
                            "created_at": "2026-12-06T12:00:00Z",
                            "updated_at": "2026-12-06T12:05:00Z"
                        }]);
                        ([(axum::http::header::ETAG, "\"etag-v1\"")], Json(body)).into_response()
                    },
                ),
            )
            .with_state(state);

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            drop(axum::serve(listener, app).await);
        });
        (addr, task)
    }

    #[tokio::test]
    #[expect(
        clippy::too_many_lines,
        reason = "end-to-end webhook, ETag, and restart cursor resume unit test"
    )]
    async fn webhook_hmac_verification_dedupe_and_cursor_etag_resume() {
        let mock_state = Arc::new(MockGitHubState::default());
        let (mock_addr, mock_task) = start_mock_github(Arc::clone(&mock_state)).await;
        let temp = tempfile::tempdir().unwrap();
        let sqlite_file = temp.path().join("jisr-state.db").display().to_string();

        let storage = Arc::new(MemoryPluginStorage::default());
        let pub_sink = Arc::new(CapturingPublisher::default());
        let ctx = test_ctx(Arc::clone(&storage), Arc::clone(&pub_sink));

        let plugin = JisrPlugin::new();
        plugin.init(&ctx).await.unwrap();

        let _ = plugin
            .service
            .update_config(JisrConfigUpdateRequest {
                enabled: Some(true),
                inject_turn_context: Some(true),
                sqlite_path: Some(sqlite_file.clone()),
                ..JisrConfigUpdateRequest::default()
            })
            .await
            .unwrap();

        let conn = plugin
            .service
            .upsert_connection(JisrUpsertConnectionRequest {
                connection_id: "gh-acme".to_owned(),
                api_base_url: Some(format!("http://{mock_addr}")),
                repos: vec!["acme-org/widget-api".to_owned()],
                poll_issues: Some(true),
                poll_pulls: Some(false),
                poll_issue_comments: Some(false),
                allow_unauthenticated: Some(true),
                ..JisrUpsertConnectionRequest::default()
            })
            .await
            .unwrap();
        assert_eq!(conn.connection_id, "gh-acme");

        // Configure webhook secret in memory (zero unsafe).
        plugin.set_runtime_secret("gh-acme", "github_webhook_secret", "unit-webhook-secret");

        let webhook_payload = br#"{
          "action": "opened",
          "issue": {
            "id": 7001,
            "number": 7,
            "title": "Webhook arrived",
            "body": "Signed payload",
            "state": "open",
            "html_url": "https://github.com/acme-org/widget-api/issues/7",
            "user": { "login": "alice-dev" },
            "labels": [],
            "created_at": "2026-12-06T12:00:00Z",
            "updated_at": "2026-12-06T12:01:00Z"
          },
          "repository": { "full_name": "acme-org/widget-api" },
          "sender": { "login": "alice-dev" }
        }"#;

        // Invalid signature -> 401
        let bad_err = plugin
            .service
            .ingest_github_webhook(
                "gh-acme",
                WebhookHeaders::new(Some("issues"), Some("sha256=deadbeef"), Some("d1")),
                webhook_payload,
            )
            .await
            .unwrap_err();
        assert!(matches!(bad_err, service::JisrOpError::Unauthorized(_)));

        // Valid signature -> Emitted, replay -> Duplicate
        let sig = compute_signature_256(b"unit-webhook-secret", webhook_payload).unwrap();
        let wh1 = plugin
            .service
            .ingest_github_webhook(
                "gh-acme",
                WebhookHeaders::new(Some("issues"), Some(&sig), Some("d1")),
                webhook_payload,
            )
            .await
            .unwrap();
        assert_eq!(wh1.status, JisrWebhookStatus::Emitted);

        let wh2 = plugin
            .service
            .ingest_github_webhook(
                "gh-acme",
                WebhookHeaders::new(Some("issues"), Some(&sig), Some("d1")),
                webhook_payload,
            )
            .await
            .unwrap();
        assert_eq!(wh2.status, JisrWebhookStatus::Duplicate);

        // First REST sync pulls issue #11 and persists ETag cursor.
        let sync1 = plugin
            .service
            .sync(JisrSyncRequest {
                connection_id: Some("gh-acme".to_owned()),
            })
            .await
            .unwrap();
        assert_eq!(sync1.total_emitted, 1);
        assert_eq!(sync1.results[0].outcome, JisrSyncOutcomeKind::Synced);

        // Simulate restart with fresh JisrPlugin over the same SQLite path + PluginStorage.
        let plugin_restarted = JisrPlugin::new();
        plugin_restarted
            .init(&test_ctx(storage, Arc::clone(&pub_sink)))
            .await
            .unwrap();
        let sync2 = plugin_restarted
            .service
            .sync(JisrSyncRequest {
                connection_id: Some("gh-acme".to_owned()),
            })
            .await
            .unwrap();
        assert_eq!(sync2.total_emitted, 0);
        assert_eq!(
            mock_state.saw_if_none_match.lock().unwrap().as_deref(),
            Some("\"etag-v1\"")
        );

        let events = plugin_restarted
            .service
            .list_events(&JisrEventsQuery::default())
            .await
            .unwrap();
        assert_eq!(events.total, 2);

        let frames = plugin_restarted
            .service
            .before_turn_context(&TurnContextInput {
                room: RoomId::MAIN,
                message_id: MessageId::new(2),
                prompt_preview: "what changed?".to_owned(),
                active_task_id: None,
                project: None,
                remaining_token_budget: 500,
                actor_agent_id: None,
                readable_scope: opensecond_core::memory::recall::ReadableScope::Space {
                    space: opensecond_core::SpaceId::PERSONAL,
                    room_cutoff: None,
                },
                has_guests_in_room: false,
            });
        assert_eq!(frames.len(), 1);
        assert!(frames[0].content.contains("acme-org/widget-api"));

        plugin_restarted.shutdown().await.unwrap();
        mock_task.abort();
    }

    #[tokio::test]
    async fn a_paused_connection_keeps_its_lifecycle_through_a_new_sign_in_and_takes_nothing_in() {
        let temp = tempfile::tempdir().unwrap();
        let sqlite_file = temp.path().join("bridge-state.db").display().to_string();
        let storage = Arc::new(MemoryPluginStorage::default());
        let sink = Arc::new(CapturingPublisher::default());
        let plugin = JisrPlugin::new();
        plugin
            .init(&test_ctx(Arc::clone(&storage), Arc::clone(&sink)))
            .await
            .unwrap();
        let _ = plugin
            .service
            .update_config(JisrConfigUpdateRequest {
                enabled: Some(true),
                sqlite_path: Some(sqlite_file),
                ..JisrConfigUpdateRequest::default()
            })
            .await
            .unwrap();
        let upsert = || JisrUpsertConnectionRequest {
            connection_id: "work".to_owned(),
            api_base_url: Some("http://127.0.0.1:9".to_owned()),
            repos: vec!["acme-org/site".to_owned()],
            allow_unauthenticated: Some(true),
            ..JisrUpsertConnectionRequest::default()
        };
        plugin.service.upsert_connection(upsert()).await.unwrap();
        assert_eq!(plugin.connections().await.len(), 1);

        let paused = plugin
            .update_connection("work", &|meta| {
                meta.pause(Some("owner".to_owned()), meta.updated_at_utc);
                meta.label = Some("Work".to_owned());
                meta.scope = Some(json!(["repo:acme-org/site"]));
            })
            .await
            .unwrap()
            .unwrap();
        assert!(paused.meta.is_paused());
        assert_eq!(paused.meta.account_label.as_deref(), Some("acme-org/site"));
        assert_eq!(
            plugin.update_connection("nope", &|_| {}).await.unwrap(),
            None
        );

        // Signing in again (the same connection upserted) keeps the pause, label and scope.
        plugin.service.upsert_connection(upsert()).await.unwrap();
        let kept = plugin.connections().await.remove(0);
        assert!(kept.meta.is_paused());
        assert_eq!(kept.meta.label.as_deref(), Some("Work"));
        assert_eq!(kept.meta.scope, Some(json!(["repo:acme-org/site"])));

        // And after a restart, from the plugin's own storage.
        let restarted = JisrPlugin::new();
        restarted
            .init(&test_ctx(Arc::clone(&storage), Arc::clone(&sink)))
            .await
            .unwrap();
        assert!(restarted.connections().await[0].meta.is_paused());

        // A paused connection pulls nothing and takes no webhook in.
        let sync = restarted
            .service
            .sync(JisrSyncRequest {
                connection_id: Some("work".to_owned()),
            })
            .await
            .unwrap();
        assert_eq!(sync.results[0].outcome, JisrSyncOutcomeKind::Paused);
        restarted.set_runtime_secret("work", "github_webhook_secret", "unit-secret");
        let body = br#"{"zen":"hi"}"#;
        let sig = compute_signature_256(b"unit-secret", body).unwrap();
        let hook = restarted
            .service
            .ingest_github_webhook(
                "work",
                WebhookHeaders::new(Some("issues"), Some(&sig), Some("d9")),
                body,
            )
            .await
            .unwrap();
        assert_eq!(hook.status, JisrWebhookStatus::Ignored);

        // Resumed, it is taken off pause; removed, it is gone.
        let resumed = restarted
            .update_connection("work", &|meta| meta.resume(meta.updated_at_utc))
            .await
            .unwrap()
            .unwrap();
        assert!(!resumed.meta.is_paused());
        assert!(restarted.remove_connection("work").await.unwrap());
        assert!(!restarted.remove_connection("work").await.unwrap());
        restarted.shutdown().await.unwrap();
        plugin.shutdown().await.unwrap();
    }
}
