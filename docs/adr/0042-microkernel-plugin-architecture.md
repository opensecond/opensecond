# 0042. Microkernel and Built-in Plugin Architecture

- Status: Accepted (Implemented)
- Date: 2026-12-06
- Builds on: [ADR 0002](0002-rust-server.md) (Rust server), [ADR 0003](0003-monorepo-layout.md) (monorepo layout), [ADR 0009](0009-mcp-settings-and-state-groundwork.md) (MCP, settings, and state registries), [ADR 0014](0014-agent-runtime-and-wake-rule.md) (agent runtime and wake rule), [ADR 0015](0015-tasks-projects-and-plan.md) (tasks, projects, and plan), [ADR 0035](0035-task-plans.md) (task plans), [ADR 0038](0038-conversation-tree-and-hut-execution.md) (conversation tree and hut execution), [ADR 0040](0040-electron-desktop-and-design-system.md) (Electron desktop and Design System), [ADR 0041](0041-three-plane-infrastructure-ux.md) (three-plane infrastructure UX and Connections plane)

## Context

OpenSecond started with clean vertical seams under [ADR 0002](0002-rust-server.md) and [ADR 0009](0009-mcp-settings-and-state-groundwork.md): typed constructor injection in `opensecond-server`, pure domain logic in `opensecond-core`, schema ownership in `opensecond-db`, and one registry each for MCP tools, settings actions, and state sections.

As product surface area expanded across rooms, tasks, runners, messaging, memory, and desktop/mobile clients, those flat registries turned into structural scaling bottlenecks:

1. **Monolithic service wiring and state aggregation.** `crates/opensecond-server/src/services/mod.rs` now exports 95 flat service modules, and `AppState` (`Inner` in `crates/opensecond-server/src/app.rs`) holds 87 concrete service and store fields constructed in one place. `StateService` (`crates/opensecond-server/src/services/state.rs`, `Sections`) requires editing the central struct whenever a feature adds state to `GET /api/state`.
2. **Central manual dispatch lists.**
   - `crates/opensecond-server/src/mcp/tools/mod.rs` manually enumerates 128 `tool(...)` entries inside `room_tools()` (annotated with `#[expect(clippy::too_many_lines)]`), alongside separate lists for `family_tools()`, `runner_tools()`, `agent_tools()`, and `agent_worker_tools()` (`crates/opensecond-server/src/mcp/tools/agent_set.rs`).
   - `crates/opensecond-server/src/routes/mod.rs` manually wires 58 route modules inside `api()` on `utoipa_axum::router::OpenApiRouter`.
   - `crates/opensecond-server/src/settings/mod.rs` manually registers 36 `Action` instances plus a parallel `ORDER` slice.
3. **Hard-wired turn context and cross-domain coupling.** Prompt and turn assembly in `ClaudeAssistant` (`crates/opensecond-server/src/services/claude/mod.rs`, `start` / `system_prompt` / `with_context`), `HutAssistant` (`crates/opensecond-server/src/services/hut_turns.rs`, `run_turn`), and `TalkService` (`crates/opensecond-server/src/services/talk.rs`) pulls context from concrete optional fields (`ProfileService`, `LearningService`, `NodeService`, `RoomContextService`). Task transitions in `TaskService` (`crates/opensecond-server/src/services/tasks/mod.rs`) and inbound signals in `WakeService` (`crates/opensecond-server/src/services/wake.rs`) and `services/messaging/news.rs` call sibling services directly rather than publishing typed lifecycle events.
4. **Single monolithic migration history.** `crates/opensecond-db/src/migration/mod.rs` runs 43 sequential migrations under one `Migrator`, binding experimental or optional domain tables directly to the core server schema.
5. **Hardcoded Desktop and Mobile UI shells.** `apps/desktop/src/app/routes.ts` enumerates 31 `DesktopRoute` kinds and 13 `SettingsPane` variants; `apps/desktop/src/app/RouteOutlet.tsx`, `apps/desktop/src/app/WorkspaceShell.tsx`, `apps/desktop/src/features/shell/WorkspaceSidebar.tsx`, `apps/desktop/src/features/chat/ChatRoomView.tsx`, `apps/desktop/src/features/shell/SpotlightDialog.tsx`, and `apps/desktop/src/features/settings/pluginsCatalog.ts` hardcode panels, sidebars, right-rails, badges, commands, and integration entries. `apps/mobile/src/navigation/` and `apps/mobile/src/features/` mirror similar static enumerations.

Upcoming capabilities—starting with **Focus** (attention stack, task-plan DAG, drift detection, turn scoring), pluggable **Memory/Retrieval** backends, **Briefings/Digests**, and external **Connector Bridges**—will amplify merge contention, risk latency regressions on the critical turn path, and prevent clean third-party extensibility unless OpenSecond introduces an explicit microkernel boundary.

## Decision

We adopt a **two-layer VS Code-style Microkernel + Built-in Plugin Architecture** across `opensecond-server`, `opensecond-db`, `apps/desktop`, and `apps/mobile`.

### Two-Layer Architecture: Compile-Time First, Out-of-Process Ready

```
+-------------------------------------------------------------------------+
|                    Clients (apps/desktop, apps/mobile)                  |
|   <PluginSlot> hosts: chat.rightRail, sidebar.section, task.badge,      |
|                       command.palette, settings.panel                   |
+------------------------------------+------------------------------------+
                                     | HTTP (/api/plugins/*) + LiveHub SSE
+------------------------------------v------------------------------------+
|                     OpenSecond Microkernel (opensecond-server)              |
|  PluginRegistry | HookBus | ToolRegistry | KernelEventBus | PluginStore |
+--------+---------------------------------------------------+------------+
         | In-process Rust traits (Phase 1)                  | MCP + IPC (Phase 2)
         v                                                   v
+--------------------------------------+   +------------------------------+
| Built-in Plugins (plugins/*)         |   | ExternalPluginAdapter        |
| implementing OpenSecondPlugin        |   | (local MCP + loopback HTTP)  |
|   - opensecond-plugin-focus (first)    |   |   - Third-party / remote     |
|   - opensecond-plugin-memory           |   |     extensions               |
|   - opensecond-plugin-briefings        |   +------------------------------+
+--------------------------------------+
```

1. **Phase 1 (Immediate): Compile-time built-in Rust workspace crates (`plugins/*`, package names `opensecond-plugin-*`).**
   - Every built-in domain plugin lives in its own workspace crate at `plugins/<short-name>` matching `Cargo.toml`'s `members = ["apps/hands", "crates/*", "plugins/*", "xtask"]` glob and depends only on `crates/opensecond-plugin-sdk` plus shared wire/domain DTOs (`opensecond-core`, `opensecond-api`). Plugins never depend (directly or transitively) on `opensecond-server`, `opensecond-db`, or sibling plugins, enforced by `crates/opensecond-plugin-sdk/tests/workspace_boundaries.rs`.
   - Built-in plugins execute in-process with **zero IPC or JSON serialization overhead** on hot turn paths (`before_turn_context` passes typed Rust structs by value/reference) while honoring strict trait, storage, timeout, and UI boundaries from day one.
   - Single-binary sidecar distribution (`opensecond-server`, [ADR 0030](0030-the-hut-inside-the-app.md)) stays intact: no extra runtime daemons are required to boot a hut, and built-in plugins can still be enabled, disabled, and inspected per hut under the `Connections` plane ([ADR 0041](0041-three-plane-infrastructure-ux.md)).
2. **Phase 2 (Evolution Path): Out-of-process / third-party plugins over local MCP + HTTP/IPC.**
   - External plugins execute out-of-process, speaking local MCP for tools and lifecycle hooks plus loopback HTTP/IPC for scoped API routes and declarative UI slot payloads.
   - They implement the **exact same `PluginManifest`**, **same 4 lifecycle hooks**, **same capability model**, and **same UI slot declarations** as built-in plugins.
   - A kernel-side `ExternalPluginAdapter` implements `OpenSecondPlugin` on behalf of external processes so the turn pipeline, event bus, and frontend shells treat built-in and third-party plugins uniformly without rewriting domain logic.

---

### The 6 Microkernel Primitives

All six primitives are defined as clean contracts in `crates/opensecond-plugin-sdk` and hosted by `opensecond-server`.

#### 1. Plugin Manifest & `OpenSecondPlugin` Trait

Every plugin declares a static `PluginManifest` describing its identity, required kernel capabilities, declared lifecycle hooks, ordered migrations, UI slot contributions, and optional settings schema, paired with an async lifecycle trait:

```rust
/// Static declaration read by the kernel at startup and exposed via GET /api/plugins.
pub struct PluginManifest {
    pub id: &'static str,                // e.g., "focus" (lowercase [a-z0-9_-]+)
    pub name: &'static str,              // Human-readable title
    pub version: &'static str,           // Semver string
    pub description: &'static str,
    pub capabilities: &'static [Capability],
    pub hooks: &'static [HookKind],
    pub migrations: &'static [MigrationMeta],
    pub ui_slots: &'static [UiSlotDecl],
    pub settings_schema: Option<&'static str>,
    pub default_enabled: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Capability {
    ReadTasks,
    ReadRooms,
    ReadTurns,
    ReadSignals,
    InjectTurnContext,
    ObserveTurns,
    RegisterTools,
    RegisterRoutes,
    EmitEvents,
    PluginStorage,
}

pub trait OpenSecondPlugin: Send + Sync + 'static {
    fn manifest(&self) -> &PluginManifest;
    fn migrations(&self) -> Vec<PluginMigration> { Vec::new() }
    fn init<'a>(&'a self, ctx: &'a PluginContext) -> BoxFuture<'a, Result<(), PluginError>>;
    fn register_tools(&self, registry: &mut ToolRegistry) -> Result<(), PluginError> { Ok(()) }
    fn register_routes(&self, router: PluginRouter) -> PluginRouter { router }
    fn register_hooks(&self, hooks: &mut HookBus) -> Result<(), PluginError> { Ok(()) }
    fn health<'a>(&'a self) -> BoxFuture<'a, PluginHealth>;
    fn shutdown<'a>(&'a self) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async { Ok(()) })
    }
}
```

- `PluginRegistry` validates unique plugin IDs (`focus`, `memory`, `briefings`), rejects undeclared capability usage, runs migrations in topological boot order, surfaces `PluginHealth` into [ADR 0041](0041-three-plane-infrastructure-ux.md)'s `Connections` and `System Health` views, and shuts plugins down cleanly during [ADR 0036](0036-restarts-keep-turns.md) `SIGTERM` drain.

#### 2. 4 Typed Lifecycle Hooks (`HookBus`)

`HookBus` replaces ad-hoc context injection and cross-service callbacks with strictly typed, capability-checked hook points (the four below, and `wake_gate`, added later for the Wake plugin):

| Hook | Execution Model | Timing & Budget | Purpose |
| --- | --- | --- | --- |
| `before_turn_context` | Parallel fan-out across subscribed plugins before `ClaudeAssistant` / `HutAssistant` turn dispatch | Per-plugin timeout **150 ms**; total phase wall-clock cap **250 ms**; explicit token budget | Contributes scored, prioritized `ContextFrame` entries for prompt assembly |
| `after_turn` | Asynchronous non-blocking spawn on a kernel `TaskTracker` | Bounded background execution; drained on shutdown | Observes completed turns (reply or `NO_REPLY`, recorded trace summary, usage, tool outcomes) |
| `on_task_event` | Post-commit dispatch from `TaskService` | Fired strictly after SQLite transaction commit | Reacts to task create, update, status transition, `plan_set`, `plan_step`, ask, answer, done |
| `on_signal_event` | Post-ingest dispatch from signal producers | Coalesced/ordered per room or source | Reacts to normalized inbound signals (`connectors` bridge — formerly `jisr` — `services/messaging/news.rs`, `CalendarService`, `WakeService`) |
| `wake_gate` | Awaited by `WakeService` once a room's waiting events are due, before the wake counts against the hourly ceilings; `wake_posted` follows when the room wakes | Per-plugin timeout **100 ms**; fails open (an error, panic or late answer wakes the room); built-in plugins only | Judges whether the batch is worth a turn: wake, wake framed as one question, or hold the events (at most 8 hours) |
| `before_turn_compact` | Awaited by `TalkService` before turn dispatch (with `compact_sessions` capability) | Per-plugin timeout **150 ms**; fails open to `Keep`; built-in plugins only | Scores context bloat and, when active and net-saving positive, requests a fresh session seeded with a compiled checkpoint |

Sketch of the turn-context contract:

```rust
pub struct TurnContextInput {
    pub room: RoomId,
    pub message_id: MessageId,
    pub prompt_preview: String,
    pub active_task_id: Option<TaskId>,
    pub remaining_token_budget: u32,
}

pub struct ContextFrame {
    pub id: String,
    pub source_plugin: &'static str,
    pub priority: u16,           // Higher wins deterministic budget packing
    pub estimated_tokens: u32,
    pub content: String,         // Bounded plain/markdown text for prompt injection
    pub ttl_turns: u8,
}

pub struct SignalEvent {
    pub id: String,
    pub source: String,          // e.g., "connectors:github", "messaging:slack", "calendar", "wake"
    pub kind: String,
    pub room: Option<RoomId>,
    pub actor: Option<String>,
    pub timestamp: Timestamp,
    pub urgency: SignalUrgency,
    pub summary: String,
    pub payload: serde_json::Value,
}
```

- When `before_turn_context` finishes (or hits the `250 ms` deadline), the kernel merges completed `ContextFrame`s deterministically by `(priority DESC, source_plugin ASC, id ASC)` until `remaining_token_budget` is exhausted, dropping late frames without blocking the chat turn.
- `on_task_event` never runs inside an open `opensecond-db` SQLite write transaction, avoiding write-lock contention and nested transaction deadlocks.

#### 3. Namespaced Plugin Storage (`PluginStore`) & Typed Kernel Readers

Plugins persist durable state inside the same SQLite database (`opensecond-db` WAL connection pool, `MAX_CONNECTIONS = 8`) without adding tables to the core `Migrator` or exposing core entities directly:

- **Table prefix enforcement:** `PluginStore` binds each plugin to `plugin_<id>_*` tables (for example, `plugin_focus_stacks`, `plugin_focus_dag_edges`, `plugin_focus_turn_scores`). The migration runner rejects any SQL DDL touching unprefixed tables or sibling plugin namespaces.
- **Per-plugin versioned migrations:** Applied state is tracked in a kernel-owned `plugin_migrations (plugin_id, version, checksum, applied_at)` table before `OpenSecondPlugin::init` runs.
- **Scoped settings:** `SettingNamespace` partitions `settings` rows under `plugin:<id>:*` using `SettingStore`.
- **Capability-gated read-only Kernel readers:** Plugins read core OpenSecond state strictly through async trait objects injected on `PluginContext` when declared in `PluginManifest::capabilities`:
  - `TaskReader` (open/closed tasks, plans, asks, projects, areas)
  - `RoomReader` (room metadata, thread lineage, links/cards)
  - `TurnReader` (recent messages, message traces, context usage snapshots)

No plugin may execute raw SQL against core tables or mutate core entities outside explicit kernel commands or tools.

#### 4. Dynamic Tool & Route Registration

- **`ToolRegistry` (replaces manual hardcoded tool lists):**
  - Preserves the existing `Tool` trait (`crates/opensecond-server/src/mcp/tools/mod.rs`), `utoipa::ToSchema` JSON Schema generation, and `garde::Validate` argument checks from [ADR 0009](0009-mcp-settings-and-state-groundwork.md).
  - All core MCP tool modules under `crates/opensecond-server/src/mcp/tools/*.rs` now self-register per domain via `register_core_tools` into `ToolRegistry` as shared `Arc<dyn AnyTool>` across all scopes (`Room` eager/lazy, `Family`, `Runner`, `AgentBase`/`AgentOptInRoom`/`AgentOptInTask`, `AgentTask`, and `ExternalMemory`), replacing the legacy monolithic `room_tools()`, `family_tools()`, `runner_tools()`, `agent_set.rs` lists, and `external_memory_tools()`.
  - Plugins register tools alongside scope tags (`Room`, `Runner`, `Family`, `Agent`, `Worker`). `ToolRegistry` fails startup deterministically on duplicate tool names within a scope, stores pre-wrapped `Arc<dyn AnyTool>` adapters, and projects scope-filtered `ToolSet` lists at request time (enforced by `crates/opensecond-plugin-sdk/tests/workspace_boundaries.rs`).
- **Plugin-scoped Axum sub-routers (`/api/plugins/<id>/*`):**
  - Each plugin receives a `PluginRouter` wrapping `utoipa_axum::router::OpenApiRouter`, preserving the repository rule that bans bare `Router::route` in `clippy.toml` and ensuring every plugin endpoint appears in `openapi.json` and generated TypeScript clients (`packages/api-client`).
  - The kernel mounts each sub-router under `/api/plugins/<id>/*` inside `crates/opensecond-server/src/app.rs`, automatically applying `SignedIn` / `acting` device auth, request ID propagation, `SetSensitiveRequestHeadersLayer`, `TraceLayer`, `CatchPanicLayer`, gzip compression, request timeouts, and `LoopMonitor` lag tracking.
- **Discovery endpoint (`GET /api/plugins`):**
  - Returns enabled/disabled plugin manifests, current `PluginHealth`, mounted route prefixes, and declared UI slot descriptors so Desktop and Mobile hydrate dynamically without hardcoding feature flags in `GET /api/state`.

#### 5. Kernel Event Bus (`KernelEventBus`)

`KernelEventBus` provides typed publish/subscribe decoupling across core services and plugins:

- Implemented over `tokio::sync::broadcast` (with optional durable cursor backed by `PluginStore` for plugins needing replay across restarts).
- Carries core domain events (`TaskEvent`, `TurnCompleted`, `SignalReceived`, `PluginHealthChanged`) and namespaced `PluginEvent { plugin_id, topic, payload }`.
- Eliminates direct compile-time crates or service references between sibling plugins (for example, a briefings plugin can subscribe to `"focus.drift_detected"` without depending on `opensecond-plugin-focus`).
- Bridges UI-subscribed `PluginEvent` messages onto `LiveHub` (`crates/opensecond-server/src/services/live.rs`) as namespaced SSE `plugin_event` frames on `/api/live`, so client views update incrementally without polling.

#### 6. Declarative UI Extension Slots

UI surfaces in `apps/desktop` and `apps/mobile` expose explicit, error-isolated `<PluginSlot>` hosts rather than requiring edits to `WorkspaceShell.tsx`, `RouteOutlet.tsx`, `ChatRoomView.tsx`, `WorkspaceSidebar.tsx`, or `SpotlightDialog.tsx` for every new capability:

| Slot ID | Desktop Host (`apps/desktop`) | Mobile Equivalent (`apps/mobile`) | Rendering Contract |
| --- | --- | --- | --- |
| `chat.rightRail` | Collapsible right rail in `ChatRoomView.tsx` (alongside `ReportSplitPane`) | Bottom sheet / contextual tab in `features/chat` | Plugin panel fetched from `/api/plugins/<id>/*` + SSE `plugin_event` |
| `sidebar.section` | Collapsible section in `WorkspaceSidebar.tsx` (under Work, respecting [ADR 0041](0041-three-plane-infrastructure-ux.md) planes) | Section in `More` navigation (`features/more`) | Declarative nav items routing to `/plugins/<id>/*` |
| `task.badge` | Inline status/score pill on task rows & `Task Detail` | Inline chip on `features/tasks` rows | Compact badge payload from plugin manifest/state summary |
| `command.palette` | Action items injected into `SpotlightDialog.tsx` (`Cmd/Ctrl+K`) | Quick-action sheet entries | Label, keywords, shortcut hint, action endpoint/route |
| `settings.panel` | Plugin card, toggle, health, and config pane inside `Connections` (`SettingsPage.tsx`) | Settings detail pane in `features/settings` | Manifest metadata, `PluginHealth`, `Check now`, schema-driven or lazy panel |

- **Phase 1 UI loading:** Built-in UI panels map `pluginId + slotId` to `React.lazy()` components registered in a small slot table (`apps/desktop/src/plugins/registry.ts`) consuming `--eh-*` design-system tokens ([ADR 0040](0040-electron-desktop-and-design-system.md)).
- **Phase 2 UI loading:** External plugins render via declarative JSON view descriptors (cards, key-value metrics, action lists, markdown) or sandboxed iframes without Node/Electron IPC access.
- Every `<PluginSlot>` wraps rendered plugin UI in a dedicated React `ErrorBoundary` (matching `RouteErrorBoundary` in `WorkspaceShell.tsx`) so a misbehaving plugin cannot blank the chat room or workspace shell.

---

### Core vs. Plugin Ownership Boundary

| Capability Domain | Owner | Rationale |
| --- | --- | --- |
| Identity & authentication (Clerk SSO, Ed25519 machine keys, Noise/CPace sealed sessions, pairing, device/agent/hut tokens) | **Microkernel Core** | Security boundary and trust root ([ADR 0007](0007-connectivity.md), [ADR 0008](0008-end-to-end-encryption.md)); cannot be delegated or bypassed |
| SQLite connection pool, WAL configuration, core schema, `PluginStore` isolation, `plugin_migrations` | **Microkernel Core** | Single database handle (`opensecond-db`) guarantees transactional integrity and safe backups |
| HTTP/SSE gateway, middleware (`CatchPanicLayer`, timeouts, auth extractors), `OpenApi` assembly, `SIGTERM` drain | **Microkernel Core** | Enforces API contract ([ADR 0003](0003-monorepo-layout.md)), security headers, and clean turn recovery ([ADR 0036](0036-restarts-keep-turns.md)) |
| Rooms, conversation tree, runner/hut/worker session lifecycle, account failover (`TalkService`, `ClaudeAssistant`, `HutAssistant`, `RunnerService`, `WorkerService`) | **Microkernel Core** | Core execution loop ([ADR 0014](0014-agent-runtime-and-wake-rule.md), [ADR 0038](0038-conversation-tree-and-hut-execution.md)); plugins hook into turns, never fork session managers |
| Task core (`TaskService`, core plans, `ApprovalService`, `Guard` approval gates) | **Microkernel Core** | Authoritative state machine and cryptographic/human approval enforcement ([ADR 0015](0015-tasks-projects-and-plan.md), [ADR 0027](0027-agents-and-approvals.md), [ADR 0035](0035-task-plans.md)) |
| MCP streamable HTTP endpoint, `ToolRegistry`, `HookBus`, `KernelEventBus`, `PluginRegistry` | **Microkernel Core** | Kernel extension substrate |
| Base messaging & inbound signal transport spine | **Microkernel Core** | Owns outbound approval enforcement and normalized `SignalEvent` emission |
| Focus management (`opensecond-plugin-focus` wrapping `opensecond-focus`) | **Built-in Plugin** | Attention stack, task-plan DAG, drift detection, and turn scoring live cleanly behind hooks, tools, and `chat.rightRail` |
| Memory & retrieval adapters (`opensecond-plugin-memory`, e.g., `opensecond-mnemonic`, FTS5/vector strategies) | **Built-in Plugin** | Retrieval algorithms and ranking policies evolve rapidly and benefit from `before_turn_context` + `after_turn` |
| Briefings & digests (`opensecond-plugin-briefings`: meeting prep, nightly rollups, weekly reports) | **Built-in Plugin** | Derived summaries over `TaskReader`, `TurnReader`, and `SignalEvent` streams |
| External bridges & optional verticals (`connectors` adapters — formerly `jisr` — calendar/health integrations, browser/side-apps) | **Built-in / External Plugin** | Optional capabilities per hut; emit `SignalEvent`s and declare `Connections` panels without bloating core |

---

### Inaugural Reference Plugin: `opensecond-plugin-focus` (wrapping `opensecond/cognition` `opensecond-focus`)

`opensecond-plugin-focus` validates all six microkernel primitives end-to-end by pairing OpenSecond's I/O runtime with the pure zero-I/O `opensecond-focus` crate from the public [`opensecond/cognition`](https://github.com/opensecond/cognition) workspace:

```mermaid
flowchart TD
    Core["Microkernel Core (opensecond-server)"]
    SDK["crates/opensecond-plugin-sdk (OpenSecondPlugin, HookBus, PluginStore, ToolRegistry, KernelEventBus)"]
    Adapter["plugins/focus (opensecond-plugin-focus I/O Adapter)"]
    Engine["opensecond-focus in opensecond/cognition (Zero-I/O Focus Stack, Task-Plan DAG, TurnScorer)"]
    Store["SQLite PluginStore (plugin_focus_stacks, plugin_focus_dag_edges, plugin_focus_turn_scores)"]
    Hooks["HookBus: before_turn_context, after_turn, on_task_event, on_signal_event, wake_gate"]
    Surface["MCP Tools (focus_stack_*) + Axum (/api/plugins/focus/*) + LiveHub SSE"]
    UI["Desktop & Mobile Slots (chat.rightRail, task.badge, command.palette, settings.panel)"]

    Core --> SDK
    SDK --> Adapter
    Adapter --> Engine
    Adapter --> Store
    Adapter --> Hooks
    Adapter --> Surface
    Surface --> UI
```

#### Layer Separation & Rust Interface Sketch

- **Pure domain engine (`opensecond-focus`):** Implements the Focus Stack state machine (push/pop/interrupt/resume depth rules), Task-Plan DAG dependency resolution, coherence/drift scoring math, and pure hexagonal traits (`FocusStore`, `TurnScorer`) with zero database, network, or async runtime dependencies.
- **OpenSecond adapter (`plugins/focus`, package `opensecond-plugin-focus`):** Implements `OpenSecondPlugin` plus `FocusStore` (backed by `PluginStore` tables `plugin_focus_stacks`, `plugin_focus_dag_edges`, `plugin_focus_turn_scores`) and `OpenSecondTurnScorer` (reading turns/tasks through `TurnReader` and `TaskReader`):

```rust
pub struct FocusPlugin {
    engine: opensecond_focus::FocusEngine,
    store: Mutex<Option<SqlFocusStore>>,
    events: Mutex<Option<KernelEventPublisher>>,
}

impl OpenSecondPlugin for FocusPlugin {
    fn manifest(&self) -> &PluginManifest { &FOCUS_MANIFEST }

    fn migrations(&self) -> Vec<PluginMigration> {
        vec![PluginMigration::new(1, include_str!("../migrations/0001_focus_tables.sql"))]
    }

    fn init<'a>(&'a self, ctx: &'a PluginContext) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move {
            let store = SqlFocusStore::new(ctx.plugin_store("focus")?);
            self.store.set(store);
            self.events.set(ctx.event_publisher("focus")?);
            Ok(())
        })
    }

    fn register_tools(&self, registry: &mut ToolRegistry) -> Result<(), PluginError> {
        // Distinct from legacy watch-list tools plan::FocusSet ("focus_set") / plan::FocusDrop ("focus_drop")
        registry.register_room_tools(vec![
            tool(tools::FocusStackPush::new(self.clone())),
            tool(tools::FocusStackPop::new(self.clone())),
            tool(tools::FocusStackStatus::new(self.clone())),
            tool(tools::FocusDagLink::new(self.clone())),
            tool(tools::FocusDriftReport::new(self.clone())),
        ])
    }

    fn register_routes(&self, router: PluginRouter) -> PluginRouter {
        routes::mount(router, self.clone()) // -> /api/plugins/focus/stack, /dag, /drift
    }

    fn register_hooks(&self, hooks: &mut HookBus) -> Result<(), PluginError> {
        hooks.on_before_turn_context("focus", self.clone())?;
        hooks.on_after_turn("focus", self.clone())?;
        hooks.on_task_event("focus", self.clone())?;
        hooks.on_signal_event("focus", self.clone())?;
        Ok(())
    }

    fn health<'a>(&'a self) -> BoxFuture<'a, PluginHealth> { ... }
}
```

#### End-to-End Hook, Tool, Route, and UI Flow

1. **`before_turn_context`:** Queries the room's active Focus Stack and ready DAG frontier from `plugin_focus_*`, formats a compact `ContextFrame` (current focus frame, parent return frame, blocking DAG dependencies, active drift warning) within the assigned token budget, and injects it before `ClaudeAssistant` / `HutAssistant` constructs the turn prompt.
2. **`after_turn`:** Runs `opensecond_focus::TurnScorer` on the completed turn summary, persists the coherence/drift reading to `plugin_focus_turn_scores`, and emits `PluginEvent { plugin_id: "focus", topic: "stack_updated" | "drift_detected", ... }` to `KernelEventBus` (which pushes an incremental SSE `plugin_event` to `chat.rightRail`).
3. **`on_task_event`:** Keeps the Task-Plan DAG (`plugin_focus_dag_edges`) synchronized whenever `TaskService` emits `PlanSet`, `PlanStepUpdated`, `TaskStatusChanged`, or `TaskDone`, automatically surfacing newly unblocked frontier nodes.
4. **`on_signal_event`:** Scores incoming `SignalEvent`s (`connectors`, messaging news, calendar, wake) against the top of the Focus Stack so low-urgency interruptions defer cleanly while urgent aligned signals surface with stack context.
5. **MCP tools & HTTP routes:** Registers `focus_stack_push`, `focus_stack_pop`, `focus_stack_status`, `focus_dag_link`, and `focus_drift_report` via `ToolRegistry` (kept distinct from existing `plan::FocusSet` / `plan::FocusDrop` watch-list tools in `crates/opensecond-server/src/mcp/tools/plan.rs`) and exposes `/api/plugins/focus/*` via `OpenApiRouter`.
6. **UI slots:** Renders the live Focus Stack & DAG Plan Rail in `chat.rightRail`, focus-frontier badges in `task.badge`, quick push/pop/switch actions in `command.palette` (`SpotlightDialog.tsx`), and sensitivity/budget settings in `settings.panel` (`Connections`).

#### Why Keep `opensecond-focus` Zero-I/O and `opensecond-plugin-focus` as the I/O Adapter

- **Testability:** All Focus Stack invariants, DAG cycle/frontier checks, and turn-drift scoring equations run as deterministic in-memory unit tests, property tests, and multi-day simulations inside `opensecond-focus` without SQLite, Tokio timers, or mocked HTTP servers.
- **Portability:** The identical `opensecond-focus` core can run inside standalone CLI tools, external MCP servers, or WASM visualizers without compiling `sea-orm`, `axum`, or `opensecond-server`.
- **Clean separation:** Algorithmic tuning in `opensecond-focus` evolves independently of OpenSecond's SQLite migrations, `LiveHub` SSE transport, and Electron/React Native presentation layers.

---

### Strangler Fig Migration Plan

Rather than pausing product delivery for a big-bang rewrite, OpenSecond adopts the microkernel incrementally:

- **Phase 0 — Kernel Seams & SDK (Zero Breaking Changes):**
  - Introduce `crates/opensecond-plugin-sdk`, `PluginRegistry`, `HookBus`, `PluginStore` + `plugin_migrations`, `KernelEventBus`, dynamic `ToolRegistry` (wrapping existing hardcoded tools first), `/api/plugins/<id>/*` sub-router host + `GET /api/plugins`, and `<PluginSlot>` + `ErrorBoundary` hosts in `apps/desktop` and `apps/mobile`.
  - Existing routes, `AppState` fields, and `room_tools()` entries keep running unchanged alongside the new host.
- **Phase 1 — `opensecond-plugin-focus` Vertical Proof:**
  - Ship `plugins/focus` (`opensecond-plugin-focus`) wrapping `opensecond-focus` as the inaugural built-in plugin exercising all 6 primitives end-to-end.
  - Measure `before_turn_context` p50/p99 latency, token budget compliance, SSE update latency, and UI slot isolation under real workloads before extracting existing services.
- **Phase 2 — Incremental Feature Extraction:**
  - Selectively extract loosely coupled features from `crates/opensecond-server/src/services/` into built-in plugins without disrupting live releases:
    - Briefings & digests (`meeting_prep.rs`, `nightly.rs`, `report.rs`) -> `opensecond-plugin-briefings`
    - Retrieval & profile adapters (`recall.rs`, `profile.rs`, `learning.rs`) -> `opensecond-plugin-memory`
    - Optional verticals (`parties.rs`, `dark.rs`, external `connectors` bridges) -> dedicated plugins
  - Core API routes and existing `opensecond://` deep links stay backwards-compatible via thin kernel shims during extraction.
- **Phase 3 — Out-of-Process Plugin Host, Full Vertical Extraction & Completed End-State:**
  - **Drop-in runtime plug-and-play loader & loopback MCP wiring:** `RuntimeExtensionLoader` (`crates/opensecond-server/src/plugins/runtime_loader.rs`) scans `OPENSECOND_EXTENSIONS_DIR` (defaulting to `~/.opensecond/extensions/`) on startup and on demand via `GET /api/plugins/runtime`, `POST /api/plugins/runtime/reload`, and `GET /api/plugins/runtime/{id}/view` (`routes/plugins_runtime.rs`). Manifests and declarative Tier-1 `view.json` documents are size- and depth-bounded, path-canonicalized against traversal/symlink escapes, and fault-isolated; optional `mcpUrl` declarations are guarded by `validate_loopback_base_url` (`127.0.0.1`, `[::1]`, or `localhost`) and wired for loopback MCP tool execution.
  - Surface third-party install, capability approval, and per-plugin health toggles inside [ADR 0041](0041-three-plane-infrastructure-ux.md)'s `Connections` plane.
  - **Completed microkernel end-state (`plugins/` = `0` in-tree folders, 26 external server plugins):** All 26 Rust server plugins (`beliefs`, `briefings`, `calendar`, `calls`, `compact`, `connections`, `connectors` at `extensions/connectors/server` — renamed from `extensions/jisr/server`, `dark`, `family`, `focus`, `hands` at `extensions/browser/server`, `health`, `lab`, `memory`, `messaging`, `notes` at `extensions/diary/server`, `onboarding`, `ops`, `perceive`, `provisioning` at `extensions/cloud-vm/server`, `routines`, `screen`, `tasks`, `theme`, `voice`, and `wake`) are extracted out of `plugins/` into standalone [`https://github.com/opensecond/extensions`](https://github.com/opensecond/extensions) alongside their `extensions/<name>/client/` packages where present (`workspace-transfer` was reclassified into Core `opensecond-server`). Root `Cargo.toml` pins all 26 external plugins to one immutable 40-hex commit rev, allow-lists them in `deny.toml`, and patches `https://github.com/opensecond/opensecond` back to `crates/opensecond-{api,core,plugin-sdk}` for single SDK crate identity.
  - **5-crate internal server DAG & permanent Empty Core boundary guards:** `opensecond-server` internals are layered into 5 crates under `crates/opensecond-server/crates/{foundation,security,infra,chat,agents}`, permanently locked in `crates/opensecond-plugin-sdk/tests/workspace_boundaries.rs` alongside acyclic graph checks, runner isolation, composition-root-only `plugin_as` downcasts, dynamic `ToolRegistry` enforcement, single-SHA external pinning, zero Core→Plugin SQL FKs/JOINs (`core_db_never_joins_or_queries_plugin_tables`), and complete absence of Tasks/Issues/WorkItems/Projects/Goals/Plans/Proposals in Core (`core_is_empty_of_tasks_domain_artifacts`, with all 19 task tables, 39 HTTP routes, and 38 MCP tools owned by `opensecond-plugin-tasks` in `opensecond/extensions` and bounded threads promoted to Core `room_threads`).
  - **CI Deletion Test:** `crates/opensecond-server/tests/plugin_deletion.rs` mechanically proves Core boots, migrates, authenticates, chats, creates/updates/assigns/moves bounded threads (`POST /api/threads` with zero `tasks` table dependency), and serves core HTTP routes with `tasks` removed or with `0` plugins registered.

---

## Consequences

### Positive

- **Bounded blast radius and parallel development.** New domain modules ship in isolated `plugins/*` (`opensecond-plugin-*`) crates with their own migrations, tools, routes, and UI slot entries instead of editing `app.rs`, `mcp/tools/mod.rs`, `routes/mod.rs`, `settings/mod.rs`, and `WorkspaceShell.tsx` on every feature.
- **Zero-overhead hot path now, clean extensibility later.** Built-in plugins pay zero IPC cost on `before_turn_context` while establishing the exact manifest and hook boundaries needed for out-of-process plugins in Phase 3.
- **Unified health and operations UX.** Every plugin reports structured `PluginHealth` directly into `Connections` and `System Health` ([ADR 0041](0041-three-plane-infrastructure-ux.md)).

### Risks & Required Guardrails

1. **Turn-path latency regressions (`before_turn_context`).**
   - *Guardrail:* `HookBus` runs context contributors concurrently with a hard per-plugin timeout (`150 ms`), a strict total phase wall-clock cap (`250 ms`), and an explicit token ceiling (`ContextFrame::estimated_tokens`). Repeated timeouts trip a per-plugin circuit breaker surfaced in `PluginHealth` so chat responsiveness never degrades.
2. **Backend or frontend panics crashing the hut or blanking the shell.**
   - *Guardrail:* `after_turn`, `on_task_event`, and `on_signal_event` run inside panic-contained Tokio tasks (`JoinError` logged and reflected in `PluginHealth`), HTTP routes sit behind `CatchPanicLayer` (`app.rs`), and every UI `<PluginSlot>` renders inside an isolated React `ErrorBoundary`.
3. **Database schema corruption or cross-feature table coupling.**
   - *Guardrail:* `PluginStore` validates that plugin SQL migrations touch only `plugin_<id>_*` tables and tracks checksums in `plugin_migrations`. Disabling a plugin unmounts its hooks, tools, and routes without dropping its tables.
4. **Electron bundle bloat and renderer security drift ([ADR 0040](0040-electron-desktop-and-design-system.md)).**
   - *Guardrail:* Built-in slot UIs load lazily via `React.lazy()`, use only `--eh-*` design-system tokens, and Phase 2 external plugin views never receive `window.opensecond` preload IPC privileges or relaxed CSP rules.
5. **OpenAPI and TypeScript client drift ([ADR 0003](0003-monorepo-layout.md)).**
   - *Guardrail:* Built-in plugins register routes exclusively through `utoipa_axum::router::OpenApiRouter`, keeping `crates/opensecond-server/openapi.json` and `packages/api-client` deterministic in CI; Phase 2 external routes mount behind a typed kernel proxy schema.
