//! Built-in Onboarding microkernel plugin (`opensecond-plugin-onboarding`).
//!
//! Owns persisted step overrides (`plugin_onboarding_state`), live 9-step First Steps evaluation
//! over `WorkspaceReadinessReader`, zero-LLM guided chat turns in `# Main`, `/api/onboarding/*`
//! HTTP routes, `onboarding_changed` events, the 2-line `before_turn_context` hook (0 bytes once
//! dismissed or completed), the one-time `on_task_event` `how_tasks_work` card, and the room-scoped
//! `show_onboarding_card` MCP tool.

mod cards;
mod evaluate;
mod hooks;
mod routes;
mod service;
mod store;
mod tools;

use std::any::Any;
use std::borrow::Cow;
use std::sync::Arc;

use futures_util::future::BoxFuture;
use opensecond_api::paths;
use opensecond_plugin_sdk::{
    BeforeTurnContextHook, Capability, HookKind, HookRegistrar, MigrationMeta, OnTaskEventHook,
    OpenSecondPlugin, PluginContext, PluginError, PluginHealth, PluginManifest, PluginMigration,
    PluginRouter, PluginSlotKind, PluginToolRegistrar, UiSlotDecl,
};

use crate::hooks::OnboardingHooks;
use crate::service::OnboardingService;
use crate::tools::ShowOnboardingCardTool;

/// Canonical plugin identifier for Onboarding (`plugin_onboarding_state` table).
pub const ONBOARDING_PLUGIN_ID: &str = "onboarding";

const ONBOARDING_CAPABILITIES: &[Capability] = &[
    Capability::ReadTasks,
    Capability::InjectTurnContext,
    Capability::RegisterTools,
    Capability::RegisterRoutes,
    Capability::EmitEvents,
    Capability::PluginStorage,
];

const ONBOARDING_HOOKS: &[HookKind] = &[HookKind::BeforeTurnContext, HookKind::OnTaskEvent];

const ONBOARDING_MIGRATIONS: &[MigrationMeta] = &[MigrationMeta {
    version: 1,
    name: Cow::Borrowed("onboarding_state"),
}];

const ONBOARDING_UI_SLOTS: &[UiSlotDecl] = &[UiSlotDecl {
    slot: PluginSlotKind::SidebarSection,
    slot_id: Cow::Borrowed("onboarding-first-steps"),
    title: Cow::Borrowed("First Steps"),
    description: Some(Cow::Borrowed(
        "Live 9-step workspace onboarding progress and guided chat setup cards.",
    )),
    route: Some(Cow::Borrowed(paths::ONBOARDING)),
    priority: 10,
}];

/// Static manifest declared by [`OnboardingPlugin`].
pub const ONBOARDING_MANIFEST: PluginManifest = PluginManifest {
    id: Cow::Borrowed(ONBOARDING_PLUGIN_ID),
    name: Cow::Borrowed("Onboarding"),
    version: Cow::Borrowed("0.1.0"),
    description: Cow::Borrowed(
        "Live 9-step First Steps checklist, zero-LLM guided chat turns, structured MessageBlock \
         cards, and onboarding assistant hooks.",
    ),
    capabilities: Cow::Borrowed(ONBOARDING_CAPABILITIES),
    hooks: Cow::Borrowed(ONBOARDING_HOOKS),
    migrations: Cow::Borrowed(ONBOARDING_MIGRATIONS),
    ui_slots: Cow::Borrowed(ONBOARDING_UI_SLOTS),
    settings_schema: None,
    default_enabled: true,
};

/// Built-in Onboarding microkernel plugin.
#[derive(Clone, Debug, Default)]
pub struct OnboardingPlugin {
    service: OnboardingService,
}

impl OnboardingPlugin {
    /// Creates a new uninitialized [`OnboardingPlugin`].
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Re-evaluates live readiness and emits `onboarding_changed` when step status, counts, or
    /// stage transitioned since the previous observation.
    ///
    /// # Errors
    ///
    /// [`PluginError`] if the plugin is not initialized or reading workspace state fails.
    pub async fn notify_readiness_changed(&self) -> Result<(), PluginError> {
        drop(self.service.notify_readiness_changed().await?);
        Ok(())
    }
}

impl OpenSecondPlugin for OnboardingPlugin {
    fn manifest(&self) -> &PluginManifest {
        &ONBOARDING_MANIFEST
    }

    fn migrations(&self) -> Vec<PluginMigration> {
        vec![PluginMigration::named(
            1,
            "onboarding_state",
            include_str!("../migrations/0001_onboarding_state.sql"),
        )]
    }

    fn init<'a>(&'a self, ctx: &'a PluginContext) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move { self.service.init(ctx) })
    }

    fn register_tools(&self, registry: &mut PluginToolRegistrar<'_>) -> Result<(), PluginError> {
        registry.register_room_tool(ShowOnboardingCardTool::new(self.service.clone()))
    }

    fn route_prefix(&self) -> Option<&'static str> {
        Some(paths::ONBOARDING)
    }

    fn register_routes(&self, router: PluginRouter) -> PluginRouter {
        router.merge(routes::router(self.service.clone()))
    }

    fn register_hooks(&self, hooks: &mut HookRegistrar<'_>) -> Result<(), PluginError> {
        let handler = Arc::new(OnboardingHooks::new(self.service.clone()));
        hooks.on_before_turn_context(Arc::clone(&handler) as Arc<dyn BeforeTurnContextHook>)?;
        hooks.on_task_event(handler as Arc<dyn OnTaskEventHook>)?;
        Ok(())
    }

    fn health(&self) -> BoxFuture<'_, PluginHealth> {
        Box::pin(async move { self.service.health() })
    }

    fn as_any(&self) -> Option<&dyn Any> {
        Some(self)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    use axum::Router;
    use axum::body::Body;
    use axum::http::{Method, Request, StatusCode};
    use futures_util::future::BoxFuture;
    use http_body_util::BodyExt as _;
    use opensecond_api::chat::{ChatMessage, MessageBlock};
    use opensecond_api::ids::MessageId as ApiMessageId;
    use opensecond_api::onboarding::{
        HostingMode, OnboardingOpenStepResponse, OnboardingSeedResponse, OnboardingStage,
        OnboardingStateResponse, OnboardingStepId, OnboardingStepOpenMode, OnboardingStepStatus,
    };
    use opensecond_api::time::Timestamp as ApiTimestamp;
    use opensecond_core::task::TaskId;
    use opensecond_core::{Clock as _, MessageId, RoomId, SystemClock};
    use opensecond_plugin_sdk::{
        AiReadiness, EventPublisher, FeaturedConnectorReadiness, GuidedTurnRequest,
        GuidedTurnResult, HostedProviderConfig, HostingReadiness, KernelEventPublisher,
        MintedPairingLink, OnboardingHost, PluginError, PluginEvent, PluginHealthStatus,
        PluginStorageBackend, PluginStoreHandle, PluginToolContext, SqlParam, SqlRow,
        TaskLifecycleEvent, TaskLifecycleKind, ToolScope, TurnContextInput,
        WorkspaceReadinessReader, WorkspaceReadinessSnapshot, is_valid_plugin_id,
    };
    use serde_json::Value;
    use tower::ServiceExt as _;

    use super::*;

    #[derive(Debug, Default)]
    struct MemoryStore {
        row: Mutex<Option<SqlRow>>,
    }

    impl PluginStorageBackend for MemoryStore {
        fn plugin_id(&self) -> &'static str {
            ONBOARDING_PLUGIN_ID
        }

        fn table_prefix(&self) -> &'static str {
            "plugin_onboarding_"
        }

        fn execute<'a>(
            &'a self,
            sql: &'a str,
            params: Vec<SqlParam>,
        ) -> BoxFuture<'a, Result<u64, PluginError>> {
            Box::pin(async move {
                assert!(
                    sql.contains("plugin_onboarding_state"),
                    "unexpected sql: {sql}"
                );
                let mut row = BTreeMap::new();
                row.insert("step_overrides_json".to_owned(), param_to_json(&params[1]));
                row.insert("dismissed_at".to_owned(), param_to_json(&params[2]));
                row.insert("completed_at".to_owned(), param_to_json(&params[3]));
                row.insert("first_chat_seeded_at".to_owned(), param_to_json(&params[4]));
                row.insert(
                    "how_tasks_work_shown_at".to_owned(),
                    param_to_json(&params[5]),
                );
                *self.row.lock().unwrap() = Some(row);
                Ok(1)
            })
        }

        fn query<'a>(
            &'a self,
            sql: &'a str,
            _params: Vec<SqlParam>,
        ) -> BoxFuture<'a, Result<Vec<SqlRow>, PluginError>> {
            Box::pin(async move {
                assert!(
                    sql.contains("plugin_onboarding_state"),
                    "unexpected sql: {sql}"
                );
                Ok(self.row.lock().unwrap().clone().into_iter().collect())
            })
        }

        fn get_setting<'a>(
            &'a self,
            _key: &'a str,
        ) -> BoxFuture<'a, Result<Option<Value>, PluginError>> {
            Box::pin(async { Ok(None) })
        }

        fn set_setting<'a>(
            &'a self,
            _key: &'a str,
            _value: Value,
        ) -> BoxFuture<'a, Result<(), PluginError>> {
            Box::pin(async { Ok(()) })
        }

        fn delete_setting<'a>(&'a self, _key: &'a str) -> BoxFuture<'a, Result<(), PluginError>> {
            Box::pin(async { Ok(()) })
        }
    }

    fn param_to_json(param: &SqlParam) -> Value {
        match param {
            SqlParam::Null => Value::Null,
            SqlParam::Text(v) => Value::String(v.clone()),
            SqlParam::Integer(v) => Value::from(*v),
            SqlParam::Real(v) => Value::from(*v),
            SqlParam::Blob(v) => Value::from(v.clone()),
        }
    }

    #[derive(Debug, Default)]
    struct StubReadiness {
        snap: Mutex<WorkspaceReadinessSnapshot>,
    }

    impl WorkspaceReadinessReader for StubReadiness {
        fn snapshot(&self) -> BoxFuture<'_, Result<WorkspaceReadinessSnapshot, PluginError>> {
            Box::pin(async move { Ok(self.snap.lock().unwrap().clone()) })
        }
    }

    #[derive(Debug, Default)]
    struct StubHost {
        posted: Mutex<Vec<ChatMessage>>,
        attached: Mutex<Vec<(RoomId, String, MessageBlock)>>,
        next_id: Mutex<i64>,
    }

    impl StubHost {
        fn alloc_msg(&self, mine: bool, text: String, blocks: Vec<MessageBlock>) -> ChatMessage {
            let mut guard = self.next_id.lock().unwrap();
            *guard += 1;
            let id = *guard;
            ChatMessage {
                id: ApiMessageId::new(id),
                mine,
                event: false,
                text,
                time: "now".to_owned(),
                at: ApiTimestamp::new("2026-12-17T00:00:00Z"),
                files: Vec::new(),
                reply: None,
                quotes: Vec::new(),
                refs: Vec::new(),
                trace: None,
                threads: Vec::new(),
                rollup: None,
                pinned: false,
                proposals: Vec::new(),
                author_agent_id: None,
                suggested_replies: Vec::new(),
                blocks,
                queued: false,
            }
        }
    }

    impl OnboardingHost for StubHost {
        fn mint_pairing_link(&self) -> BoxFuture<'_, Result<MintedPairingLink, PluginError>> {
            Box::pin(async {
                Ok(MintedPairingLink {
                    code: "ABCD-EFGH".to_owned(),
                    link: Some("opensecond://pair?code=ABCD-EFGH".to_owned()),
                    expires_at: ApiTimestamp::new("2026-12-17T00:10:00Z"),
                    note: None,
                })
            })
        }

        fn append_guided_turn(
            &self,
            req: GuidedTurnRequest,
        ) -> BoxFuture<'_, Result<GuidedTurnResult, PluginError>> {
            Box::pin(async move {
                let user_message = req
                    .user_text
                    .map(|text| self.alloc_msg(true, text, Vec::new()));
                let mut assistant_message = self.alloc_msg(false, req.assistant_text, req.blocks);
                assistant_message.suggested_replies = req.suggested_replies;
                let mut log = self.posted.lock().unwrap();
                if let Some(u) = &user_message {
                    log.push(u.clone());
                }
                log.push(assistant_message.clone());
                Ok(GuidedTurnResult {
                    user_message,
                    assistant_message,
                })
            })
        }

        fn attach_block_or_post(
            &self,
            room: RoomId,
            fallback_text: String,
            block: MessageBlock,
        ) -> BoxFuture<'_, Result<Option<ChatMessage>, PluginError>> {
            Box::pin(async move {
                self.attached
                    .lock()
                    .unwrap()
                    .push((room, fallback_text.clone(), block.clone()));
                let msg = self.alloc_msg(false, fallback_text, vec![block]);
                self.posted.lock().unwrap().push(msg.clone());
                Ok(Some(msg))
            })
        }
    }

    #[derive(Debug, Default)]
    struct RecordingEvents {
        events: Mutex<Vec<PluginEvent>>,
    }

    impl EventPublisher for RecordingEvents {
        fn publish(&self, event: PluginEvent) -> Result<(), PluginError> {
            self.events.lock().unwrap().push(event);
            Ok(())
        }
    }

    struct Harness {
        plugin: OnboardingPlugin,
        readiness: Arc<StubReadiness>,
        host: Arc<StubHost>,
        events: Arc<RecordingEvents>,
        router: Router,
    }

    impl Harness {
        async fn new(initial: WorkspaceReadinessSnapshot) -> Self {
            let plugin = OnboardingPlugin::new();
            let store = PluginStoreHandle::new(Arc::new(MemoryStore::default()));
            let readiness = Arc::new(StubReadiness {
                snap: Mutex::new(initial),
            });
            let host = Arc::new(StubHost::default());
            let events = Arc::new(RecordingEvents::default());
            let publisher = KernelEventPublisher::new(ONBOARDING_PLUGIN_ID, events.clone());

            let ctx = PluginContext::builder(ONBOARDING_MANIFEST.clone())
                .with_clock(Arc::new(SystemClock))
                .with_plugin_store(store)
                .with_workspace_readiness_reader(readiness.clone())
                .with_onboarding_host(host.clone())
                .with_event_publisher(publisher)
                .build();
            plugin.init(&ctx).await.unwrap();
            let (router, _) = plugin
                .register_routes(PluginRouter::new())
                .into_inner()
                .split_for_parts();
            Self {
                plugin,
                readiness,
                host,
                events,
                router,
            }
        }

        async fn call_json<T: serde::de::DeserializeOwned>(
            &self,
            method: Method,
            path: &str,
            body: Option<Value>,
        ) -> (StatusCode, T) {
            let req = match body {
                Some(payload) => Request::builder()
                    .method(method)
                    .uri(path)
                    .header("content-type", "application/json")
                    .body(Body::from(serde_json::to_vec(&payload).unwrap()))
                    .unwrap(),
                None => Request::builder()
                    .method(method)
                    .uri(path)
                    .body(Body::empty())
                    .unwrap(),
            };
            let resp = self.router.clone().oneshot(req).await.unwrap();
            let status = resp.status();
            let bytes = resp.into_body().collect().await.unwrap().to_bytes();
            let parsed = serde_json::from_slice(&bytes).unwrap_or_else(|err| {
                panic!("failed decoding {}: {err}", String::from_utf8_lossy(&bytes))
            });
            (status, parsed)
        }
    }

    #[tokio::test]
    async fn manifest_routes_and_health_lifecycle() {
        let plugin = OnboardingPlugin::new();
        assert!(is_valid_plugin_id(&plugin.manifest().id));
        assert_eq!(plugin.route_prefix(), Some(paths::ONBOARDING));
        assert_eq!(plugin.health().await.status, PluginHealthStatus::Degraded);
        assert_eq!(plugin.migrations().len(), 1);
        let (_, api) = plugin
            .register_routes(PluginRouter::new())
            .into_inner()
            .split_for_parts();
        assert!(api.paths.paths.contains_key(paths::ONBOARDING));
        assert!(api.paths.paths.contains_key(paths::ONBOARDING_SEED));
        assert!(api.paths.paths.contains_key(paths::ONBOARDING_STEP_OPEN));
        assert!(api.paths.paths.contains_key(paths::ONBOARDING_STEP));
        assert!(api.paths.paths.contains_key(paths::ONBOARDING_DISMISS));

        let harness = Harness::new(WorkspaceReadinessSnapshot::default()).await;
        assert_eq!(
            harness.plugin.health().await.status,
            PluginHealthStatus::Healthy
        );
    }

    #[tokio::test]
    async fn evaluates_9_steps_and_live_truth_overrides_skip() {
        let harness = Harness::new(WorkspaceReadinessSnapshot::default()).await;
        let (status, state): (_, OnboardingStateResponse) = harness
            .call_json(Method::GET, paths::ONBOARDING, None)
            .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(state.total_count, 9);
        assert_eq!(state.required_total_count, 7);
        assert_eq!(state.steps.len(), 9);
        assert_eq!(state.done_count, 0);
        assert_eq!(state.stage, OnboardingStage::New);
        assert_eq!(state.next_step_id, Some(OnboardingStepId::ConnectAi));

        let (status, skipped): (_, OnboardingStateResponse) = harness
            .call_json(
                Method::POST,
                &paths::onboarding_step("connect_apps"),
                Some(serde_json::json!({ "action": "skip" })),
            )
            .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(skipped.steps[1].status, OnboardingStepStatus::Skipped);
        assert!(!skipped.steps[1].live_done);

        // Live truth flips connect_apps to done even though it was skipped.
        harness
            .readiness
            .snap
            .lock()
            .unwrap()
            .non_ai_connections_count = 1;
        harness.plugin.notify_readiness_changed().await.unwrap();
        let (_, updated): (_, OnboardingStateResponse) = harness
            .call_json(Method::GET, paths::ONBOARDING, None)
            .await;
        assert_eq!(updated.steps[1].status, OnboardingStepStatus::Done);
        assert!(updated.steps[1].live_done);
        assert_eq!(harness.events.events.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn seed_is_idempotent_and_requires_empty_main_room() {
        let harness = Harness::new(WorkspaceReadinessSnapshot::default()).await;
        let (status, first): (_, OnboardingSeedResponse) = harness
            .call_json(Method::POST, paths::ONBOARDING_SEED, None)
            .await;
        assert_eq!(status, StatusCode::OK);
        assert!(first.seeded);
        assert!(matches!(
            first.message.as_ref().unwrap().blocks.first(),
            Some(MessageBlock::FirstSteps(_))
        ));

        let (_, second): (_, OnboardingSeedResponse) = harness
            .call_json(Method::POST, paths::ONBOARDING_SEED, None)
            .await;
        assert!(!second.seeded);
        assert!(second.message.is_none());

        let populated = Harness::new(WorkspaceReadinessSnapshot {
            main_room_message_count: 3,
            ..Default::default()
        })
        .await;
        let (_, third): (_, OnboardingSeedResponse) = populated
            .call_json(Method::POST, paths::ONBOARDING_SEED, None)
            .await;
        assert!(!third.seeded);
        assert!(third.message.is_none());
    }

    #[tokio::test]
    async fn open_steps_return_instant_blocks_and_guided_prompts() {
        let snap = WorkspaceReadinessSnapshot {
            catalog_total_count: 14,
            featured_connectors: vec![FeaturedConnectorReadiness {
                id: "gmail".to_owned(),
                title: "Gmail".to_owned(),
                description: "Mail".to_owned(),
                connected: true,
                connection_ids: vec!["gmail:work".to_owned()],
            }],
            hosting: HostingReadiness {
                current_mode: HostingMode::Local,
                workspace_role: "primary".to_owned(),
                paired_devices_count: 1,
                paired_machines_count: 0,
                remote_reachable: false,
                hosted_provider: None,
            },
            ..Default::default()
        };
        let harness = Harness::new(snap).await;

        let (status, apps): (_, OnboardingOpenStepResponse) = harness
            .call_json(
                Method::POST,
                &paths::onboarding_step_open("connect_apps"),
                None,
            )
            .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(apps.mode, OnboardingStepOpenMode::InstantBlock);
        assert!(matches!(
            apps.blocks.first(),
            Some(MessageBlock::ConnectApps(c)) if c.catalog_total_count == 14 && c.featured[0].connected
        ));

        // Open-core hosting defaults strictly omit proprietary hosted provider unless configured.
        let (_, hosting): (_, OnboardingOpenStepResponse) = harness
            .call_json(
                Method::POST,
                &paths::onboarding_step_open("hosting_devices"),
                None,
            )
            .await;
        let Some(MessageBlock::HostingChoices(h)) = hosting.blocks.first() else {
            panic!("expected HostingChoices block");
        };
        assert_eq!(h.options.len(), 2);

        harness
            .readiness
            .snap
            .lock()
            .unwrap()
            .hosting
            .hosted_provider = Some(HostedProviderConfig {
            name: "Example Managed Cloud".to_owned(),
            summary: "Configured hosted tier".to_owned(),
            url: Some("https://hosting.example.com".to_owned()),
        });
        let (_, hosting_configured): (_, OnboardingOpenStepResponse) = harness
            .call_json(
                Method::POST,
                &paths::onboarding_step_open("hosting_devices"),
                None,
            )
            .await;
        let Some(MessageBlock::HostingChoices(h2)) = hosting_configured.blocks.first() else {
            panic!("expected HostingChoices block");
        };
        assert_eq!(h2.options.len(), 3);
        assert_eq!(h2.options[2].mode, HostingMode::Hosted);

        let (_, qr): (_, OnboardingOpenStepResponse) = harness
            .call_json(
                Method::POST,
                &paths::onboarding_step_open("phone_app"),
                None,
            )
            .await;
        assert!(matches!(
            qr.blocks.first(),
            Some(MessageBlock::PhonePairQr(p)) if p.code.as_deref() == Some("ABCD-EFGH")
        ));

        let (_, task_turn): (_, OnboardingOpenStepResponse) = harness
            .call_json(
                Method::POST,
                &paths::onboarding_step_open("first_task"),
                None,
            )
            .await;
        assert_eq!(task_turn.mode, OnboardingStepOpenMode::GuidedPrompt);
        assert_eq!(task_turn.suggested_replies.len(), 3);
    }

    #[tokio::test]
    async fn ack_validation_and_error_statuses() {
        let harness = Harness::new(WorkspaceReadinessSnapshot::default()).await;
        let (bad_ack, _): (StatusCode, Value) = harness
            .call_json(
                Method::POST,
                &paths::onboarding_step("phone_app"),
                Some(serde_json::json!({ "action": "ack" })),
            )
            .await;
        assert_eq!(bad_ack, StatusCode::BAD_REQUEST);

        let (missing, _): (StatusCode, Value) = harness
            .call_json(Method::POST, &paths::onboarding_step_open("nope"), None)
            .await;
        assert_eq!(missing, StatusCode::NOT_FOUND);

        let (ok_ack, state): (_, OnboardingStateResponse) = harness
            .call_json(
                Method::POST,
                &paths::onboarding_step("meet_agents"),
                Some(serde_json::json!({ "action": "ack" })),
            )
            .await;
        assert_eq!(ok_ack, StatusCode::OK);
        assert_eq!(state.steps[3].status, OnboardingStepStatus::Done);
    }

    #[tokio::test]
    async fn hook_is_zero_bytes_when_dismissed_and_task_card_is_one_shot() {
        let harness = Harness::new(WorkspaceReadinessSnapshot::default()).await;
        let mut reg = HookRegistrar::new(&ONBOARDING_MANIFEST);
        harness.plugin.register_hooks(&mut reg).unwrap();
        let hooks = reg.into_registrations();

        let input_main = TurnContextInput {
            room: RoomId::MAIN,
            message_id: MessageId::new(1),
            prompt_preview: "hi".to_owned(),
            active_task_id: None,
            project: None,
            remaining_token_budget: 256,
            actor_agent_id: None,
            readable_scope: opensecond_core::memory::recall::ReadableScope::Space {
                space: opensecond_core::SpaceId::PERSONAL,
                room_cutoff: None,
            },
            has_guests_in_room: false,
        };
        assert_eq!(
            hooks.before_turn_context[0]
                .before_turn_context(&input_main)
                .await
                .unwrap()
                .len(),
            0
        );

        let (_, seeded): (_, OnboardingSeedResponse) = harness
            .call_json(Method::POST, paths::ONBOARDING_SEED, None)
            .await;
        assert!(seeded.seeded);

        let frames = hooks.before_turn_context[0]
            .before_turn_context(&input_main)
            .await
            .unwrap();
        assert_eq!(frames.len(), 1);

        let mut non_main = input_main.clone();
        non_main.room = RoomId::new(9);
        assert_eq!(
            hooks.before_turn_context[0]
                .before_turn_context(&non_main)
                .await
                .unwrap()
                .len(),
            0
        );

        // First task triggers one-shot how_tasks_work card; second task does not repeat it.
        harness.readiness.snap.lock().unwrap().tasks_count = 1;
        let event1 = TaskLifecycleEvent {
            task_id: TaskId::new(42),
            kind: TaskLifecycleKind::Created,
            status: None,
            previous_status: None,
            title: Some("First real task".to_owned()),
            summary: None,
            occurred_at: SystemClock.now(),
        };
        hooks.on_task_event[0].on_task_event(&event1).await.unwrap();
        assert_eq!(harness.host.attached.lock().unwrap().len(), 1);
        assert!(matches!(
            &harness.host.attached.lock().unwrap()[0].2,
            MessageBlock::HowTasksWork(b) if b.task_title.as_deref() == Some("First real task")
        ));

        harness.readiness.snap.lock().unwrap().tasks_count = 2;
        hooks.on_task_event[0].on_task_event(&event1).await.unwrap();
        assert_eq!(harness.host.attached.lock().unwrap().len(), 1);

        // Dismiss -> hook emits zero frames (0 bytes).
        let (_, dismissed): (_, OnboardingStateResponse) = harness
            .call_json(Method::POST, paths::ONBOARDING_DISMISS, None)
            .await;
        assert!(dismissed.dismissed);
        assert_eq!(
            hooks.before_turn_context[0]
                .before_turn_context(&input_main)
                .await
                .unwrap()
                .len(),
            0
        );
    }

    #[tokio::test]
    async fn show_onboarding_card_tool_validates_and_renders_blocks() {
        let harness = Harness::new(WorkspaceReadinessSnapshot {
            ai: AiReadiness {
                ready: true,
                provider: Some("anthropic".to_owned()),
                model: None,
                detail: "Connected".to_owned(),
            },
            ..Default::default()
        })
        .await;
        let mut reg = PluginToolRegistrar::new(&ONBOARDING_MANIFEST);
        harness.plugin.register_tools(&mut reg).unwrap();
        let tools = reg.into_tools();
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].scopes, vec![ToolScope::Room]);

        let tool_ctx = PluginToolContext {
            room: RoomId::MAIN,
            worker: None,
            session: None,
            runner: false,
            hut: None,
            inbound_space: None,
            actor_agent_id: None,
        };
        let bad = tools[0]
            .tool
            .call(&tool_ctx, serde_json::json!({ "step_id": "bogus" }))
            .await;
        assert!(matches!(bad, Err(PluginError::ToolInvalid(_))));

        let ok = tools[0]
            .tool
            .call(&tool_ctx, serde_json::json!({ "step_id": "memory" }))
            .await
            .unwrap();
        assert!(!ok.is_error);
        assert!(matches!(
            harness
                .host
                .attached
                .lock()
                .unwrap()
                .last()
                .map(|(_, _, b)| b),
            Some(MessageBlock::MemoryIntro(_))
        ));
    }
}
