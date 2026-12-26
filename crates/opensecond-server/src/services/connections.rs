//! Kernel adapter bridging `opensecond-plugin-connections` to `opensecond-db`, sibling
//! plugins (`JisrPlugin`, `BriefingsPlugin`), and kernel services (`providers`, `pools`, `chrome`,
//! `mac`, `messaging`, `switches`, `routines`, `tasks`, `onboarding`).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock, Weak};

use futures_util::future::BoxFuture;
use jiff::Timestamp;
use opensecond_api::providers::ProviderPatch;
use opensecond_core::briefs;
use opensecond_core::memory::external::ExternalMemorySettings;
use opensecond_core::scope::ScopeMeta;
use opensecond_core::space::Space;
use opensecond_core::task::plan::StepId;
use opensecond_core::task::{Owner, Status, TaskChange, TaskId, Who};
use opensecond_core::{RoomId, SpaceId};
use opensecond_db::{Database, DbError, DependencyStore, NewTask, SettingKey};
use opensecond_plugin_briefings::{BRIEFINGS_MANIFEST, BRIEFINGS_PLUGIN_ID, BriefingsPlugin};
pub use opensecond_plugin_connections::{
    Added, Admission, AlertTaskSpec, AlertTaskUpdate, ConnectionDeps, ConnectionError,
    ConnectionHost, ConnectionMeta, ConnectionOutage, ConnectionParts, ConnectionService,
    ConnectionStorage, ConnectionStorageError, ConnectorRequest, DependencyLink, HostChromeProfile,
    HostJisrConnection, HostMacHealth, HostPool, HostProviderInstance, HostSwitchMcpServer,
    HostWhatsAppConnection, InboundClient, LedgerCounts, LedgerEntry, LedgerRow, LegacyMailAccount,
    LinkOrigin, NewConnectorRequest, NewInboundClient, NewSpace, Pass, PlanStepRecord, SpaceChange,
    SpaceError, SpaceRemoval, StoredConnectionState, StoredConnector, StoredConnectorRouting,
    StoredPolicy, SubjectKind, TaskPlanRecord, TaskSummaryRecord, access, apps, auth, browse,
    calendar, catalog, dependencies, gate, gdrive, imap, inbound, library, lifecycle, mcp, routing,
    vault,
};
use opensecond_plugin_connectors::{JISR_PLUGIN_ID, JisrPlugin};
use opensecond_plugin_sdk::{Capability, SkippedSource};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::app::{AppState, Inner};
use crate::mcp::tools::ToolContext;

const GMAIL_ACCOUNTS: SettingKey<BTreeMap<String, LegacyMailAccount>> = SettingKey::new("gmail");

/// Constructs a kernel-backed [`ConnectionService`] paired with an unbound
/// [`KernelConnectionHost`]. Call `host.bind(Arc::downgrade(&inner))` once `Inner` exists.
#[must_use]
pub fn build_connection_service(
    db: &Database,
    parts: ConnectionParts,
) -> (ConnectionService, Arc<KernelConnectionHost>) {
    let host = Arc::new(KernelConnectionHost::new());
    let service = ConnectionService::new(
        Arc::new(KernelConnectionStorage(db.clone(), Arc::clone(&host))),
        Arc::clone(&host) as _,
        parts,
    );
    (service, host)
}

/// Evaluates whether `tool` called with `args` in `ctx` touches a gated connection.
pub(crate) async fn bind_gate(
    tool: &str,
    args: &Value,
    ctx: &ToolContext,
) -> Option<gate::GateCall> {
    let service = ctx.app.connections()?;
    let call_ctx = gate::ToolCallContext {
        room: ctx.room,
        worker: ctx.worker,
        inbound_space: ctx.inbound_space,
    };
    gate::bind(service, tool, args, &call_ctx).await
}

/// Lists skipped sources for `routine` from `DependencyStore`.
///
/// # Errors
///
/// [`DbError`] when querying `dependency_links` fails.
pub(crate) async fn skipped_for_routine(
    store: &DependencyStore,
    routine: &str,
) -> Result<Vec<SkippedSource>, DbError> {
    let rows = store.skipped_by(routine).await?;
    Ok(dependencies::skipped(rows))
}

/// Adapts [`ConnectionService`] to `opensecond-plugin-messaging`'s `MailAuth` trait.
#[derive(Clone, Debug)]
pub struct KernelConnectionsMailAuth(pub ConnectionService);

impl crate::services::messaging::gmail::MailAuth for KernelConnectionsMailAuth {
    fn accounts(&self) -> BoxFuture<'_, Vec<String>> {
        Box::pin(self.0.mail_auth_accounts())
    }

    fn token<'a>(&'a self, account: &'a str) -> BoxFuture<'a, Result<String, String>> {
        Box::pin(self.0.mail_auth_token(account))
    }

    fn cursor<'a>(&'a self, account: &'a str) -> BoxFuture<'a, Option<String>> {
        Box::pin(self.0.mail_auth_cursor(account))
    }

    fn set_cursor<'a>(&'a self, account: &'a str, history: Option<&'a str>) -> BoxFuture<'a, ()> {
        Box::pin(self.0.mail_auth_set_cursor(account, history))
    }
}

/// Adapts [`ConnectionService`] to `opensecond-plugin-messaging`'s `SlackPoster` trait.
#[derive(Clone, Debug)]
pub struct KernelConnectionsSlackPoster(pub ConnectionService);

impl crate::services::messaging::slack::SlackPoster for KernelConnectionsSlackPoster {
    fn post<'a>(
        &'a self,
        short: &'a str,
        token: &'a str,
        channel: &'a str,
        text: &'a str,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(self.0.post_slack_message(short, token, channel, text))
    }
}

/// Adapts [`ConnectionService`] to `opensecond-plugin-messaging`'s `SendLedger` trait.
#[derive(Clone, Debug)]
pub struct KernelConnectionsSendLedger(pub ConnectionService);

impl crate::services::messaging::context::SendLedger for KernelConnectionsSendLedger {
    fn sent<'a>(
        &'a self,
        connection: &'a str,
        tool: &'a str,
        standing: bool,
        task: Option<i64>,
        error: Option<&'a str>,
    ) -> BoxFuture<'a, ()> {
        Box::pin(
            self.0
                .record_send_ledger(connection, tool, standing, task, error),
        )
    }
}

/// Cross-service host bridge bound to `Weak<Inner>` after `AppState::build`.
#[derive(Clone, Debug, Default)]
pub struct KernelConnectionHost {
    inner: Arc<OnceLock<Weak<Inner>>>,
}

impl KernelConnectionHost {
    /// Creates an unbound host port.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Binds a weak reference to `AppState`'s `Inner`.
    pub(crate) fn bind(&self, inner: Weak<Inner>) {
        drop(self.inner.set(inner));
    }

    fn app(&self) -> Option<AppState> {
        self.inner
            .get()
            .and_then(Weak::upgrade)
            .map(AppState::from_inner)
    }

    /// Updates an alert task for `app`, enforcing the strict `SessionTask` allowlist before
    /// auto-closing.
    ///
    /// # Errors
    ///
    /// Returns an error string when the target work item is not a `session_task` or persistence fails.
    pub async fn update_alert_task_for_app(
        app: &AppState,
        id: TaskId,
        update: AlertTaskUpdate,
    ) -> Result<(), String> {
        if update.done {
            let room_id = app.tasks().scope_of(id).await.map_err(|e| e.to_string())?;
            let item = app
                .work_items_store()
                .get(room_id)
                .await
                .map_err(|e| e.to_string())?;
            if !matches!(
                item.as_ref().map(|i| i.work_kind),
                Some(opensecond_core::work_item::WorkKind::SessionTask)
            ) {
                return Err(
                    "connection alert may only auto-close session_task work items".to_owned(),
                );
            }
            let now = app.clock().now();
            let _ = app
                .work_items_store()
                .record_evidence(
                    opensecond_db::RecordEvidenceInput {
                        thread_id: room_id,
                        kind: opensecond_core::work_item::EvidenceKind::Artifact,
                        external_uri: format!("opensecond://connections/alert/{}", id.get()),
                        external_id: Some(format!("connection_alert:{}", id.get())),
                        commit_sha: None,
                        state: opensecond_core::work_item::EvidenceState::Passed,
                        trust_level: opensecond_core::work_item::EvidenceTrustLevel::KernelObserved,
                        source_plugin: "connections".to_owned(),
                        payload_json: serde_json::json!({ "resolved": true }),
                        observed_at: now,
                        idempotency_key: Some(format!("connection_alert:done:{}", id.get())),
                        auto_advance: true,
                    },
                    now,
                )
                .await
                .map_err(|e| e.to_string())?;
            let _ = app
                .work_items_store()
                .transition_stage(
                    opensecond_db::TransitionStageInput {
                        thread_id: room_id,
                        to: opensecond_core::work_item::WorkStatus::Done,
                        actor: opensecond_core::work_item::WorkActor::human_owner("connections"),
                        reason: Some("Connection recovered".to_owned()),
                        manual_close: true,
                        idempotency_key: None,
                    },
                    now,
                )
                .await
                .map_err(|e| e.to_string())?;
        }
        let change = TaskChange {
            action: update.action,
            parked_until: update.parked_until,
            status: update.done.then_some(Status::Done),
            ..TaskChange::default()
        };
        if !change.is_empty() {
            app.tasks()
                .update(id, change, Who::Person, None)
                .await
                .map(drop)
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}

impl ConnectionHost for KernelConnectionHost {
    fn jisr_connections(&self) -> BoxFuture<'_, Vec<HostJisrConnection>> {
        Box::pin(async move {
            let Some(app) = self.app() else {
                return Vec::new();
            };
            let Some(plugin) = app.plugins().plugin_as::<JisrPlugin>(JISR_PLUGIN_ID) else {
                return Vec::new();
            };
            plugin
                .connections()
                .await
                .into_iter()
                .map(|c| HostJisrConnection {
                    meta: c.meta,
                    health: c.health,
                    token_configured: c.token_configured,
                })
                .collect()
        })
    }

    fn jisr_update_connection<'a>(
        &'a self,
        connection: &'a str,
        update: &'a (dyn Fn(&mut ConnectionMeta) + Send + Sync),
    ) -> BoxFuture<'a, Result<bool, String>> {
        Box::pin(async move {
            let Some(app) = self.app() else {
                return Ok(false);
            };
            let Some(plugin) = app.plugins().plugin_as::<JisrPlugin>(JISR_PLUGIN_ID) else {
                return Ok(false);
            };
            Ok(plugin
                .update_connection(connection, update)
                .await
                .map_err(|e| e.to_string())?
                .is_some())
        })
    }

    fn jisr_remove_connection<'a>(
        &'a self,
        connection: &'a str,
    ) -> BoxFuture<'a, Result<bool, String>> {
        Box::pin(async move {
            let Some(app) = self.app() else {
                return Ok(false);
            };
            let Some(plugin) = app.plugins().plugin_as::<JisrPlugin>(JISR_PLUGIN_ID) else {
                return Ok(false);
            };
            plugin
                .remove_connection(connection)
                .await
                .map_err(|e| e.to_string())
        })
    }

    fn provider_instances(&self) -> BoxFuture<'_, Vec<HostProviderInstance>> {
        Box::pin(async move {
            let Some(app) = self.app() else {
                return Vec::new();
            };
            app.providers()
                .page()
                .await
                .instances
                .into_iter()
                .map(|i| HostProviderInstance {
                    device: i.device,
                    id: i.id,
                    driver: i.driver.as_str().to_owned(),
                    label: i.label,
                    enabled: i.enabled,
                    limited_until: i.limited_until.map(|t| t.as_str().to_owned()),
                    auth: i.health.auth,
                    auth_detail: i.health.auth_detail,
                    error: i.health.error,
                    checked_at: i.health.checked_at.map(|t| t.as_str().to_owned()),
                })
                .collect()
        })
    }

    fn provider_patch<'a>(
        &'a self,
        device: &'a str,
        instance: &'a str,
        enabled: Option<bool>,
        label: Option<String>,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            let Some(app) = self.app() else {
                return Ok(());
            };
            let change = ProviderPatch {
                enabled,
                label,
                ..ProviderPatch::default()
            };
            app.providers()
                .change(device, instance, &change)
                .await
                .map(drop)
                .map_err(|e| e.to_string())
        })
    }

    fn pools_list(&self) -> BoxFuture<'_, Vec<HostPool>> {
        Box::pin(async move {
            let Some(app) = self.app() else {
                return Vec::new();
            };
            app.pools().list().await.map_or_default(|page| {
                page.pools
                    .into_iter()
                    .map(|p| HostPool {
                        id: p.id,
                        label: p.label,
                    })
                    .collect()
            })
        })
    }

    fn chrome_summary(&self) -> BoxFuture<'_, Result<Vec<HostChromeProfile>, String>> {
        Box::pin(async move {
            let Some(chrome) = self.app().and_then(|app| app.chrome().cloned()) else {
                return Ok(Vec::new());
            };
            Ok(chrome
                .summary()
                .await
                .map_err(|e| e.to_string())?
                .into_iter()
                .map(|p| HostChromeProfile {
                    id: p.id.get(),
                    label: p.label,
                    email: p.email,
                    connected: p.connected,
                    seen: p.seen.map(|t| t.as_str().to_owned()),
                })
                .collect())
        })
    }

    fn chrome_disconnect(&self, profile: i64) -> BoxFuture<'_, Result<bool, String>> {
        Box::pin(async move {
            let Some(chrome) = self.app().and_then(|app| app.chrome().cloned()) else {
                return Ok(false);
            };
            chrome.disconnect(profile).await.map_err(|e| e.to_string())
        })
    }

    fn chrome_connection_profile<'a>(
        &'a self,
        said: &'a str,
        task: Option<i64>,
    ) -> BoxFuture<'a, Option<i64>> {
        Box::pin(async move {
            let app = self.app()?;
            app.chrome()?.connection_profile(said, task).await
        })
    }

    fn mac_health(&self) -> BoxFuture<'_, HostMacHealth> {
        Box::pin(async move {
            let Some(mac) = self.app().and_then(|app| app.mac().cloned()) else {
                return HostMacHealth::NotSetUp;
            };
            match mac.helper().health().await {
                Err(crate::services::mac::MacError::NotSetUp) => HostMacHealth::NotSetUp,
                Ok(_) => HostMacHealth::Online,
                Err(_) => HostMacHealth::Offline,
            }
        })
    }

    fn gmail_error<'a>(&'a self, account: &'a str) -> BoxFuture<'a, Option<String>> {
        Box::pin(async move {
            let app = self.app()?;
            app.messaging()?.gmail().state(account).await.error
        })
    }

    fn slack_saved_workspaces(&self) -> BoxFuture<'_, Vec<String>> {
        Box::pin(async move {
            let Some(messaging) = self.app().and_then(|app| app.messaging().cloned()) else {
                return Vec::new();
            };
            messaging.slack().saved_workspaces().await
        })
    }

    fn whatsapp_connection(&self) -> BoxFuture<'_, HostWhatsAppConnection> {
        Box::pin(async move {
            let Some(messaging) = self.app().and_then(|app| app.messaging().cloned()) else {
                return HostWhatsAppConnection::default();
            };
            let w = messaging.whatsapp().connection().await;
            HostWhatsAppConnection {
                set_up: w.set_up,
                number: w.number,
                state: w.state,
                error: w.error,
            }
        })
    }

    fn switch_mcp_servers(&self) -> BoxFuture<'_, Vec<HostSwitchMcpServer>> {
        Box::pin(async move {
            let Some(app) = self.app() else {
                return Vec::new();
            };
            app.switches().page().await.map_or_default(|p| {
                p.mcp
                    .into_iter()
                    .map(|s| HostSwitchMcpServer {
                        name: s.name,
                        state: s.state.as_str().to_owned(),
                        error: s.error,
                        on: s.on,
                    })
                    .collect()
            })
        })
    }

    fn has_morning_brief_routine(&self) -> BoxFuture<'_, Result<bool, String>> {
        Box::pin(async move {
            let Some(routines) = self.app().and_then(|app| app.routines().cloned()) else {
                return Ok(false);
            };
            let list = routines.routines().await.map_err(|e| e.to_string())?;
            Ok(list.iter().any(|r| briefs::is_morning_brief(&r.what)))
        })
    }

    fn briefings_reads_calendar(&self) -> bool {
        let Some(app) = self.app() else {
            return false;
        };
        app.plugins()
            .plugin_as::<BriefingsPlugin>(BRIEFINGS_PLUGIN_ID)
            .is_some_and(BriefingsPlugin::is_initialized)
            && BRIEFINGS_MANIFEST.has_capability(Capability::ReadCalendar)
    }

    fn task_status(&self, id: TaskId) -> BoxFuture<'_, Option<Status>> {
        Box::pin(async move {
            let app = self.app()?;
            app.tasks().status_of(id).await.ok().flatten()
        })
    }

    fn create_alert_task(&self, spec: AlertTaskSpec) -> BoxFuture<'_, Result<TaskId, String>> {
        Box::pin(async move {
            let app = self.app().ok_or("app unavailable")?;
            let made = app
                .tasks()
                .create(
                    NewTask {
                        title: spec.title,
                        body: Some(spec.body),
                        owner: Some(Owner::Person),
                        priority: Some(spec.priority),
                        ..NewTask::default()
                    },
                    Who::Assistant,
                )
                .await
                .map_err(|e| e.to_string())?;
            if let Ok(room_id) = app.tasks().scope_of(made.id).await
                && let Err(err) = app
                    .work_items_store()
                    .set_work_kind(
                        room_id,
                        opensecond_core::work_item::WorkKind::SessionTask,
                        app.clock().now(),
                    )
                    .await
            {
                tracing::warn!(%err, %room_id, "failed to tag alert thread as session_task");
            }
            Ok(made.id)
        })
    }

    fn update_alert_task(
        &self,
        id: TaskId,
        update: AlertTaskUpdate,
    ) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            let app = self.app().ok_or("app unavailable")?;
            Box::pin(Self::update_alert_task_for_app(&app, id, update)).await
        })
    }

    fn note_alert_task<'a>(
        &'a self,
        id: TaskId,
        receipt: &'a str,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            let app = self.app().ok_or("app unavailable")?;
            app.tasks()
                .note(id, Who::Assistant, receipt, false)
                .await
                .map(drop)
                .map_err(|e| e.to_string())
        })
    }

    fn emit_task_live_snapshot(&self, task: TaskId) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            if let Some(app) = self.app() {
                app.tasks().emit_task_live_snapshot(task).await;
            }
        })
    }

    fn notify_onboarding_changed(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            if let Some(app) = self.app() {
                app.notify_onboarding_changed().await;
            }
        })
    }

    fn stopping(&self) -> CancellationToken {
        self.app()
            .map_or_else(CancellationToken::new, |app| app.stopping().clone())
    }
}

#[derive(Clone, Debug)]
struct KernelConnectionStorage(Database, Arc<KernelConnectionHost>);

#[expect(
    clippy::needless_pass_by_value,
    reason = "passed directly to Result::map_err"
)]
fn db_err(err: DbError) -> ConnectionStorageError {
    ConnectionStorageError(err.to_string())
}

fn db_subject(kind: SubjectKind) -> opensecond_db::SubjectKind {
    match kind {
        SubjectKind::Task => opensecond_db::SubjectKind::Task,
        SubjectKind::PlanStep => opensecond_db::SubjectKind::PlanStep,
        SubjectKind::Routine => opensecond_db::SubjectKind::Routine,
    }
}

fn plugin_subject(kind: opensecond_db::SubjectKind) -> SubjectKind {
    match kind {
        opensecond_db::SubjectKind::Task => SubjectKind::Task,
        opensecond_db::SubjectKind::PlanStep => SubjectKind::PlanStep,
        opensecond_db::SubjectKind::Routine => SubjectKind::Routine,
    }
}

fn plugin_origin(origin: opensecond_db::LinkOrigin) -> LinkOrigin {
    match origin {
        opensecond_db::LinkOrigin::Declared => LinkOrigin::Declared,
        opensecond_db::LinkOrigin::Observed => LinkOrigin::Observed,
    }
}

fn to_db_connector(c: &StoredConnector) -> opensecond_db::StoredConnector {
    opensecond_db::StoredConnector {
        id: c.id.clone(),
        connector: c.connector.clone(),
        account: c.account.clone(),
        label: c.label.clone(),
        config: c.config.clone(),
        auth: c.auth.clone(),
        tools_hash: c.tools_hash.clone(),
        tool_groups: c.tool_groups.clone(),
        last_ok_at: c.last_ok_at,
        failures: c.failures,
        last_error: c.last_error.clone(),
        created_at: c.created_at,
    }
}

fn from_db_connector(c: opensecond_db::StoredConnector) -> StoredConnector {
    StoredConnector {
        id: c.id,
        connector: c.connector,
        account: c.account,
        label: c.label,
        config: c.config,
        auth: c.auth,
        tools_hash: c.tools_hash,
        tool_groups: c.tool_groups,
        last_ok_at: c.last_ok_at,
        failures: c.failures,
        last_error: c.last_error,
        created_at: c.created_at,
    }
}

fn to_db_state(s: &StoredConnectionState) -> opensecond_db::StoredConnectionState {
    opensecond_db::StoredConnectionState {
        connection_id: s.connection_id.clone(),
        label: s.label.clone(),
        paused_at: s.paused_at,
        paused_by: s.paused_by.clone(),
        snoozed_until: s.snoozed_until,
        scope: s.scope.clone(),
    }
}

fn from_db_state(s: opensecond_db::StoredConnectionState) -> StoredConnectionState {
    StoredConnectionState {
        connection_id: s.connection_id,
        label: s.label,
        paused_at: s.paused_at,
        paused_by: s.paused_by,
        snoozed_until: s.snoozed_until,
        scope: s.scope,
    }
}

fn to_db_routing(r: &StoredConnectorRouting) -> opensecond_db::StoredConnectorRouting {
    opensecond_db::StoredConnectorRouting {
        connector: r.connector.clone(),
        priority_order: r.priority_order.clone(),
        reply_uses_original: r.reply_uses_original,
        project_defaults: r.project_defaults.clone(),
        when_unsure: r.when_unsure.clone(),
        updated_at: r.updated_at,
    }
}

fn from_db_routing(r: opensecond_db::StoredConnectorRouting) -> StoredConnectorRouting {
    StoredConnectorRouting {
        connector: r.connector,
        priority_order: r.priority_order,
        reply_uses_original: r.reply_uses_original,
        project_defaults: r.project_defaults,
        when_unsure: r.when_unsure,
        updated_at: r.updated_at,
    }
}

fn to_db_ledger(e: &LedgerEntry) -> opensecond_db::LedgerEntry {
    opensecond_db::LedgerEntry {
        at: e.at,
        connection_id: e.connection_id.clone(),
        kind: e.kind.clone(),
        action_group: e.action_group.clone(),
        tool: e.tool.clone(),
        space_id: e.space_id.clone(),
        scope_id: e.scope_id.clone(),
        task_id: e.task_id.clone(),
        agent_id: e.agent_id.clone(),
        inbound_client: e.inbound_client.clone(),
        decision: e.decision.clone(),
        approval_id: e.approval_id.clone(),
        standing_ok: e.standing_ok,
        as_owner: e.as_owner,
        outcome: e.outcome.clone(),
        error: e.error.clone(),
        payload_digest: e.payload_digest.clone(),
    }
}

fn from_db_ledger(e: opensecond_db::LedgerEntry) -> LedgerEntry {
    LedgerEntry {
        at: e.at,
        connection_id: e.connection_id,
        kind: e.kind,
        action_group: e.action_group,
        tool: e.tool,
        space_id: e.space_id,
        scope_id: e.scope_id,
        task_id: e.task_id,
        agent_id: e.agent_id,
        inbound_client: e.inbound_client,
        decision: e.decision,
        approval_id: e.approval_id,
        standing_ok: e.standing_ok,
        as_owner: e.as_owner,
        outcome: e.outcome,
        error: e.error,
        payload_digest: e.payload_digest,
    }
}

fn from_db_link(l: opensecond_db::DependencyLink) -> DependencyLink {
    DependencyLink {
        subject_kind: plugin_subject(l.subject_kind),
        subject_id: l.subject_id,
        connection_id: l.connection_id,
        capability: l.capability,
        origin: plugin_origin(l.origin),
        created_at: l.created_at,
        last_used_at: l.last_used_at,
    }
}

fn to_db_outage(o: &ConnectionOutage) -> opensecond_db::ConnectionOutage {
    opensecond_db::ConnectionOutage {
        connection_id: o.connection_id.clone(),
        reason: o.reason.clone(),
        label: o.label.clone(),
        since: o.since,
        alert_task: o.alert_task,
        alert_snoozed: o.alert_snoozed,
    }
}

fn from_db_outage(o: opensecond_db::ConnectionOutage) -> ConnectionOutage {
    ConnectionOutage {
        connection_id: o.connection_id,
        reason: o.reason,
        label: o.label,
        since: o.since,
        alert_task: o.alert_task,
        alert_snoozed: o.alert_snoozed,
    }
}

fn from_db_plan(plan: opensecond_db::StoredPlan) -> TaskPlanRecord {
    TaskPlanRecord {
        steps: plan
            .steps
            .into_iter()
            .map(|s| PlanStepRecord {
                id: s.id,
                parent: s.parent,
                title: s.title,
                state: s.state,
                blocked_reason: s.blocked_reason,
            })
            .collect(),
    }
}

fn from_db_inbound(c: opensecond_db::InboundClient) -> InboundClient {
    InboundClient {
        id: c.id,
        name: c.name,
        client_id: c.client_id,
        spaces: c.spaces,
        scopes: c.scopes,
        created_at: c.created_at,
        last_used_at: c.last_used_at,
        revoked_at: c.revoked_at,
    }
}

fn from_db_request(r: opensecond_db::ConnectorRequest) -> ConnectorRequest {
    ConnectorRequest {
        id: r.id,
        name: r.name,
        url: r.url,
        notes: r.notes,
        category: r.category,
        status: r.status,
        created_at: r.created_at,
        updated_at: r.updated_at,
    }
}

impl ConnectionStorage for KernelConnectionStorage {
    fn bindings(&self) -> BoxFuture<'_, Result<Vec<(String, SpaceId)>, ConnectionStorageError>> {
        Box::pin(async move { self.0.connections().bindings().await.map_err(db_err) })
    }

    fn set_bindings<'a>(
        &'a self,
        object: &'a str,
        spaces: &'a [SpaceId],
        at: Timestamp,
    ) -> BoxFuture<'a, Result<(), ConnectionStorageError>> {
        Box::pin(async move {
            self.0
                .connections()
                .set_bindings(object, spaces, at)
                .await
                .map_err(db_err)
        })
    }

    fn policies(&self) -> BoxFuture<'_, Result<Vec<StoredPolicy>, ConnectionStorageError>> {
        Box::pin(async move {
            Ok(self
                .0
                .connections()
                .policies()
                .await
                .map_err(db_err)?
                .into_iter()
                .map(|p| StoredPolicy {
                    connection_id: p.connection_id,
                    action_group: p.action_group,
                    policy: p.policy,
                    rule: p.rule,
                    updated_at: p.updated_at,
                })
                .collect())
        })
    }

    fn set_policy<'a>(
        &'a self,
        policy: &'a StoredPolicy,
    ) -> BoxFuture<'a, Result<(), ConnectionStorageError>> {
        Box::pin(async move {
            self.0
                .connections()
                .set_policy(&opensecond_db::StoredPolicy {
                    connection_id: policy.connection_id.clone(),
                    action_group: policy.action_group.clone(),
                    policy: policy.policy.clone(),
                    rule: policy.rule.clone(),
                    updated_at: policy.updated_at,
                })
                .await
                .map_err(db_err)
        })
    }

    fn states(&self) -> BoxFuture<'_, Result<Vec<StoredConnectionState>, ConnectionStorageError>> {
        Box::pin(async move {
            Ok(self
                .0
                .connections()
                .states()
                .await
                .map_err(db_err)?
                .into_iter()
                .map(from_db_state)
                .collect())
        })
    }

    fn state<'a>(
        &'a self,
        connection_id: &'a str,
    ) -> BoxFuture<'a, Result<Option<StoredConnectionState>, ConnectionStorageError>> {
        Box::pin(async move {
            Ok(self
                .0
                .connections()
                .state(connection_id)
                .await
                .map_err(db_err)?
                .map(from_db_state))
        })
    }

    fn put_state<'a>(
        &'a self,
        state: &'a StoredConnectionState,
        at: Timestamp,
    ) -> BoxFuture<'a, Result<(), ConnectionStorageError>> {
        Box::pin(async move {
            self.0
                .connections()
                .put_state(&to_db_state(state), at)
                .await
                .map_err(db_err)
        })
    }

    fn forget<'a>(
        &'a self,
        connection_id: &'a str,
        object: &'a str,
    ) -> BoxFuture<'a, Result<(), ConnectionStorageError>> {
        Box::pin(async move {
            self.0
                .connections()
                .forget(connection_id, object)
                .await
                .map_err(db_err)
        })
    }

    fn connector_routing<'a>(
        &'a self,
        connector: &'a str,
    ) -> BoxFuture<'a, Result<Option<StoredConnectorRouting>, ConnectionStorageError>> {
        Box::pin(async move {
            Ok(self
                .0
                .connections()
                .connector_routing(connector)
                .await
                .map_err(db_err)?
                .map(from_db_routing))
        })
    }

    fn put_connector_routing<'a>(
        &'a self,
        routing: &'a StoredConnectorRouting,
        at: Timestamp,
    ) -> BoxFuture<'a, Result<(), ConnectionStorageError>> {
        Box::pin(async move {
            self.0
                .connections()
                .put_connector_routing(&to_db_routing(routing), at)
                .await
                .map_err(db_err)
        })
    }

    fn append_ledger<'a>(
        &'a self,
        entry: &'a LedgerEntry,
    ) -> BoxFuture<'a, Result<i64, ConnectionStorageError>> {
        Box::pin(async move {
            self.0
                .connections()
                .append(&to_db_ledger(entry))
                .await
                .map_err(db_err)
        })
    }

    fn ledger<'a>(
        &'a self,
        connection_id: &'a str,
        before: Option<i64>,
        limit: u64,
    ) -> BoxFuture<'a, Result<Vec<LedgerRow>, ConnectionStorageError>> {
        Box::pin(async move {
            Ok(self
                .0
                .connections()
                .ledger(connection_id, before, limit)
                .await
                .map_err(db_err)?
                .into_iter()
                .map(|row| LedgerRow {
                    id: row.id,
                    entry: from_db_ledger(row.entry),
                })
                .collect())
        })
    }

    fn counts_since(
        &self,
        since: Timestamp,
    ) -> BoxFuture<'_, Result<LedgerCounts, ConnectionStorageError>> {
        Box::pin(async move {
            let counts = self
                .0
                .connections()
                .counts_since(since)
                .await
                .map_err(db_err)?;
            Ok(LedgerCounts {
                actions: counts.actions,
                sent_without_ok: counts.sent_without_ok,
                sent_under_standing_ok: counts.sent_under_standing_ok,
            })
        })
    }

    fn decisions_in_space<'a>(
        &'a self,
        space_id: &'a str,
        since: Timestamp,
    ) -> BoxFuture<'a, Result<Vec<(String, String)>, ConnectionStorageError>> {
        Box::pin(async move {
            self.0
                .connections()
                .decisions_in_space(space_id, since)
                .await
                .map_err(db_err)
        })
    }

    fn actions_by_connection(
        &self,
        since: Timestamp,
    ) -> BoxFuture<'_, Result<BTreeMap<String, u64>, ConnectionStorageError>> {
        Box::pin(async move {
            self.0
                .connections()
                .actions_by_connection(since)
                .await
                .map_err(db_err)
        })
    }

    fn connector_list(
        &self,
    ) -> BoxFuture<'_, Result<Vec<StoredConnector>, ConnectionStorageError>> {
        Box::pin(async move {
            Ok(self
                .0
                .connectors()
                .list()
                .await
                .map_err(db_err)?
                .into_iter()
                .map(from_db_connector)
                .collect())
        })
    }

    fn connector_get<'a>(
        &'a self,
        id: &'a str,
    ) -> BoxFuture<'a, Result<Option<StoredConnector>, ConnectionStorageError>> {
        Box::pin(async move {
            Ok(self
                .0
                .connectors()
                .get(id)
                .await
                .map_err(db_err)?
                .map(from_db_connector))
        })
    }

    fn connector_put<'a>(
        &'a self,
        connector: &'a StoredConnector,
        now: Timestamp,
    ) -> BoxFuture<'a, Result<(), ConnectionStorageError>> {
        Box::pin(async move {
            self.0
                .connectors()
                .put(&to_db_connector(connector), now)
                .await
                .map_err(db_err)
        })
    }

    fn connector_delete<'a>(
        &'a self,
        id: &'a str,
    ) -> BoxFuture<'a, Result<bool, ConnectionStorageError>> {
        Box::pin(async move { self.0.connectors().delete(id).await.map_err(db_err) })
    }

    fn connector_secret<'a>(
        &'a self,
        connection: &'a str,
        name: &'a str,
    ) -> BoxFuture<'a, Result<Option<String>, ConnectionStorageError>> {
        Box::pin(async move {
            self.0
                .connectors()
                .secret(connection, name)
                .await
                .map_err(db_err)
        })
    }

    fn connector_put_secret<'a>(
        &'a self,
        connection: &'a str,
        name: &'a str,
        value: &'a str,
        now: Timestamp,
    ) -> BoxFuture<'a, Result<(), ConnectionStorageError>> {
        Box::pin(async move {
            self.0
                .connectors()
                .put_secret(connection, name, value, now)
                .await
                .map_err(db_err)
        })
    }

    fn connector_delete_secret<'a>(
        &'a self,
        connection: &'a str,
        name: &'a str,
    ) -> BoxFuture<'a, Result<bool, ConnectionStorageError>> {
        Box::pin(async move {
            self.0
                .connectors()
                .delete_secret(connection, name)
                .await
                .map_err(db_err)
        })
    }

    fn connector_secret_names<'a>(
        &'a self,
        connection: &'a str,
    ) -> BoxFuture<'a, Result<Vec<String>, ConnectionStorageError>> {
        Box::pin(async move {
            self.0
                .connectors()
                .secret_names(connection)
                .await
                .map_err(db_err)
        })
    }

    fn connector_cursor<'a>(
        &'a self,
        connection: &'a str,
    ) -> BoxFuture<'a, Result<Option<String>, ConnectionStorageError>> {
        Box::pin(async move { self.0.connectors().cursor(connection).await.map_err(db_err) })
    }

    fn connector_put_cursor<'a>(
        &'a self,
        connection: &'a str,
        cursor: &'a str,
        now: Timestamp,
    ) -> BoxFuture<'a, Result<(), ConnectionStorageError>> {
        Box::pin(async move {
            self.0
                .connectors()
                .put_cursor(connection, cursor, now)
                .await
                .map_err(db_err)
        })
    }

    fn connector_delete_cursor<'a>(
        &'a self,
        connection: &'a str,
    ) -> BoxFuture<'a, Result<bool, ConnectionStorageError>> {
        Box::pin(async move {
            self.0
                .connectors()
                .delete_cursor(connection)
                .await
                .map_err(db_err)
        })
    }

    fn spaces_list(&self) -> BoxFuture<'_, Result<Vec<Space>, ConnectionStorageError>> {
        Box::pin(async move { self.0.spaces().list().await.map_err(db_err) })
    }

    fn space_get(
        &self,
        id: SpaceId,
    ) -> BoxFuture<'_, Result<Option<Space>, ConnectionStorageError>> {
        Box::pin(async move { self.0.spaces().get(id).await.map_err(db_err) })
    }

    fn space_create<'a>(
        &'a self,
        new: &'a NewSpace,
        at: Timestamp,
    ) -> BoxFuture<'a, Result<Space, ConnectionStorageError>> {
        Box::pin(async move {
            let space = self
                .0
                .spaces()
                .create(
                    &opensecond_db::NewSpace {
                        name: new.name.clone(),
                        slug: new.slug.clone(),
                        description: new.description.clone(),
                        accent: new.accent.clone(),
                        default_model: new.default_model.clone(),
                    },
                    at,
                )
                .await
                .map_err(db_err)?;
            if let Some(app) = self.1.app() {
                app.sync()
                    .publish_space(space.id, Some(space.clone()), false)
                    .await;
            }
            Ok(space)
        })
    }

    fn space_update<'a>(
        &'a self,
        id: SpaceId,
        change: &'a SpaceChange,
    ) -> BoxFuture<'a, Result<Option<Space>, ConnectionStorageError>> {
        Box::pin(async move {
            let updated = self
                .0
                .spaces()
                .update(
                    id,
                    &opensecond_db::SpaceChange {
                        name: change.name.clone(),
                        slug: change.slug.clone(),
                        description: change.description.clone(),
                        accent: change.accent.clone(),
                        default_model: change.default_model.clone(),
                    },
                )
                .await
                .map_err(db_err)?;
            if let Some(space) = updated.as_ref()
                && let Some(app) = self.1.app()
            {
                app.sync()
                    .publish_space(id, Some(space.clone()), false)
                    .await;
            }
            Ok(updated)
        })
    }

    fn space_delete(&self, id: SpaceId) -> BoxFuture<'_, Result<bool, SpaceRemoval>> {
        Box::pin(async move {
            let deleted = self.0.spaces().delete(id).await.map_err(|err| match err {
                opensecond_db::SpaceRemoval::Personal => SpaceRemoval::Personal,
                opensecond_db::SpaceRemoval::HasRooms(n) => SpaceRemoval::HasRooms(n),
                opensecond_db::SpaceRemoval::HasAgents(n) => SpaceRemoval::HasAgents(n),
                opensecond_db::SpaceRemoval::Db(e) => SpaceRemoval::Storage(db_err(e)),
                other => SpaceRemoval::Storage(ConnectionStorageError(other.to_string())),
            })?;
            if deleted && let Some(app) = self.1.app() {
                app.sync().publish_space(id, None, true).await;
            }
            Ok(deleted)
        })
    }

    fn room_names_in(
        &self,
        space: SpaceId,
    ) -> BoxFuture<'_, Result<Vec<String>, ConnectionStorageError>> {
        Box::pin(async move { self.0.scopes().room_names_in(space).await.map_err(db_err) })
    }

    fn scopes_all_meta(&self) -> BoxFuture<'_, Result<Vec<ScopeMeta>, ConnectionStorageError>> {
        Box::pin(async move { self.0.scopes().all_meta().await.map_err(db_err) })
    }

    fn scope_meta(
        &self,
        room: RoomId,
    ) -> BoxFuture<'_, Result<Option<ScopeMeta>, ConnectionStorageError>> {
        Box::pin(async move { self.0.scopes().meta(room).await.map_err(db_err) })
    }

    fn dep_observe<'a>(
        &'a self,
        subject_kind: SubjectKind,
        subject_id: &'a str,
        connection_id: &'a str,
        capability: &'a str,
        at: Timestamp,
    ) -> BoxFuture<'a, Result<(), ConnectionStorageError>> {
        Box::pin(async move {
            self.0
                .dependencies()
                .observe(
                    db_subject(subject_kind),
                    subject_id,
                    connection_id,
                    capability,
                    at,
                )
                .await
                .map_err(db_err)
        })
    }

    fn dep_declare<'a>(
        &'a self,
        subject_kind: SubjectKind,
        subject_id: &'a str,
        wanted: &'a BTreeSet<(String, String)>,
        at: Timestamp,
    ) -> BoxFuture<'a, Result<(), ConnectionStorageError>> {
        Box::pin(async move {
            self.0
                .dependencies()
                .declare(db_subject(subject_kind), subject_id, wanted, at)
                .await
                .map(drop)
                .map_err(db_err)
        })
    }

    fn dep_links(&self) -> BoxFuture<'_, Result<Vec<DependencyLink>, ConnectionStorageError>> {
        Box::pin(async move {
            Ok(self
                .0
                .dependencies()
                .links()
                .await
                .map_err(db_err)?
                .into_iter()
                .map(from_db_link)
                .collect())
        })
    }

    fn dep_links_to<'a>(
        &'a self,
        connection_id: &'a str,
    ) -> BoxFuture<'a, Result<Vec<DependencyLink>, ConnectionStorageError>> {
        Box::pin(async move {
            Ok(self
                .0
                .dependencies()
                .links_to(connection_id)
                .await
                .map_err(db_err)?
                .into_iter()
                .map(from_db_link)
                .collect())
        })
    }

    fn dep_forget_connection<'a>(
        &'a self,
        connection_id: &'a str,
    ) -> BoxFuture<'a, Result<(), ConnectionStorageError>> {
        Box::pin(async move {
            self.0
                .dependencies()
                .forget_connection(connection_id)
                .await
                .map_err(db_err)
        })
    }

    fn dep_outages(&self) -> BoxFuture<'_, Result<Vec<ConnectionOutage>, ConnectionStorageError>> {
        Box::pin(async move {
            Ok(self
                .0
                .dependencies()
                .outages()
                .await
                .map_err(db_err)?
                .into_iter()
                .map(from_db_outage)
                .collect())
        })
    }

    fn dep_outage<'a>(
        &'a self,
        connection_id: &'a str,
    ) -> BoxFuture<'a, Result<Option<ConnectionOutage>, ConnectionStorageError>> {
        Box::pin(async move {
            Ok(self
                .0
                .dependencies()
                .outage(connection_id)
                .await
                .map_err(db_err)?
                .map(from_db_outage))
        })
    }

    fn dep_put_outage<'a>(
        &'a self,
        outage: &'a ConnectionOutage,
    ) -> BoxFuture<'a, Result<(), ConnectionStorageError>> {
        Box::pin(async move {
            self.0
                .dependencies()
                .put_outage(&to_db_outage(outage))
                .await
                .map_err(db_err)
        })
    }

    fn dep_end_outage<'a>(
        &'a self,
        connection_id: &'a str,
    ) -> BoxFuture<'a, Result<bool, ConnectionStorageError>> {
        Box::pin(async move {
            self.0
                .dependencies()
                .end_outage(connection_id)
                .await
                .map_err(db_err)
        })
    }

    fn task_get(
        &self,
        id: TaskId,
    ) -> BoxFuture<'_, Result<Option<TaskSummaryRecord>, ConnectionStorageError>> {
        Box::pin(async move {
            Ok(self
                .0
                .tasks()
                .get(id)
                .await
                .map_err(db_err)?
                .map(|t| TaskSummaryRecord {
                    key: t.key(),
                    title: t.title,
                    status: t.status,
                }))
        })
    }

    fn task_plan(
        &self,
        id: TaskId,
    ) -> BoxFuture<'_, Result<Option<TaskPlanRecord>, ConnectionStorageError>> {
        Box::pin(async move {
            Ok(self
                .0
                .tasks()
                .plan(id)
                .await
                .map_err(db_err)?
                .map(from_db_plan))
        })
    }

    fn task_plans<'a>(
        &'a self,
        ids: &'a [TaskId],
    ) -> BoxFuture<'a, Result<BTreeMap<TaskId, TaskPlanRecord>, ConnectionStorageError>> {
        Box::pin(async move {
            Ok(self
                .0
                .tasks()
                .plans(ids)
                .await
                .map_err(db_err)?
                .into_iter()
                .map(|(k, v)| (k, from_db_plan(v)))
                .collect())
        })
    }

    fn tasks_open_among<'a>(
        &'a self,
        ids: &'a [TaskId],
    ) -> BoxFuture<'a, Result<Vec<TaskId>, ConnectionStorageError>> {
        Box::pin(async move { self.0.tasks().open_among(ids).await.map_err(db_err) })
    }

    fn tasks_blocked_for<'a>(
        &'a self,
        reason: &'a str,
    ) -> BoxFuture<'a, Result<Vec<(TaskId, Vec<StepId>)>, ConnectionStorageError>> {
        Box::pin(async move { self.0.tasks().blocked_for(reason).await.map_err(db_err) })
    }

    fn task_block_steps<'a>(
        &'a self,
        task: TaskId,
        steps: &'a BTreeSet<StepId>,
        reason: &'a str,
        note: &'a str,
        now: Timestamp,
    ) -> BoxFuture<'a, Result<Vec<StepId>, ConnectionStorageError>> {
        Box::pin(async move {
            self.0
                .tasks()
                .block_steps(task, steps, reason, note, now)
                .await
                .map_err(db_err)
        })
    }

    fn task_resume_steps<'a>(
        &'a self,
        task: TaskId,
        reason: &'a str,
        now: Timestamp,
    ) -> BoxFuture<'a, Result<Vec<StepId>, ConnectionStorageError>> {
        Box::pin(async move {
            self.0
                .tasks()
                .resume_steps(task, reason, now)
                .await
                .map_err(db_err)
        })
    }

    fn inbound_create<'a>(
        &'a self,
        new: &'a NewInboundClient,
        at: Timestamp,
    ) -> BoxFuture<'a, Result<InboundClient, ConnectionStorageError>> {
        Box::pin(async move {
            self.0
                .inbound_clients()
                .create(
                    &opensecond_db::NewInboundClient {
                        name: new.name.clone(),
                        client_id: new.client_id.clone(),
                        spaces: new.spaces.clone(),
                        scopes: new.scopes.clone(),
                        token_hash: new.token_hash.clone(),
                    },
                    at,
                )
                .await
                .map(from_db_inbound)
                .map_err(db_err)
        })
    }

    fn inbound_list(&self) -> BoxFuture<'_, Result<Vec<InboundClient>, ConnectionStorageError>> {
        Box::pin(async move {
            Ok(self
                .0
                .inbound_clients()
                .list()
                .await
                .map_err(db_err)?
                .into_iter()
                .map(from_db_inbound)
                .collect())
        })
    }

    fn inbound_by_token_hash<'a>(
        &'a self,
        token_hash: &'a str,
    ) -> BoxFuture<'a, Result<Option<InboundClient>, ConnectionStorageError>> {
        Box::pin(async move {
            Ok(self
                .0
                .inbound_clients()
                .by_token_hash(token_hash)
                .await
                .map_err(db_err)?
                .map(from_db_inbound))
        })
    }

    fn inbound_touch(
        &self,
        id: i64,
        at: Timestamp,
    ) -> BoxFuture<'_, Result<(), ConnectionStorageError>> {
        Box::pin(async move { self.0.inbound_clients().touch(id, at).await.map_err(db_err) })
    }

    fn inbound_revoke(
        &self,
        id: i64,
        at: Timestamp,
    ) -> BoxFuture<'_, Result<bool, ConnectionStorageError>> {
        Box::pin(async move {
            self.0
                .inbound_clients()
                .revoke(id, at)
                .await
                .map_err(db_err)
        })
    }

    fn request_create<'a>(
        &'a self,
        new: &'a NewConnectorRequest,
        at: Timestamp,
    ) -> BoxFuture<'a, Result<ConnectorRequest, ConnectionStorageError>> {
        Box::pin(async move {
            self.0
                .connector_requests()
                .create(
                    &opensecond_db::NewConnectorRequest {
                        name: new.name.clone(),
                        url: new.url.clone(),
                        notes: new.notes.clone(),
                        category: new.category.clone(),
                    },
                    at,
                )
                .await
                .map(from_db_request)
                .map_err(db_err)
        })
    }

    fn request_list(&self) -> BoxFuture<'_, Result<Vec<ConnectorRequest>, ConnectionStorageError>> {
        Box::pin(async move {
            Ok(self
                .0
                .connector_requests()
                .list()
                .await
                .map_err(db_err)?
                .into_iter()
                .map(from_db_request)
                .collect())
        })
    }

    fn request_delete(&self, id: i64) -> BoxFuture<'_, Result<bool, ConnectionStorageError>> {
        Box::pin(async move { self.0.connector_requests().delete(id).await.map_err(db_err) })
    }

    fn legacy_gmail_accounts(
        &self,
    ) -> BoxFuture<'_, Result<BTreeMap<String, LegacyMailAccount>, ConnectionStorageError>> {
        Box::pin(async move {
            self.0
                .settings()
                .get_or(&GMAIL_ACCOUNTS, BTreeMap::new())
                .await
                .map_err(db_err)
        })
    }

    fn external_memory_settings(
        &self,
    ) -> BoxFuture<'_, Result<ExternalMemorySettings, ConnectionStorageError>> {
        Box::pin(async move {
            self.0
                .settings()
                .external_memory_settings()
                .await
                .map_err(db_err)
        })
    }

    fn set_external_memory_settings<'a>(
        &'a self,
        settings: &'a ExternalMemorySettings,
    ) -> BoxFuture<'a, Result<(), ConnectionStorageError>> {
        Box::pin(async move {
            self.0
                .settings()
                .set_external_memory_settings(settings)
                .await
                .map_err(db_err)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_gated_tool_is_a_tool_the_sessions_get() {
        let mut names = BTreeSet::new();
        for tool in crate::mcp::tools::room_tools().iter() {
            names.insert(tool.name().to_owned());
        }
        for plugin in crate::plugins::builtin_plugins() {
            let mut registrar = opensecond_plugin_sdk::PluginToolRegistrar::new(plugin.manifest());
            plugin.register_tools(&mut registrar).unwrap();
            for entry in registrar.into_tools() {
                if entry
                    .scopes
                    .contains(&opensecond_plugin_sdk::ToolScope::Room)
                {
                    names.insert(entry.tool.name().to_owned());
                }
            }
        }
        for name in gate::GATED {
            match name.strip_suffix('*') {
                Some(prefix) => {
                    assert!(names.iter().any(|t| t.starts_with(prefix)), "{name}");
                }
                None => assert!(names.contains(name), "{name}"),
            }
        }
    }
}
