//! End-to-end integration tests exercising all six ADR 0042 microkernel primitives through a
//! real `Database`, `AppState`, and Axum router.
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::too_many_lines,
    reason = "integration test assertions exercise multiple end-to-end plugin flows concisely"
)]

use std::borrow::Cow;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request};
use futures_util::future::BoxFuture;
use garde::Validate;
use http_body_util::BodyExt as _;
use jiff::Timestamp;
use opensecond_api::mcp::{CallToolResult, InitializeResult, RpcResponse, ToolsList};
use opensecond_api::paths;
use opensecond_api::plugins::{
    PluginHealthStatus as ApiHealthStatus, PluginLiveEvent, PluginsPage,
};
use opensecond_core::task::plan::{NewStep, StepState};
use opensecond_core::task::{Status, TaskChange, Who};
use opensecond_core::{Clock, ManualClock, OsRandom, RoomId};
use opensecond_db::{Database, DatabaseUrl, NewTask};
use opensecond_plugin_sdk::{
    AfterTurnHook, BeforeTurnContextHook, Capability, ContextFrame, HookKind, HookRegistrar,
    KernelEventPublisher, MigrationMeta, NoPluginArgs, OnSignalEventHook, OnTaskEventHook,
    OpenSecondPlugin, PluginContext, PluginError, PluginManifest, PluginMigration, PluginRouter,
    PluginSlotKind, PluginStoreHandle, PluginTool, PluginToolContext, PluginToolOutput,
    PluginToolRegistrar, SignalEvent, SignalUrgency, SqlParam, TaskLifecycleEvent,
    TaskLifecycleKind, TaskReader, ToolScope, TurnCompletedEvent, TurnContextInput, TurnOutcome,
    UiSlotDecl, WakeGateAction, WakeGateEvent, WakeGateHook, WakeGateInput, WakePostedEvent,
};
use opensecond_server::app::{AppState, Dependencies};
use opensecond_server::config::AuthMode;
use opensecond_server::plugins::{HookBusConfig, PluginRegistry};
use opensecond_server::services::live::LiveHub;
use opensecond_server::services::talk::{Assistant, AssistantError, LiveSink, Turn};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::sync::Notify;
use tower::ServiceExt as _;
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;

const DEMO_CAPABILITIES: &[Capability] = &[
    Capability::PluginStorage,
    Capability::ReadTasks,
    Capability::ReadRooms,
    Capability::ReadTurns,
    Capability::InjectTurnContext,
    Capability::ObserveTurns,
    Capability::RegisterTools,
    Capability::RegisterRoutes,
    Capability::EmitEvents,
    Capability::ReadSignals,
];

const DEMO_HOOKS: &[HookKind] = &[
    HookKind::BeforeTurnContext,
    HookKind::AfterTurn,
    HookKind::OnTaskEvent,
    HookKind::OnSignalEvent,
];

const DEMO_MIGRATIONS: &[MigrationMeta] = &[MigrationMeta {
    version: 1,
    name: Cow::Borrowed("create_notes"),
}];

const DEMO_UI_SLOTS: &[UiSlotDecl] = &[
    UiSlotDecl {
        slot: PluginSlotKind::ChatRightRail,
        slot_id: Cow::Borrowed("demo-rail"),
        title: Cow::Borrowed("Demo Context Rail"),
        description: Some(Cow::Borrowed("Displays demo plugin insights next to chat.")),
        route: Some(Cow::Borrowed("/api/plugins/demo/ping")),
        priority: 20,
    },
    UiSlotDecl {
        slot: PluginSlotKind::TaskBadge,
        slot_id: Cow::Borrowed("demo-badge"),
        title: Cow::Borrowed("Demo Task Badge"),
        description: None,
        route: None,
        priority: 10,
    },
];

const DEMO_MANIFEST: PluginManifest = PluginManifest {
    id: Cow::Borrowed("demo"),
    name: Cow::Borrowed("Demo Plugin"),
    version: Cow::Borrowed("0.1.0"),
    description: Cow::Borrowed("End-to-end fixture plugin exercising every microkernel primitive."),
    capabilities: Cow::Borrowed(DEMO_CAPABILITIES),
    hooks: Cow::Borrowed(DEMO_HOOKS),
    migrations: Cow::Borrowed(DEMO_MIGRATIONS),
    ui_slots: Cow::Borrowed(DEMO_UI_SLOTS),
    settings_schema: Some(Cow::Borrowed(
        r#"{"type":"object","properties":{"label":{"type":"string"}}}"#,
    )),
    default_enabled: true,
};

#[derive(Debug, Default)]
struct DemoState {
    initialized: Mutex<bool>,
    shutdown_called: Mutex<bool>,
    store: OnceLock<PluginStoreHandle>,
    tasks: OnceLock<Arc<dyn TaskReader>>,
    events: OnceLock<KernelEventPublisher>,
    turn_inputs: Mutex<Vec<TurnContextInput>>,
    after_turns: Mutex<Vec<TurnCompletedEvent>>,
    task_events: Mutex<Vec<TaskLifecycleEvent>>,
    signal_events: Mutex<Vec<SignalEvent>>,
    task_reader_titles: Mutex<Vec<String>>,
    echo_calls: Mutex<Vec<String>>,
}

#[derive(Debug)]
struct DemoPlugin {
    state: Arc<DemoState>,
}

impl DemoPlugin {
    fn new() -> Self {
        Self {
            state: Arc::default(),
        }
    }
}

#[derive(Debug)]
struct DemoHooks {
    state: Arc<DemoState>,
}

impl BeforeTurnContextHook for DemoHooks {
    fn before_turn_context<'a>(
        &'a self,
        input: &'a TurnContextInput,
    ) -> BoxFuture<'a, Result<Vec<ContextFrame>, PluginError>> {
        Box::pin(async move {
            self.state.turn_inputs.lock().unwrap().push(input.clone());
            Ok(vec![
                ContextFrame {
                    id: "b-low".to_owned(),
                    source_plugin: Cow::Borrowed("demo"),
                    priority: 10,
                    estimated_tokens: 150,
                    content: "Secondary demo frame".to_owned(),
                    ttl_turns: 1,
                },
                ContextFrame {
                    id: "a-high".to_owned(),
                    source_plugin: Cow::Borrowed("demo"),
                    priority: 90,
                    estimated_tokens: 50,
                    content: "Primary demo frame".to_owned(),
                    ttl_turns: 2,
                },
                ContextFrame {
                    id: "c-too-big".to_owned(),
                    source_plugin: Cow::Borrowed("demo"),
                    priority: 5,
                    estimated_tokens: 50_000,
                    content: "Should exceed budget".to_owned(),
                    ttl_turns: 1,
                },
            ])
        })
    }
}

impl AfterTurnHook for DemoHooks {
    fn after_turn<'a>(
        &'a self,
        event: &'a TurnCompletedEvent,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move {
            self.state.after_turns.lock().unwrap().push(event.clone());
            Ok(())
        })
    }
}

impl OnTaskEventHook for DemoHooks {
    fn on_task_event<'a>(
        &'a self,
        event: &'a TaskLifecycleEvent,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move {
            self.state.task_events.lock().unwrap().push(event.clone());
            if let Some(tasks) = self.state.tasks.get()
                && let Some(task) = tasks.get_task(event.task_id).await?
            {
                self.state
                    .task_reader_titles
                    .lock()
                    .unwrap()
                    .push(task.title);
            }
            if let Some(store) = self.state.store.get() {
                store
                    .execute(
                        "INSERT INTO plugin_demo_notes (body) VALUES (?)",
                        vec![SqlParam::Text(format!(
                            "task:{}:{:?}",
                            event.task_id.get(),
                            event.kind
                        ))],
                    )
                    .await?;
            }
            Ok(())
        })
    }
}

impl OnSignalEventHook for DemoHooks {
    fn on_signal_event<'a>(
        &'a self,
        event: &'a SignalEvent,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move {
            self.state.signal_events.lock().unwrap().push(event.clone());
            Ok(())
        })
    }
}

#[derive(Debug, Deserialize, ToSchema, Validate)]
struct DemoEchoArgs {
    #[garde(length(min = 1))]
    text: String,
}

#[derive(Debug)]
struct DemoEchoTool {
    state: Arc<DemoState>,
}

impl PluginTool for DemoEchoTool {
    type Args = DemoEchoArgs;

    fn name(&self) -> &'static str {
        "demo_echo"
    }

    fn description(&self) -> &'static str {
        "Echoes input from the demo microkernel plugin"
    }

    fn call<'a>(
        &'a self,
        _ctx: &'a PluginToolContext,
        args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async move {
            self.state
                .echo_calls
                .lock()
                .unwrap()
                .push(args.text.clone());
            Ok(PluginToolOutput::text(format!("demo:{}", args.text)))
        })
    }
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct PingResponse {
    plugin: String,
    notes_count: i64,
    setting: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct EmitResponse {
    emitted: bool,
}

#[utoipa::path(
    get,
    path = "/ping",
    responses((status = 200, description = "Demo plugin status", body = PingResponse))
)]
async fn demo_ping(
    axum::Extension(state): axum::Extension<Arc<DemoState>>,
) -> axum::Json<PingResponse> {
    let notes_count = if let Some(store) = state.store.get() {
        let rows = store
            .query("SELECT COUNT(*) AS cnt FROM plugin_demo_notes", Vec::new())
            .await
            .unwrap();
        rows[0]["cnt"].as_i64().unwrap_or(0)
    } else {
        0
    };
    let setting = if let Some(store) = state.store.get() {
        store.get_setting_as::<String>("label").await.unwrap()
    } else {
        None
    };
    axum::Json(PingResponse {
        plugin: "demo".to_owned(),
        notes_count,
        setting,
    })
}

#[utoipa::path(
    post,
    path = "/emit",
    responses((status = 200, description = "Emit a demo SSE event", body = EmitResponse))
)]
async fn demo_emit(
    axum::Extension(state): axum::Extension<Arc<DemoState>>,
) -> axum::Json<EmitResponse> {
    state
        .events
        .get()
        .expect("demo event publisher initialized")
        .publish("demo.pinged", json!({ "ok": true }))
        .unwrap();
    axum::Json(EmitResponse { emitted: true })
}

impl OpenSecondPlugin for DemoPlugin {
    fn manifest(&self) -> &PluginManifest {
        &DEMO_MANIFEST
    }

    fn migrations(&self) -> Vec<PluginMigration> {
        vec![PluginMigration::named(
            1,
            "create_notes",
            "CREATE TABLE IF NOT EXISTS plugin_demo_notes (id INTEGER PRIMARY KEY AUTOINCREMENT, body TEXT NOT NULL);",
        )]
    }

    fn init<'a>(&'a self, ctx: &'a PluginContext) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move {
            let store = ctx.plugin_store()?.clone();
            store
                .set_setting("label", Value::String("phase0".to_owned()))
                .await?;
            // Namespace isolation: accessing an unprefixed or sibling plugin table must fail.
            assert!(
                store
                    .query("SELECT * FROM tasks", Vec::new())
                    .await
                    .is_err()
            );
            assert!(
                store
                    .execute(
                        "CREATE TABLE rogue_table (id INTEGER PRIMARY KEY)",
                        Vec::new(),
                    )
                    .await
                    .is_err()
            );
            assert!(
                store
                    .execute(
                        "CREATE TABLE plugin_other_secret (id INTEGER PRIMARY KEY)",
                        Vec::new(),
                    )
                    .await
                    .is_err()
            );

            // Read-only kernel readers work during/after init.
            let _rooms = ctx.room_reader()?.list_rooms().await?;
            let _turns = ctx.turn_reader()?.recent_messages(RoomId::MAIN, 5).await?;
            let _open_tasks = ctx.task_reader()?.list_open_tasks(5).await?;

            drop(self.state.store.set(store));
            drop(self.state.events.set(ctx.event_publisher()?.clone()));
            *self.state.initialized.lock().unwrap() = true;
            Ok(())
        })
    }

    fn register_tools(&self, registry: &mut PluginToolRegistrar<'_>) -> Result<(), PluginError> {
        registry.register(
            &[ToolScope::Room],
            DemoEchoTool {
                state: Arc::clone(&self.state),
            },
        )
    }

    fn register_routes(&self, router: PluginRouter) -> PluginRouter {
        let sub = OpenApiRouter::new()
            .routes(utoipa_axum::routes!(demo_ping))
            .routes(utoipa_axum::routes!(demo_emit))
            .layer(axum::Extension(Arc::clone(&self.state)));
        router.merge(sub)
    }

    fn register_hooks(&self, hooks: &mut HookRegistrar<'_>) -> Result<(), PluginError> {
        let hook = Arc::new(DemoHooks {
            state: Arc::clone(&self.state),
        });
        hooks.on_before_turn_context(Arc::clone(&hook) as Arc<dyn BeforeTurnContextHook>)?;
        hooks.on_after_turn(Arc::clone(&hook) as Arc<dyn AfterTurnHook>)?;
        hooks.on_task_event(Arc::clone(&hook) as Arc<dyn OnTaskEventHook>)?;
        hooks.on_signal_event(hook as Arc<dyn OnSignalEventHook>)
    }

    fn shutdown(&self) -> BoxFuture<'_, Result<(), PluginError>> {
        Box::pin(async move {
            *self.state.shutdown_called.lock().unwrap() = true;
            Ok(())
        })
    }
}

impl DemoPlugin {
    fn bind_task_reader_from_db(&self, db: &Database) {
        drop(
            self.state
                .tasks
                .set(Arc::new(opensecond_server::plugins::KernelTaskReader::new(
                    db.tasks(),
                ))),
        );
    }
}

#[derive(Debug)]
struct SlowContextPlugin {
    delay: Duration,
}

const SLOW_CAPS: &[Capability] = &[Capability::InjectTurnContext];
const SLOW_HOOKS: &[HookKind] = &[HookKind::BeforeTurnContext];
const SLOW_MANIFEST: PluginManifest = PluginManifest {
    id: Cow::Borrowed("slow-ctx"),
    name: Cow::Borrowed("Slow Context"),
    version: Cow::Borrowed("0.1.0"),
    description: Cow::Borrowed("Sleeps past per_plugin_timeout."),
    capabilities: Cow::Borrowed(SLOW_CAPS),
    hooks: Cow::Borrowed(SLOW_HOOKS),
    migrations: Cow::Borrowed(&[]),
    ui_slots: Cow::Borrowed(&[]),
    settings_schema: None,
    default_enabled: true,
};

#[derive(Debug)]
struct SlowHook(Duration);

impl BeforeTurnContextHook for SlowHook {
    fn before_turn_context<'a>(
        &'a self,
        _input: &'a TurnContextInput,
    ) -> BoxFuture<'a, Result<Vec<ContextFrame>, PluginError>> {
        Box::pin(async move {
            tokio::time::sleep(self.0).await;
            Ok(vec![ContextFrame {
                id: "late".to_owned(),
                source_plugin: Cow::Borrowed("slow-ctx"),
                priority: 100,
                estimated_tokens: 10,
                content: "Too late".to_owned(),
                ttl_turns: 1,
            }])
        })
    }
}

impl OpenSecondPlugin for SlowContextPlugin {
    fn manifest(&self) -> &PluginManifest {
        &SLOW_MANIFEST
    }

    fn init<'a>(&'a self, _ctx: &'a PluginContext) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async { Ok(()) })
    }

    fn register_hooks(&self, hooks: &mut HookRegistrar<'_>) -> Result<(), PluginError> {
        hooks.on_before_turn_context(Arc::new(SlowHook(self.delay)))
    }
}

#[derive(Debug)]
struct AlphaFastContextPlugin;

const ALPHA_CAPS: &[Capability] = &[Capability::InjectTurnContext];
const ALPHA_HOOKS: &[HookKind] = &[HookKind::BeforeTurnContext];
const ALPHA_MANIFEST: PluginManifest = PluginManifest {
    id: Cow::Borrowed("alpha-ctx"),
    name: Cow::Borrowed("Alpha Context"),
    version: Cow::Borrowed("0.1.0"),
    description: Cow::Borrowed("Fast high-priority peer for tie-break ordering."),
    capabilities: Cow::Borrowed(ALPHA_CAPS),
    hooks: Cow::Borrowed(ALPHA_HOOKS),
    migrations: Cow::Borrowed(&[]),
    ui_slots: Cow::Borrowed(&[]),
    settings_schema: None,
    default_enabled: true,
};

#[derive(Debug)]
struct AlphaHook;

impl BeforeTurnContextHook for AlphaHook {
    fn before_turn_context<'a>(
        &'a self,
        _input: &'a TurnContextInput,
    ) -> BoxFuture<'a, Result<Vec<ContextFrame>, PluginError>> {
        Box::pin(async {
            Ok(vec![ContextFrame {
                id: "z-same-prio".to_owned(),
                source_plugin: Cow::Borrowed("alpha-ctx"),
                priority: 90,
                estimated_tokens: 20,
                content: "Alpha equal-priority context".to_owned(),
                ttl_turns: 1,
            }])
        })
    }
}

impl OpenSecondPlugin for AlphaFastContextPlugin {
    fn manifest(&self) -> &PluginManifest {
        &ALPHA_MANIFEST
    }

    fn init<'a>(&'a self, _ctx: &'a PluginContext) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async { Ok(()) })
    }

    fn register_hooks(&self, hooks: &mut HookRegistrar<'_>) -> Result<(), PluginError> {
        hooks.on_before_turn_context(Arc::new(AlphaHook))
    }
}

#[derive(Debug)]
struct PanickingAfterTurnPlugin;

const PANIC_CAPS: &[Capability] = &[Capability::ObserveTurns];
const PANIC_HOOKS: &[HookKind] = &[HookKind::AfterTurn];
const PANIC_MANIFEST: PluginManifest = PluginManifest {
    id: Cow::Borrowed("panic-after"),
    name: Cow::Borrowed("Panic After Turn"),
    version: Cow::Borrowed("0.1.0"),
    description: Cow::Borrowed("Panics in after_turn to test containment and health tracking."),
    capabilities: Cow::Borrowed(PANIC_CAPS),
    hooks: Cow::Borrowed(PANIC_HOOKS),
    migrations: Cow::Borrowed(&[]),
    ui_slots: Cow::Borrowed(&[]),
    settings_schema: None,
    default_enabled: true,
};

#[derive(Debug)]
struct PanicHook;

impl AfterTurnHook for PanicHook {
    fn after_turn<'a>(
        &'a self,
        _event: &'a TurnCompletedEvent,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async {
            #[expect(
                clippy::panic,
                reason = "intentionally triggers panic to test after_turn containment"
            )]
            {
                panic!("intentional panic inside test plugin after_turn");
            }
        })
    }
}

impl OpenSecondPlugin for PanickingAfterTurnPlugin {
    fn manifest(&self) -> &PluginManifest {
        &PANIC_MANIFEST
    }

    fn init<'a>(&'a self, _ctx: &'a PluginContext) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async { Ok(()) })
    }

    fn register_hooks(&self, hooks: &mut HookRegistrar<'_>) -> Result<(), PluginError> {
        hooks.on_after_turn(Arc::new(PanicHook))
    }
}

#[derive(Debug)]
struct BadDdlPlugin {
    manifest: PluginManifest,
    sql: &'static str,
}

impl OpenSecondPlugin for BadDdlPlugin {
    fn manifest(&self) -> &PluginManifest {
        &self.manifest
    }

    fn migrations(&self) -> Vec<PluginMigration> {
        vec![PluginMigration::new(1, self.sql)]
    }

    fn init<'a>(&'a self, _ctx: &'a PluginContext) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async { Ok(()) })
    }
}

#[derive(Debug)]
struct DuplicateToolPlugin {
    tool_name: &'static str,
}

const DUP_TOOL_CAPS: &[Capability] = &[Capability::RegisterTools];
const DUP_TOOL_MANIFEST: PluginManifest = PluginManifest {
    id: Cow::Borrowed("dup-tool"),
    name: Cow::Borrowed("Dup Tool"),
    version: Cow::Borrowed("0.1.0"),
    description: Cow::Borrowed("Registers a colliding tool name."),
    capabilities: Cow::Borrowed(DUP_TOOL_CAPS),
    hooks: Cow::Borrowed(&[]),
    migrations: Cow::Borrowed(&[]),
    ui_slots: Cow::Borrowed(&[]),
    settings_schema: None,
    default_enabled: true,
};

#[derive(Debug)]
struct DynamicNamedTool(&'static str);

impl PluginTool for DynamicNamedTool {
    type Args = NoPluginArgs;

    fn name(&self) -> &'static str {
        self.0
    }

    fn description(&self) -> &'static str {
        "Duplicate tool fixture"
    }

    fn call<'a>(
        &'a self,
        _ctx: &'a PluginToolContext,
        _args: Self::Args,
    ) -> BoxFuture<'a, Result<PluginToolOutput, PluginError>> {
        Box::pin(async { Ok(PluginToolOutput::text("dup")) })
    }
}

impl OpenSecondPlugin for DuplicateToolPlugin {
    fn manifest(&self) -> &PluginManifest {
        &DUP_TOOL_MANIFEST
    }

    fn init<'a>(&'a self, _ctx: &'a PluginContext) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async { Ok(()) })
    }

    fn register_tools(&self, registry: &mut PluginToolRegistrar<'_>) -> Result<(), PluginError> {
        registry.register(&[ToolScope::Room], DynamicNamedTool(self.tool_name))
    }
}

#[derive(Debug)]
struct UndeclaredRoutesPlugin;

const UNDECLARED_MANIFEST: PluginManifest = PluginManifest {
    id: Cow::Borrowed("undeclared"),
    name: Cow::Borrowed("Undeclared"),
    version: Cow::Borrowed("0.1.0"),
    description: Cow::Borrowed("Tries to mount routes without RegisterRoutes capability."),
    capabilities: Cow::Borrowed(&[]),
    hooks: Cow::Borrowed(&[]),
    migrations: Cow::Borrowed(&[]),
    ui_slots: Cow::Borrowed(&[]),
    settings_schema: None,
    default_enabled: true,
};

impl OpenSecondPlugin for UndeclaredRoutesPlugin {
    fn manifest(&self) -> &PluginManifest {
        &UNDECLARED_MANIFEST
    }

    fn init<'a>(&'a self, _ctx: &'a PluginContext) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async { Ok(()) })
    }

    fn register_routes(&self, router: PluginRouter) -> PluginRouter {
        router.routes(utoipa_axum::routes!(dummy_route))
    }
}

#[utoipa::path(
    get,
    path = "/dummy",
    responses((status = 200, description = "Dummy"))
)]
async fn dummy_route() -> &'static str {
    "ok"
}

#[derive(Debug, Default)]
struct RecordingAssistant {
    prompts: Mutex<Vec<String>>,
    reply_notify: Notify,
}

impl Assistant for RecordingAssistant {
    fn respond(
        &self,
        turn: Turn,
        live: LiveSink,
    ) -> BoxFuture<'_, Result<Option<String>, AssistantError>> {
        Box::pin(async move {
            self.prompts.lock().unwrap().push(turn.prompt.clone());
            live.doing("Reading context");
            self.reply_notify.notify_waiters();
            Ok(Some("Handled turn cleanly.".to_owned()))
        })
    }
}

async fn setup_db() -> (TempDir, Database, Arc<ManualClock>) {
    let dir = tempfile::tempdir().unwrap();
    let url = DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
    let db = Database::connect(&url).await.unwrap();
    let clock = Arc::new(ManualClock::new(Timestamp::now()));
    (dir, db, clock)
}

async fn build_app(
    dir: &TempDir,
    db: &Database,
    clock: Arc<ManualClock>,
    assistant: Arc<dyn Assistant>,
    plugins: Vec<Arc<dyn OpenSecondPlugin>>,
) -> AppState {
    let deps = Dependencies {
        clock,
        random: Arc::new(OsRandom),
        assistant,
        secrets_dir: dir.path().join("secrets"),
        home: Some(dir.path().join("home")),
        ..Dependencies::default()
    };
    let deps = Dependencies { plugins, ..deps };
    let state = AppState::new(db, deps, AuthMode::Enforce);
    state.plugins().boot().await.unwrap();
    state
}

async fn send_req(router: &Router, req: Request<Body>) -> (u16, String) {
    let response = router.clone().oneshot(req).await.unwrap();
    let status = response.status().as_u16();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

#[tokio::test]
async fn plugin_registry_rejects_bad_ddl_undeclared_capabilities_and_duplicate_tools() {
    let (_dir, db, clock) = setup_db().await;
    let live = LiveHub::default();
    let clk: Arc<dyn Clock> = clock;

    // Unprefixed SQL DDL is rejected during boot migrations.
    let bad_unprefixed = Arc::new(BadDdlPlugin {
        manifest: PluginManifest {
            id: Cow::Borrowed("bad-ddl"),
            name: Cow::Borrowed("Bad DDL"),
            version: Cow::Borrowed("0.1.0"),
            description: Cow::Borrowed("Creates unprefixed table"),
            capabilities: Cow::Borrowed(&[Capability::PluginStorage]),
            hooks: Cow::Borrowed(&[]),
            migrations: Cow::Borrowed(&[MigrationMeta {
                version: 1,
                name: Cow::Borrowed("bad"),
            }]),
            ui_slots: Cow::Borrowed(&[]),
            settings_schema: None,
            default_enabled: true,
        },
        sql: "CREATE TABLE rogue_table (id INTEGER PRIMARY KEY);",
    });
    let err = PluginRegistry::new(
        db.clone(),
        live.clone(),
        Arc::clone(&clk),
        vec![bad_unprefixed],
    )
    .boot()
    .await
    .unwrap_err();
    assert!(
        matches!(err, PluginError::Migration(_)),
        "expected migration error, got {err:?}"
    );

    // Foreign plugin prefix DDL is also rejected.
    let bad_foreign = Arc::new(BadDdlPlugin {
        manifest: PluginManifest {
            id: Cow::Borrowed("bad-foreign"),
            name: Cow::Borrowed("Bad Foreign DDL"),
            version: Cow::Borrowed("0.1.0"),
            description: Cow::Borrowed("Creates another plugin's table"),
            capabilities: Cow::Borrowed(&[Capability::PluginStorage]),
            hooks: Cow::Borrowed(&[]),
            migrations: Cow::Borrowed(&[MigrationMeta {
                version: 1,
                name: Cow::Borrowed("bad"),
            }]),
            ui_slots: Cow::Borrowed(&[]),
            settings_schema: None,
            default_enabled: true,
        },
        sql: "CREATE TABLE plugin_demo_stolen (id INTEGER PRIMARY KEY);",
    });
    let err = PluginRegistry::new(
        db.clone(),
        live.clone(),
        Arc::clone(&clk),
        vec![bad_foreign],
    )
    .boot()
    .await
    .unwrap_err();
    assert!(matches!(err, PluginError::Migration(_)));

    // Undeclared capability for routes fails with CapabilityDenied.
    let err = PluginRegistry::new(
        db.clone(),
        live.clone(),
        Arc::clone(&clk),
        vec![Arc::new(UndeclaredRoutesPlugin)],
    )
    .boot()
    .await
    .unwrap_err();
    assert!(matches!(
        err,
        PluginError::CapabilityDenied {
            capability: Capability::RegisterRoutes,
            ..
        }
    ));

    // Colliding with a built-in core tool name ("rooms") fails deterministically at boot.
    let err = PluginRegistry::new(
        db.clone(),
        live.clone(),
        Arc::clone(&clk),
        vec![Arc::new(DuplicateToolPlugin { tool_name: "rooms" })],
    )
    .boot()
    .await
    .unwrap_err();
    assert!(matches!(err, PluginError::DuplicateTool(ref name) if name == "rooms"));

    // Colliding with another plugin's tool ("demo_echo") fails deterministically at boot.
    let err = PluginRegistry::new(
        db,
        live,
        clk,
        vec![
            Arc::new(DemoPlugin::new()),
            Arc::new(DuplicateToolPlugin {
                tool_name: "demo_echo",
            }),
        ],
    )
    .boot()
    .await
    .unwrap_err();
    assert!(matches!(err, PluginError::DuplicateTool(ref name) if name == "demo_echo"));
}

#[tokio::test]
async fn before_turn_context_enforces_timeouts_budget_ordering_and_injects_into_talk() {
    let (_dir, db, clock) = setup_db().await;
    let live = LiveHub::default();
    let demo = Arc::new(DemoPlugin::new());
    let registry = PluginRegistry::with_hook_config(
        db.clone(),
        live,
        clock as Arc<dyn Clock>,
        vec![
            Arc::clone(&demo) as Arc<dyn OpenSecondPlugin>,
            Arc::new(AlphaFastContextPlugin),
            Arc::new(SlowContextPlugin {
                delay: Duration::from_millis(500),
            }),
        ],
        HookBusConfig {
            per_plugin_timeout: Duration::from_millis(150),
            total_context_timeout: Duration::from_millis(250),
            ..HookBusConfig::default()
        },
    );
    registry.boot().await.unwrap();

    let started = Instant::now();
    let frames = registry
        .hooks()
        .before_turn_context(&TurnContextInput {
            room: RoomId::MAIN,
            message_id: opensecond_core::MessageId::new(1),
            prompt_preview: "hello".to_owned(),
            active_task_id: None,
            project: None,
            remaining_token_budget: 220,
            actor_agent_id: None,
            readable_scope: opensecond_core::memory::recall::ReadableScope::Space {
                space: opensecond_core::SpaceId::PERSONAL,
                room_cutoff: None,
            },
            has_guests_in_room: false,
        })
        .await;
    let elapsed = started.elapsed();
    assert!(
        elapsed < Duration::from_millis(380),
        "before_turn_context took too long: {elapsed:?}"
    );

    // Priority 90 ties between alpha-ctx (z-same-prio) and demo (a-high), so alpha-ctx wins on
    // source_plugin ASC, then demo a-high, then demo b-low (50+20+150 = 220 tokens <= 220);
    // 50_000-token frame is excluded; slow-ctx frame is dropped on timeout.
    let ordered: Vec<(&str, &str)> = frames
        .iter()
        .map(|f| (f.source_plugin.as_ref(), f.id.as_str()))
        .collect();
    assert_eq!(
        ordered,
        vec![
            ("alpha-ctx", "z-same-prio"),
            ("demo", "a-high"),
            ("demo", "b-low"),
        ]
    );

    // Health check reflects SlowContextPlugin timeout failure while DemoPlugin stays Healthy.
    let list = registry.list().await;
    let slow_desc = list.iter().find(|d| d.id == "slow-ctx").unwrap();
    assert_eq!(slow_desc.health.status, ApiHealthStatus::Degraded);
    assert!(slow_desc.health.total_failures >= 1);
    let demo_desc = list.iter().find(|d| d.id == "demo").unwrap();
    assert_eq!(demo_desc.health.status, ApiHealthStatus::Healthy);

    // Now wire a full AppState with DemoPlugin + AlphaFastContextPlugin + RecordingAssistant and
    // run TalkService::talk to verify prompt injection end-to-end.
    let (dir2, db2, clock2) = setup_db().await;
    let assistant = Arc::new(RecordingAssistant::default());
    let demo2 = Arc::new(DemoPlugin::new());
    let state = build_app(
        &dir2,
        &db2,
        clock2,
        Arc::clone(&assistant) as Arc<dyn Assistant>,
        vec![
            Arc::clone(&demo2) as Arc<dyn OpenSecondPlugin>,
            Arc::new(AlphaFastContextPlugin),
        ],
    )
    .await;

    state
        .talk()
        .talk(RoomId::MAIN, "Status check".to_owned(), None)
        .await
        .unwrap();
    state.talk().idle().await;
    state.talk().pushed().await;
    state.plugins().hooks().drain(Duration::from_secs(2)).await;

    let prompts = assistant.prompts.lock().unwrap().clone();
    assert_eq!(prompts.len(), 1);
    assert!(prompts[0].starts_with("[Plugin Context]"));
    assert!(prompts[0].contains("(alpha-ctx:z-same-prio) Alpha equal-priority context"));
    assert!(prompts[0].contains("(demo:a-high) Primary demo frame"));
    assert!(prompts[0].contains("Status check"));
    assert!(!prompts[0].contains("Should exceed budget"));
}

#[tokio::test]
async fn after_turn_panic_is_contained_and_reflected_in_plugin_health() {
    let (dir, db, clock) = setup_db().await;
    let assistant = Arc::new(RecordingAssistant::default());
    let demo = Arc::new(DemoPlugin::new());
    let panic_plugin = Arc::new(PanickingAfterTurnPlugin);

    let state = build_app(
        &dir,
        &db,
        clock,
        Arc::clone(&assistant) as Arc<dyn Assistant>,
        vec![
            Arc::clone(&demo) as Arc<dyn OpenSecondPlugin>,
            Arc::clone(&panic_plugin) as Arc<dyn OpenSecondPlugin>,
        ],
    )
    .await;

    // Run 3 turns to trigger circuit breaker (default threshold = 3) while keeping server alive.
    for idx in 1..=3 {
        state
            .talk()
            .talk(RoomId::MAIN, format!("Turn {idx}"), None)
            .await
            .unwrap();
        state.talk().idle().await;
        state.talk().pushed().await;
    }
    tokio::time::sleep(Duration::from_millis(80)).await;

    let demo_turns = demo.state.after_turns.lock().unwrap().clone();
    assert_eq!(demo_turns.len(), 3);
    assert!(
        demo_turns
            .iter()
            .all(|t| t.outcome == TurnOutcome::Replied && t.reply_message_id.is_some())
    );
    assert_eq!(
        demo_turns[0].reply_preview.as_deref(),
        Some("Handled turn cleanly.")
    );

    let router = opensecond_server::app::router(state.clone(), Duration::from_secs(10));
    let session = state
        .auth()
        .open_session(&opensecond_core::DeviceDetails::new(
            Some("test-laptop"),
            Some("Test"),
            Some("laptop-1"),
        ))
        .await
        .unwrap();
    let req = Request::builder()
        .method(Method::GET)
        .uri(paths::PLUGINS)
        .header(
            "authorization",
            format!("Bearer {}", session.tokens.access.as_str()),
        )
        .body(Body::empty())
        .unwrap();
    let (status, body) = send_req(&router, req).await;
    assert_eq!(status, 200);
    let page: PluginsPage = serde_json::from_str(&body).unwrap();
    let panic_desc = page.plugins.iter().find(|p| p.id == "panic-after").unwrap();
    assert_eq!(panic_desc.health.status, ApiHealthStatus::CircuitOpen);
    assert!(panic_desc.health.total_failures >= 3);
    assert!(
        panic_desc
            .health
            .last_error
            .as_deref()
            .is_some_and(|e| e.contains("after_turn panicked"))
    );

    let demo_desc = page.plugins.iter().find(|p| p.id == "demo").unwrap();
    assert_eq!(demo_desc.health.status, ApiHealthStatus::Healthy);
}

#[tokio::test]
async fn on_task_event_runs_post_commit_and_on_signal_event_runs_from_wake() {
    let (dir, db, clock) = setup_db().await;
    let assistant = Arc::new(RecordingAssistant::default());
    let demo = Arc::new(DemoPlugin::new());
    demo.bind_task_reader_from_db(&db);

    let state = build_app(
        &dir,
        &db,
        clock,
        assistant,
        vec![Arc::clone(&demo) as Arc<dyn OpenSecondPlugin>],
    )
    .await;

    let made = state
        .tasks()
        .create(
            NewTask {
                title: "Verify microkernel task hook".to_owned(),
                ..NewTask::default()
            },
            Who::Person,
        )
        .await
        .unwrap();
    state
        .tasks()
        .update(
            made.id,
            TaskChange::status(Status::Working),
            Who::Assistant,
            Some("Started"),
        )
        .await
        .unwrap();
    state
        .tasks()
        .set_plan(
            made.id,
            vec![NewStep {
                title: "Wire hooks".to_owned(),
                state: Some(StepState::Doing),
                note: None,
                link: None,
                steps: Vec::new(),
            }],
            None,
            Who::Assistant,
        )
        .await
        .unwrap();
    state
        .tasks()
        .done(made.id, "All verified", Who::Person)
        .await
        .unwrap();

    state
        .wake()
        .event(RoomId::MAIN, "important", "Upstream deployment alert")
        .await
        .unwrap();

    // Let background tracked hook tasks complete before assertions.
    tokio::time::sleep(Duration::from_millis(100)).await;

    let task_events = demo.state.task_events.lock().unwrap().clone();
    let kinds: Vec<TaskLifecycleKind> = task_events.iter().map(|e| e.kind).collect();
    assert!(kinds.contains(&TaskLifecycleKind::Created), "{kinds:?}");
    assert!(
        kinds.contains(&TaskLifecycleKind::StatusChanged),
        "{kinds:?}"
    );
    assert!(kinds.contains(&TaskLifecycleKind::PlanSet), "{kinds:?}");
    assert!(kinds.contains(&TaskLifecycleKind::Done), "{kinds:?}");

    // Post-commit guarantee: plugin's TaskReader observed the committed title and wrote rows
    // into isolated plugin_demo_notes.
    let titles = demo.state.task_reader_titles.lock().unwrap().clone();
    assert!(
        titles.iter().any(|t| t == "Verify microkernel task hook"),
        "{titles:?}"
    );
    let stored_rows = demo
        .state
        .store
        .get()
        .unwrap()
        .query(
            "SELECT body FROM plugin_demo_notes ORDER BY id ASC",
            Vec::new(),
        )
        .await
        .unwrap();
    assert!(stored_rows.len() >= 4, "{stored_rows:?}");

    let signals = demo.state.signal_events.lock().unwrap().clone();
    assert_eq!(signals.len(), 1);
    assert_eq!(signals[0].source, "wake:important");
    assert_eq!(signals[0].urgency, SignalUrgency::High);
    assert_eq!(signals[0].room, Some(RoomId::MAIN));
    assert!(signals[0].summary.contains("Upstream deployment alert"));
}

#[tokio::test]
async fn plugin_http_routes_discovery_mcp_tool_sse_and_shutdown() {
    let (dir, db, clock) = setup_db().await;
    let assistant = Arc::new(RecordingAssistant::default());
    let demo = Arc::new(DemoPlugin::new());
    demo.bind_task_reader_from_db(&db);
    let state = build_app(
        &dir,
        &db,
        clock,
        assistant,
        vec![Arc::clone(&demo) as Arc<dyn OpenSecondPlugin>],
    )
    .await;

    // Insert a sample row via plugin store so GET /api/plugins/demo/ping returns non-zero count.
    demo.state
        .store
        .get()
        .unwrap()
        .execute(
            "INSERT INTO plugin_demo_notes (body) VALUES (?)",
            vec![SqlParam::Text("seed-note".to_owned())],
        )
        .await
        .unwrap();

    let router = opensecond_server::app::router(state.clone(), Duration::from_secs(10));
    let session = state
        .auth()
        .open_session(&opensecond_core::DeviceDetails::new(
            Some("test-laptop"),
            Some("Test"),
            Some("laptop-1"),
        ))
        .await
        .unwrap();
    let bearer = format!("Bearer {}", session.tokens.access.as_str());

    // Unauthenticated plugin route returns 401.
    let (unauth_status, _) = send_req(
        &router,
        Request::get("/api/plugins/demo/ping")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(unauth_status, 401);

    // Authenticated GET /api/plugins returns manifest, mounted prefix, slots, and health.
    let (status, body) = send_req(
        &router,
        Request::get(paths::PLUGINS)
            .header("authorization", &bearer)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, 200);
    let page: PluginsPage = serde_json::from_str(&body).unwrap();
    assert_eq!(page.plugins.len(), 1);
    let desc = &page.plugins[0];
    assert_eq!(desc.id, "demo");
    assert_eq!(desc.route_prefix.as_deref(), Some("/api/plugins/demo"));
    assert_eq!(desc.ui_slots.len(), 2);
    assert_eq!(desc.health.status, ApiHealthStatus::Healthy);

    // Authenticated /api/plugins/demo/ping reads plugin_demo_notes and setting.
    let (ping_status, ping_body) = send_req(
        &router,
        Request::get("/api/plugins/demo/ping")
            .header("authorization", &bearer)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(ping_status, 200);
    let ping: PingResponse = serde_json::from_str(&ping_body).unwrap();
    assert_eq!(ping.plugin, "demo");
    assert_eq!(ping.notes_count, 1);
    assert_eq!(ping.setting.as_deref(), Some("phase0"));

    // Runtime OpenAPI document includes mounted plugin paths.
    let (oa_status, oa_body) = send_req(
        &router,
        Request::get("/api/openapi.json")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(oa_status, 200);
    let oa_doc: Value = serde_json::from_str(&oa_body).unwrap();
    assert!(
        oa_doc["paths"]["/api/plugins/demo/ping"].is_object(),
        "expected /api/plugins/demo/ping in runtime OpenAPI"
    );

    // Dynamic MCP ToolRegistry exposes demo_echo on /mcp/opensecond and executes it.
    let agent_token = state
        .execution_tokens()
        .issue_or_reuse_chat(
            opensecond_core::execution::ExecutionIdentity {
                actor_agent_id: opensecond_core::agents::AgentId::MAIN,
                space_id: opensecond_core::SpaceId::PERSONAL,
                scope_id: RoomId::MAIN,
                thread_id: Some(RoomId::MAIN),
                run_id: None,
                session_id: None,
                runtime_kind: opensecond_core::execution::RuntimeKind::ChatTurn,
                policy: opensecond_core::execution::ExecutionPolicy::Interactive,
                lane: opensecond_server::services::agent_turns::direct_dm_lane(
                    RoomId::MAIN,
                    opensecond_core::agents::AgentId::MAIN,
                ),
                fence_token: 1,
                delegation: None,
                is_guest: false,
            },
            opensecond_core::execution::EndpointKind::Room,
            None,
            None,
        )
        .unwrap();
    let agent_bearer = format!("Bearer {}", agent_token.as_str());
    let (_, init_body) = send_req(
        &router,
        Request::post(paths::MCP_ROOM)
            .header("authorization", &agent_bearer)
            .header("content-type", "application/json")
            .header("accept", "application/json, text/event-stream")
            .body(Body::from(
                json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} })
                    .to_string(),
            ))
            .unwrap(),
    )
    .await;
    let init_rpc: RpcResponse = serde_json::from_str(&init_body).unwrap();
    let _: InitializeResult = serde_json::from_value(init_rpc.result.unwrap()).unwrap();

    let (_, list_body) = send_req(
        &router,
        Request::post(paths::MCP_ROOM)
            .header("authorization", &agent_bearer)
            .header("content-type", "application/json")
            .header("accept", "application/json, text/event-stream")
            .body(Body::from(
                json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {} })
                    .to_string(),
            ))
            .unwrap(),
    )
    .await;
    let list_rpc: RpcResponse = serde_json::from_str(&list_body).unwrap();
    let tools_list: ToolsList = serde_json::from_value(list_rpc.result.unwrap()).unwrap();
    assert!(
        !tools_list.tools.iter().any(|t| t.name == "demo_echo"),
        "demo_echo should be lazy by default rather than eager in tools/list"
    );
    let more_desc = tools_list
        .tools
        .iter()
        .find(|t| t.name == "more_tools")
        .map_or_default(|t| t.description.as_str());
    assert!(
        more_desc.contains("demo_echo"),
        "demo_echo missing from more_tools: {more_desc}"
    );

    let (call_status, call_body) = send_req(
        &router,
        Request::post(paths::MCP_ROOM)
            .header("authorization", &agent_bearer)
            .header("content-type", "application/json")
            .header("accept", "application/json, text/event-stream")
            .body(Body::from(
                json!({
                    "jsonrpc": "2.0",
                    "id": 3,
                    "method": "tools/call",
                    "params": { "name": "demo_echo", "arguments": { "text": "hello-phase0" } }
                })
                .to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(call_status, 200);
    let call_rpc: RpcResponse = serde_json::from_str(&call_body).unwrap();
    let tool_res: CallToolResult = serde_json::from_value(call_rpc.result.unwrap()).unwrap();
    assert_eq!(tool_res.content[0].as_text(), Some("demo:hello-phase0"));
    assert_eq!(
        demo.state.echo_calls.lock().unwrap().as_slice(),
        &["hello-phase0"]
    );

    // Subscribe to GET /api/live?room=1&v=3 and trigger POST /api/plugins/demo/emit to verify SSE
    // emits `event: plugin_event` with PluginLiveEvent JSON.
    let sse_response = router
        .clone()
        .oneshot(
            Request::get("/api/live?room=1&v=3")
                .header("authorization", &bearer)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(sse_response.status(), 200);
    let mut sse_body = sse_response.into_body();

    let (emit_status, _) = send_req(
        &router,
        Request::post("/api/plugins/demo/emit")
            .header("authorization", &bearer)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(emit_status, 200);

    let mut buffer = String::new();
    let plugin_evt: PluginLiveEvent = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            while let Some(end) = buffer.find("\n\n") {
                let block: String = buffer.drain(..end + 2).collect();
                let mut evt_name: Option<String> = None;
                let mut data_lines: Vec<String> = Vec::new();
                for line in block.lines() {
                    if let Some(ev) = line.strip_prefix("event: ") {
                        evt_name = Some(ev.to_owned());
                    } else if let Some(d) = line.strip_prefix("data: ") {
                        data_lines.push(d.to_owned());
                    }
                }
                if evt_name.as_deref() == Some(opensecond_api::plugins::PLUGIN_EVENT) {
                    return serde_json::from_str::<PluginLiveEvent>(&data_lines.join("\n"))
                        .unwrap();
                }
            }
            let frame = sse_body.frame().await.unwrap().unwrap();
            if let Ok(chunk) = frame.into_data() {
                buffer.push_str(std::str::from_utf8(&chunk).unwrap());
            }
        }
    })
    .await
    .expect("received plugin_event SSE frame on /api/live");

    assert_eq!(plugin_evt.plugin_id, "demo");
    assert_eq!(plugin_evt.topic, "demo.pinged");
    assert_eq!(plugin_evt.payload, json!({ "ok": true }));

    // Graceful shutdown hook runs during server drain.
    state.plugins().shutdown(Duration::from_secs(2)).await;
    assert!(*demo.state.shutdown_called.lock().unwrap());
}

#[derive(Debug)]
struct ScriptedGatePlugin {
    manifest: PluginManifest,
    answer: GateScript,
}

#[derive(Clone, Copy, Debug)]
enum GateScript {
    Hold,
    Panic,
    Slow,
}

const GATE_CAPS: &[Capability] = &[Capability::GateWakes];
const GATE_HOOKS: &[HookKind] = &[HookKind::WakeGate];

fn gate_plugin(id: &'static str, answer: GateScript) -> Arc<dyn OpenSecondPlugin> {
    Arc::new(ScriptedGatePlugin {
        manifest: PluginManifest {
            id: Cow::Borrowed(id),
            name: Cow::Borrowed("Scripted gate"),
            version: Cow::Borrowed("0.1.0"),
            description: Cow::Borrowed("Answers the wake gate as scripted."),
            capabilities: Cow::Borrowed(GATE_CAPS),
            hooks: Cow::Borrowed(GATE_HOOKS),
            migrations: Cow::Borrowed(&[]),
            ui_slots: Cow::Borrowed(&[]),
            settings_schema: None,
            default_enabled: true,
        },
        answer,
    })
}

#[derive(Debug)]
struct ScriptedGate(GateScript);

impl WakeGateHook for ScriptedGate {
    fn wake_gate<'a>(
        &'a self,
        input: &'a WakeGateInput,
    ) -> BoxFuture<'a, Result<WakeGateAction, PluginError>> {
        Box::pin(async move {
            match self.0 {
                GateScript::Hold => Ok(WakeGateAction::Hold {
                    until: input.now + jiff::SignedDuration::from_mins(10),
                }),
                GateScript::Panic => {
                    #[expect(clippy::panic, reason = "tests that a panicking gate fails open")]
                    {
                        panic!("intentional panic inside a wake gate");
                    }
                }
                GateScript::Slow => {
                    tokio::time::sleep(Duration::from_secs(2)).await;
                    Ok(WakeGateAction::Hold { until: input.now })
                }
            }
        })
    }

    fn wake_posted<'a>(
        &'a self,
        _event: &'a WakePostedEvent,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async { Ok(()) })
    }
}

impl OpenSecondPlugin for ScriptedGatePlugin {
    fn manifest(&self) -> &PluginManifest {
        &self.manifest
    }

    fn init<'a>(&'a self, _ctx: &'a PluginContext) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async { Ok(()) })
    }

    fn register_hooks(&self, hooks: &mut HookRegistrar<'_>) -> Result<(), PluginError> {
        hooks.on_wake_gate(Arc::new(ScriptedGate(self.answer)))
    }
}

fn gate_input(now: Timestamp) -> WakeGateInput {
    WakeGateInput {
        room: RoomId::MAIN,
        events: vec![WakeGateEvent {
            id: 1,
            kind: "recheck".to_owned(),
            text: "Recheck an ask".to_owned(),
            at: now,
        }],
        now,
        wakes_last_hour: 0,
        quiet: false,
    }
}

#[tokio::test]
async fn wake_gates_fail_open_on_a_panic_or_a_late_answer() {
    let (dir, db, clock) = setup_db().await;
    let assistant = Arc::new(RecordingAssistant::default());
    let holding = build_app(
        &dir,
        &db,
        Arc::clone(&clock),
        Arc::clone(&assistant) as Arc<dyn Assistant>,
        vec![gate_plugin("gate-hold", GateScript::Hold)],
    )
    .await;
    let now = clock.now();
    assert!(matches!(
        holding.plugins().hooks().wake_gate(&gate_input(now)).await,
        WakeGateAction::Hold { .. }
    ));

    let (dir2, db2, clock2) = setup_db().await;
    let failing = build_app(
        &dir2,
        &db2,
        Arc::clone(&clock2),
        assistant as Arc<dyn Assistant>,
        vec![
            gate_plugin("gate-hold", GateScript::Hold),
            gate_plugin("gate-panic", GateScript::Panic),
            gate_plugin("gate-slow", GateScript::Slow),
        ],
    )
    .await;
    let started = Instant::now();
    assert_eq!(
        failing
            .plugins()
            .hooks()
            .wake_gate(&gate_input(clock2.now()))
            .await,
        WakeGateAction::Wake
    );
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "a late gate is not waited for"
    );
}

#[tokio::test]
async fn the_wake_plugin_keeps_a_shadow_receipt_and_joins_the_turn_outcome() {
    let (dir, db, clock) = setup_db().await;
    let assistant = Arc::new(RecordingAssistant::default());
    let state = build_app(
        &dir,
        &db,
        Arc::clone(&clock),
        Arc::clone(&assistant) as Arc<dyn Assistant>,
        vec![
            Arc::new(opensecond_plugin_wake::WakePlugin::new()) as Arc<dyn OpenSecondPlugin>,
            Arc::new(opensecond_plugin_lab::LabPlugin::new()) as Arc<dyn OpenSecondPlugin>,
        ],
    )
    .await;
    let router = opensecond_server::app::router(state.clone(), Duration::from_secs(10));
    let session = state
        .auth()
        .open_session(&opensecond_core::DeviceDetails::new(
            Some("test-laptop"),
            Some("Test"),
            Some("laptop-1"),
        ))
        .await
        .unwrap();
    let bearer = format!("Bearer {}", session.tokens.access.as_str());
    let (status, body) = send_req(
        &router,
        Request::post("/api/plugins/wake/config")
            .header("authorization", &bearer)
            .header("content-type", "application/json")
            .body(Body::from(r#"{"mode":"shadow"}"#))
            .unwrap(),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["mode"],
        "shadow"
    );
    // A recheck is below the gate's floor, so shadow mode keeps the receipt and wakes as before.
    state
        .wake()
        .event(
            RoomId::MAIN,
            "recheck",
            "Recheck an ask against what is true now",
        )
        .await
        .unwrap();
    clock.advance(jiff::SignedDuration::from_mins(2));
    state.wake().tick().await.unwrap();
    state.talk().idle().await;
    assert_eq!(
        assistant.prompts.lock().unwrap().len(),
        1,
        "shadow still wakes"
    );

    let mut receipts = Value::Null;
    for _ in 0..50 {
        let (status, body) = send_req(
            &router,
            Request::get("/api/plugins/wake/receipts")
                .header("authorization", &bearer)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(status, 200, "{body}");
        receipts = serde_json::from_str(&body).unwrap();
        if receipts["receipts"][0]["outcome"].is_string() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let receipt = &receipts["receipts"][0];
    assert_eq!(receipt["mode"], "shadow");
    assert_eq!(receipt["applied"], "wake");
    assert_eq!(receipt["outcome"], "replied", "{receipt}");
    assert!(receipt["messageId"].is_i64());
    let recheck = receipt["events"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["kind"] == "recheck")
        .unwrap();
    assert_ne!(recheck["decision"], "wake_now", "{receipt}");
    let disagrees = receipt["verdict"] != "wake" && receipt["verdict"] != "ask";

    // The Lab reads the same receipt in its Wake stage.
    let (status, body) = send_req(
        &router,
        Request::get("/api/lab/trace?stage=wake")
            .header("authorization", &bearer)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let trace: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(trace["receipts"][0]["stage"], "wake");
    assert_eq!(trace["receipts"][0]["anomaly"], disagrees);
}

#[tokio::test]
async fn an_active_wake_gate_holds_a_batch_below_its_floor() {
    let (dir, db, clock) = setup_db().await;
    let assistant = Arc::new(RecordingAssistant::default());
    let state = build_app(
        &dir,
        &db,
        Arc::clone(&clock),
        Arc::clone(&assistant) as Arc<dyn Assistant>,
        vec![
            Arc::new(opensecond_plugin_wake::WakePlugin::new()) as Arc<dyn OpenSecondPlugin>,
            Arc::new(opensecond_plugin_lab::LabPlugin::new()) as Arc<dyn OpenSecondPlugin>,
        ],
    )
    .await;
    let router = opensecond_server::app::router(state.clone(), Duration::from_secs(10));
    let session = state
        .auth()
        .open_session(&opensecond_core::DeviceDetails::new(
            Some("test-laptop"),
            Some("Test"),
            Some("laptop-1"),
        ))
        .await
        .unwrap();
    let bearer = format!("Bearer {}", session.tokens.access.as_str());
    let (status, body) = send_req(
        &router,
        Request::get("/api/plugins/wake/summary")
            .header("authorization", &bearer)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["config"]["mode"],
        "active"
    );

    let room = db.rooms().create("Atlas", clock.now()).await.unwrap().id;
    state
        .wake()
        .event(room, "recheck", "Recheck an ask against what is true now")
        .await
        .unwrap();
    clock.advance(jiff::SignedDuration::from_mins(2));
    state.wake().tick().await.unwrap();
    state.talk().idle().await;
    let prompts = assistant.prompts.lock().unwrap().clone();
    assert!(
        prompts.iter().all(|p| !p.contains("Recheck an ask")),
        "the recheck waits: {prompts:?}"
    );
    assert_eq!(state.wake().pending().await.unwrap(), 1);
    let mut receipt = Value::Null;
    for _ in 0..50 {
        let (status, body) = send_req(
            &router,
            Request::get("/api/plugins/wake/receipts")
                .header("authorization", &bearer)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(status, 200, "{body}");
        receipt = serde_json::from_str::<Value>(&body).unwrap()["receipts"][0].clone();
        if receipt.is_object() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(receipt["mode"], "active", "{receipt}");
    assert_eq!(receipt["applied"], "hold", "{receipt}");
}
