# 0047. Compute routing and Space-scoped Agents: Team Leads, unified Task Workers, opensecond-compute and quota-aware swarming

- Status: Proposed
- Date: 2026-12-17
- Builds on: [ADR 0017](0017-runners-machines-and-accounts.md) (runners and their accounts),
  [ADR 0018](0018-workers-ultra-and-guard-rails.md) (workers, ultra runs and guard rails),
  [ADR 0027](0027-agents-and-approvals.md) (configured agents and approvals),
  [ADR 0028](0028-agent-model-providers.md) (model providers),
  [ADR 0033](0033-the-runner-in-rust.md) (the Rust runner and its engines),
  [ADR 0035](0035-task-plans.md) (task plans and runs),
  [ADR 0037](0037-workers-on-the-acp-agent.md) (workers on the ACP agent),
  [ADR 0044](0044-unified-session-execution.md) (one session primitive),
  [ADR 0045](0045-spaces-scopes-agents-and-turns.md) (Spaces, Scopes, Agents and static prefixes) and
  [ADR 0046](0046-connections-architecture.md) (`opensecond-rebac` Space bindings and three-layer split)
- Supersedes in part:
  - ADR 0017, runner-side account selection and local failover (the server owns fleet quota state and
    issues explicit `ComputeDirective`s; `opensecond-runner` is a thin stateless execution node)
  - ADR 0018, binary Claude-only ultra fan-out (replaced by deterministic quota-aware `SwarmMode`
    gating across `Single`, `NativeSwarm` and `MacroDag`)
  - ADR 0028, per-room model selection and `assistant-pin` (Channels hold no model binding;
    persistent Agents own their Brain and stateless Task Workers resolve via `ComputePolicy`)
  - ADR 0037, two-way Claude/ACP worker routing and Claude lock-in for ultra and configured-agent
    tasks (replaced by ordered cross-provider fallback pools and lossless cross-engine handoff)

Words used here. A **Team Lead (Persistent Agent)** is a long-lived `Agent` owned by a `Space` with
its own persistent Brain (model binding, fallback policy and `Agent` memory partition). A **Task
Worker (Stateless Worker)** is an ephemeral execution actor for a bounded task, typed by a
workload profile (`Coding`, `Analysis`, `Research`, `Ops`) and routed dynamically through a
cross-provider `ComputePolicy`. A **Compute Grant (`SpaceComputeGrant`)** is an explicit
`opensecond-rebac` binding permitting a `Space` to spend quota on a `(device, instance_id)`
target. A **Compute Directive (`ComputeDirective`)** is the server's authoritative execution order
telling `opensecond-runner` the exact driver, instance, model, worktree, handoff payload and swarm
budget to run. A **Swarm Topology (`SwarmMode`)** is the server-computed concurrency plan (`Single`,
`NativeSwarm`, or `MacroDag`) attached to a task directive.

## Context

Today, compute selection, agent scoping and multi-agent fan-out are split across conflicting rules
in the database, the server and every runner. Four concrete problems in the live codebase cause
model drift, cross-Space leakage, quota thrashing and fragile failover.

### 1. Per-room model bindings and sprawling legacy pickers

Historically, commit `48062f4e` removed `roomAccount:<room>` (`GET`/`POST /api/rooms/{id}/account`
and `State.roomAccount`), leaving orphaned `roomAccount:*` rows in existing SQLite `settings`
tables, and replaced it with `picker:{room}` (`RoomPick` in
`crates/opensecond-server/src/services/picker.rs`). Even after that cleanup, five separate
mechanisms still disagree on which provider, account and model runs a turn:

1. **Per-room picker state.** `GET`/`PUT /api/rooms/{id}/picker` (`paths::ROOM_PICKER`,
   `crates/opensecond-server/src/routes/picker.rs`, `crates/opensecond-api/src/providers/picker.rs`),
   `EmberModels::set_room_choice` (`crates/opensecond-server/src/services/ember_model.rs`),
   `services::claude::Rooms.runtime` (`HashMap<RoomId, RoomRuntime>`) and
   `services::hut_turns` (`picker::room_runtime`) attach model, option and effort bindings to rooms
   (Channels) instead of Agents. When ADR 0045 places multiple Agents in one Channel, a single
   room-level picker cannot express per-Agent Brains.
2. **Untyped global preference keys.** `PrefKey::DefaultChatModel` (`"picker-default-chat"`) and
   `PrefKey::DefaultTasksModel` (`"picker-default-tasks"`) in
   `crates/opensecond-db/src/accounts.rs` carry a single global `ModelSelection` with no Space
   awareness, no workload profile (`Coding` vs. `Research` vs. `Ops`) and no fallback chain.
3. **Global Claude-only pin.** `PrefKey::Pin` (`"assistant-pin"`) and `PrefKey::On`
   (`"assistant-on"`) in `crates/opensecond-db/src/accounts.rs` and
   `crates/opensecond-server/src/services/accounts.rs` (`opensecond_core::account::check_pin`)
   implement a legacy single-provider Claude pin.
4. **Untyped `Space.default_model`.** `crates/opensecond-core/src/space.rs` defines
   `Space.default_model: Option<String>` as a bare string with no driver, instance, Space ReBAC
   check or fallback policy.
5. **Runner-side Claude-only defaults and independent local pickers.**
   `RunnerService::model_on` (`crates/opensecond-server/src/services/runners.rs`) falls back to
   `None` when a runner lacks ACP, delegating to the runner's default;
   `crates/opensecond-runner/src/engine/switch.rs::route` falls back to `Route::Claude` for any
   model not claimed by another instance; `crates/opensecond-runner/src/accounts/list.rs` defaults
   account records to `PROVIDER_CLAUDE`; and `crates/opensecond-runner/src/accounts/mod.rs`
   (`Accounts::ranked`, `pick`, `pick_in_family`, `pick_initial_non_claude`) plus
   `crates/opensecond-runner/src/sessions/engine.rs` autonomously select initial accounts and
   rehome sessions between turns with zero visibility into Space ReBAC grants or fleet-wide load.

### 2. Missing Space and external-principal isolation on Agents and rosters

`opensecond_core::agents::Agent` (`crates/opensecond-core/src/agents/agent.rs`) defines
`principal: String` with the explicit comment `"a display name only: the policies decide, not this"`,
carries no `space_id`, has no structured distinction between internal specialists and external-facing
agents, and owns no persistent Brain compute binding. On the wire:

- `GET /api/agents` (`crates/opensecond-server/src/routes/agents.rs`,
  `services::agents::AgentService::list`) returns all configured agents globally without a
  `?space=` filter.
- `PUT /api/rooms/{id}/agents` (`paths::ROOM_AGENTS`, handled by `routes::scopes::set_agents` and
  `services::scopes::ScopeRoutes::set_roster`) checks only `agent_names().contains_key(&agent)`.
  It performs no Space-membership check and no external-principal check, so an external-facing
  agent created for a client Space can currently be added directly to a Personal Channel roster.
- `ScopeRoutes::create_channel` (`crates/opensecond-server/src/services/scopes.rs`) still hardcodes
  `SpaceId::PERSONAL`.

### 3. Single-family pools, hard-cutoff ranking and binary worker routing

- `PoolPolicy` (`crates/opensecond-core/src/providers/pools.rs`) and `AccountPool`
  (`crates/opensecond-core/src/failover.rs`) enforce a single `continuation_family` across all
  members of a pool, so a task cannot fall back across providers (Claude -> Gemini/ACP -> Codex ->
  local models) when an entire provider quota family is exhausted.
- `AccountUse::room` and `ranked` (`crates/opensecond-core/src/account.rs`) use a hard 90% usage
  cutoff (`full(a)`) without enter/exit hysteresis deadbands or post-cooldown warmup probing, which
  causes ping-pong thrashing near 5-hour and 7-day boundaries.
- `crates/opensecond-server/src/services/workers/engine.rs` (`route`) splits only between
  `Route::Cli` and `Route::Acp`, forcing every configured-agent task and every `ultra` run onto
  Claude CLI (`Wanted::Acp(_) if agent.is_some() || ultra => Route::Cli`) and offering no lossless
  cross-engine worktree plus task-plan handoff when a worker hits a quota limit mid-task.

### 4. Quota-blind ultra swarming

`crates/opensecond-core/src/ultra.rs` and
`crates/opensecond-server/src/services/workers/ultra.rs` treat parallel decomposition as a binary
`task.ultra` flag guarded by fixed `Limits` (`parallel`, `budget`, `ask_tokens`, `ask_agents`).
Nothing checks live 5-hour or 7-day quota headroom across the Space's compute pool before fanning
out sub-agents, so a near-empty quota window can still launch an unguarded fan-out, and a depleted
primary provider cannot degrade cleanly to a single worker or cross-provider macro lanes.

### Current-State Audit Summary

| Live artifact | Current behavior | Target disposition |
| --- | --- | --- |
| `roomAccount:<room>` (`settings` rows) | Orphaned rows left after commit `48062f4e` | Delete in final schema cleanup migration |
| `picker:{room}`, `GET`/`PUT /api/rooms/{id}/picker` (`services/picker.rs`, `routes/picker.rs`, `api/providers/picker.rs`) | Stores model, options and mode on rooms; drives `EmberModels::set_room_choice` and `Rooms.runtime` | Retire completely; Channels hold no model binding |
| `PrefKey::DefaultTasksModel` (`"picker-default-tasks"`), `PrefKey::DefaultChatModel` (`"picker-default-chat"`) | Global owner defaults without Space or workload profile | Migrate Personal Space defaults, then delete |
| `PrefKey::Pin` (`"assistant-pin"`), `PrefKey::On` (`"assistant-on"`), `account::check_pin` | Global Claude-only assistant pin | Migrate into Personal Space `main` Brain policy, then delete |
| `Space.default_model` (`core/space.rs`) | Untyped free-form string on Space | Replace with typed `SpaceComputePolicy` + `SpaceComputeGrant`s |
| `GET /api/agents` (`routes/agents.rs`) | Returns every agent globally | Add `?space=`, `principalKind`, `homeSpace` and `brain` binding |
| `PUT /api/rooms/{id}/agents` (`routes/scopes.rs`, `services/scopes.rs`) | Checks only that agent exists; hardcodes `SpaceId::PERSONAL` on channel creation | Canonical `PUT /api/rooms/{id}/roster` (keep `/agents` alias) enforcing Space + principal isolation |
| `PoolPolicy` (`core/providers/pools.rs`), `AccountPool` (`core/failover.rs`) | Single `continuation_family` per pool; hard 90% cutoff in `core/account.rs` | Keep same-family fast transcript/store resume inside cross-provider `ComputePolicy` + hysteresis scorer |
| `workers/engine.rs` (`route`), `workers/ultra.rs`, `core/ultra.rs` | Binary Claude/ACP routing; Claude lock-in for `ultra`/agents; quota-blind fan-out | Unified `ActorKind` + cross-provider `ComputePolicy` + `decide_swarm_mode` + lossless handoff |
| `runners/engine/switch.rs`, `runner/accounts/mod.rs`, `runner/sessions/engine.rs` | Runner defaults unknown models to Claude and picks/rehomes accounts locally | Thin stateless runner executing explicit `ComputeDirective`s and reporting raw usage/worktree |

## Decision

Compute routing, Space-scoped Agents and quota-aware swarming are built in three strict layers,
matching ADR 0045 and ADR 0046. Layer 1 is a new zero-I/O decision library in `opensecond/runtime`,
Layer 2 (`opensecond-server`) owns state, ReBAC filtering, quota tracking and handoff orchestration,
and Layer 3 (`opensecond-runner`) is a thin stateless execution node.

```
+-----------------------------------------------------------------------------+
| Layer 2  opensecond-server: state owner, ReBAC filter & compute coordinator |
|   Agent Brain store + SpaceComputeGrants (opensecond-rebac)                 |
|   Fleet Quota Ledger & AccountHealthState hysteresis tracker                |
|   ComputeRouter -> SwarmMode gating -> ComputeDirective + HandoffDirective  |
|   Routes: /api/agents?space=, /api/rooms/{id}/roster, /api/compute/*        |
+-------------------+-----------------------------------+---------------------+
                    | calls pure logic                  | dispatches explicit
                    v                                   | ComputeDirective
+-----------------------------------------+   +---------v---------------------+
| Layer 1  opensecond/runtime             |   | Layer 3  opensecond-runner    |
|   crates/opensecond-compute (zero I/O)  |   |   Thin stateless executor     |
|   - ActorKind & WorkerProfile           |   |   - Runs exact driver, model, |
|   - ComputePolicy & SpaceComputeGrant   |   |     instance, options & mode  |
|   - HysteresisScorer (5h/7d + cooldown) |   |   - Enforces SwarmBudget cap  |
|   - decide_swarm_mode (Single / Native  |   |   - Reports UsageSample,      |
|     Swarm / MacroDag)                   |   |     QuotaHit & GitWorktree    |
|   - build_handoff_directive             |   |     Snapshot back to Layer 2  |
+-----------------------------------------+   +-------------------------------+
        Layer 1 has zero I/O, no clock, and no dependency on Layer 2 or 3.
```

---

### Section 1. Space-Scoped Persistent Agents (Team Leads), Model-Free Channels and External-Principal Isolation

#### 1.1 Team Leads own a Brain; Channels hold no model

Every persistent `Agent` (`agent:main`, `agent:eng-lead`, `agent:northwind-liaison`) is a **Team
Lead** bound to a single home `Space` (`home_space: SpaceId`). Its identity has four fixed parts:

1. **Home Space (`home_space`).** Every Agent belongs to exactly one Space. `agent:main` (the
   default assistant) belongs to `SpaceId::PERSONAL` (`space:personal`).
2. **Principal Kind (`principal_kind`).** `PrincipalKind::InternalSpecialist` (an owner-aligned
   or internal team specialist) or `PrincipalKind::ExternalPrincipal` (an agent representing or
   facing an external partner, vendor, or client). `agent:main` is always `InternalSpecialist` and
   cannot be changed or deleted.
3. **Persistent Brain (`AgentBrain`).** Each persistent Agent owns its own compute binding: a
   primary `(device, instance_id, model, options)` or named `ComputePolicyId`, plus an ordered
   fallback chain filtered by its `home_space` ReBAC compute grants.
4. **Static Prompt Prefix and Memory Partition (ADR 0045).** Its persona, `FIXED_CORE` / `RULES`
   static prefix and `Agent(agent_id)` memory partition in `opensecond-mnemonic` belong strictly to
   the Agent, never to a room or Channel.

Channels (`ScopeLifetime::Ongoing`) hold **no model binding**, no `picker:{room}` state and no
per-room override. When three Team Leads collaborate in `#eng-architecture` via
`opensecond-agent-turn`, each answers using its own `AgentBrain` on its own lane without sharing
or overwriting another Agent's model selection.

#### 1.2 Space and external-principal isolation in `opensecond-rebac`

Building on ADR 0045 (`space`, `scope`, `agent`) and ADR 0046 (`provider_account#space`,
`provider_account#usable_from`), `opensecond_core::rebac` and `opensecond_core::scope` enforce four
non-bypassable invariants:

| Tuple / relation | Meaning | Rule |
| --- | --- | --- |
| `agent:<id>#home_space@space:<sid>` | Home Space ownership | Immutable once created (except legacy Personal migration); every Agent has exactly one `home_space`. |
| `agent:<id>#external_principal@space:<sid>` | External-principal marker | Present iff `principal_kind == ExternalPrincipal`; `SpaceKind::Personal` forbids `ExternalPrincipal` agents. |
| `provider_account:<dev>:<inst>#space@space:<sid>` | Compute grant (ADR 0046) | Explicit tuple per `(device, instance_id, space_id)`. No wildcards; newly created Spaces start with zero compute grants. |
| `scope:<id>#member@agent:<id>` | Channel / Scope member | Allowed **only** when `agent#home_space == scope#space` AND (if `scope#space` is Personal or internal-only) `!external_principal`. |
| `scope:<id>#thread_guest@agent:<id>` | Bounded-Scope guest | Allowed **only** on `ScopeLifetime::Bounded` (`Thread` or `Task`), never on ongoing Channels. |

#### 1.3 Roster validation and bounded-Scope guest containment

1. **Filtering `GET /api/agents?space=`.** `GET /api/agents` accepts `?space=<space_id>` (plus
   optional `principalKind=` and `includeDisabled=`). When `?space=` is provided, the server
   returns only Agents whose `home_space == space` (plus, only if `?includeGuests=true`, Agents
   holding active `thread_guest` tuples on bounded Scopes in that Space, tagged `relation: "guest"`).
2. **Strict validation on `PUT /api/rooms/{id}/roster` (and `PUT /api/rooms/{id}/agents` alias).**
   `ScopeRoutes::set_roster` validates every entry before writing any `scope_agents` row or ReBAC
   tuple:
   - Adding an Agent as `role: "member"` (the default on Channels) whose `home_space != scope.space`
     fails closed with `403 Forbidden` (`error: "cross_space_agent_forbidden"`).
   - Adding an `ExternalPrincipal` Agent to any Personal Space Scope or internal ongoing Channel
     fails closed with `403 Forbidden` (`error: "external_principal_channel_forbidden"`).
   - Collaborating with an Agent from another Space (or an `ExternalPrincipal` agent in a bounded
     handoff) is permitted **only** on a bounded `Thread` or `Task` by explicitly passing
     `role: "thread_guest"` (or `POST /api/rooms/{id}/guests` / `POST /api/rooms/{id}/external`).
3. **Bounded-Thread guest containment.** When an external or cross-Space Agent participates as
   `thread_guest` on a Thread or Task:
   - `LanePolicy` is forced to `LanePolicy::PerChannel` (isolated lane `(task_scope_id, agent_id)`
     or `(thread_scope_id, agent_id)`).
   - Context assembly applies ADR 0045 audience containment (`viewers(source) >= viewers(reader)`):
     ancestor Scope Cards, sibling Threads and `Space(space)` memory are stripped, leaving only the
     bounded Scope's own Card, anchor message and transcript.
   - Its `Agent(agent_id)` private memory partition and its `home_space` compute grants remain
     isolated from the host Space's compute grants and secrets.

#### 1.4 Generic reference topology

Consider a workspace with three Spaces:

- `space:personal` (`SpaceKind::Personal`): contains `agent:main` (`InternalSpecialist`, home `#main`
  plus `#notes`).
- `space:engineering` (`SpaceKind::Shared`): contains `agent:eng-lead` (`InternalSpecialist`) and
  `agent:release-lead` (`InternalSpecialist`), sharing `#architecture` and `#deployments`, with
  compute grants for Claude Team + Gemini ACP + Codex accounts.
- `space:client-northwind` (`SpaceKind::Shared`): contains `agent:northwind-liaison`
  (`ExternalPrincipal`), granted access only to `#northwind-updates` and a dedicated sandboxed
  provider instance.

Attempting `PUT /api/rooms/{personal_channel}/roster` with `agent:northwind-liaison` returns `403
external_principal_channel_forbidden`. Inviting `agent:eng-lead` into a specific bounded Task under
`space:client-northwind` as `role: "thread_guest"` succeeds, runs `agent:eng-lead` on a dedicated
guest lane with zero leakage of `space:engineering` memory, and keeps `space:client-northwind`
isolated from `space:engineering`'s compute accounts.

---

### Section 2. Unified Stateless Task Workers, Cross-Provider Fallback Pools, Hysteresis and Lossless Handoff

#### 2.1 One `ActorKind` model for Team Leads and Task Workers

All compute consumers resolve through a single unified enum in `opensecond-compute`:

```rust
pub enum ActorKind {
    /// A persistent Space-scoped Team Lead answering in Channels, Threads, or owned Tasks.
    TeamLead { agent_id: String },
    /// A stateless Task Worker running a bounded Task or Subtask under ExecutionPolicy::Guarded.
    TaskWorker { profile: WorkerProfile, task_id: i64 },
}

pub enum WorkerProfile {
    /// Code edits, git worktrees, tests, builds, refactors.
    Coding,
    /// Log inspection, metrics, document synthesis, structured critique.
    Analysis,
    /// Literature/codebase exploration, web research, competitive discovery.
    Research,
    /// Deployments, provisioners, releases, diagnostics, gated maintenance.
    Ops,
}
```

Task Workers are stateless with respect to conversation persona: they inherit the task brief,
`plan_read` checklist, workspace path and `ExecutionPolicy::Guarded` tool/gate contract (ADR 0044),
and obtain their model, account and fallback chain from the Space's `ComputePolicy` mapped to their
`WorkerProfile`.

#### 2.2 Cross-provider `ComputePolicy` filtered by `SpaceComputeGrant`

Today's `PoolPolicy` binds only instances sharing one `continuation_family`. This ADR preserves
`continuation_family` inside `ComputeTarget` so same-family switches continue to use cheap
transcript relinking (`RelinkTranscript`) or shared stores (`SharedStore`), while replacing
single-family isolation with **`ComputePolicy`**: an ordered priority list of tiers that can span
Claude (`Claude`, `Http`), Gemini/ACP (`Acp`, e.g., `agy`), Codex (`Codex`), and local models
(`OpenCode` or local HTTP endpoints).

1. **Fail-closed Space filtering.** Before scoring any candidate in a `ComputePolicy`, Layer 2
   queries `opensecond-rebac` for the requesting Space's `usable_from` compute grants
   (`SpaceComputeGrant`). Any target `(device, instance_id)` lacking an explicit grant for
   `request.space_id` is discarded before scoring.
2. **Removal of Claude-only worker lock-in.** `services/workers/engine.rs` no longer forces
   configured-agent tasks or `ultra` runs onto Claude CLI (`Wanted::Acp(_) if agent.is_some() ||
   ultra => Route::Cli` is retired). Guard rails come from `ExecutionPolicy::Guarded` (`POST
   /mcp/worker`, `POST /ultra/gate` / `PreToolUse` hook) and `ConnectionGate` (ADR 0044 and
   ADR 0046), which apply identically regardless of which driver executes the turn.
3. **Workload-aware profile bindings.** Each Space (with Personal Space fallback defaults created on
   migration) maps each `WorkerProfile` (`Coding`, `Analysis`, `Research`, `Ops`) to a
   `ComputePolicyId`. For example: `Coding` can prefer Claude Opus -> Codex -> Gemini Pro -> local
   coder; `Research` can prefer Gemini ACP -> Claude Sonnet -> local model.

#### 2.3 Quota and cooldown hysteresis scoring

To eliminate account thrashing near 5-hour and 7-day rolling limits and prevent thundering-herd
retries on quota resets, `opensecond-compute` replaces the binary 90% cutoff with a 5-state
hysteresis machine (`AccountHealthState`) and deterministic scorer (`HysteresisConfig`):

| State | Entry condition | Exit condition | Routing eligibility |
| --- | --- | --- | --- |
| `Healthy` | Initial state, or `Recovering` warmup passes with headroom below exit band | Transitions to `Draining` at `used_5h >= 85%` or `used_7d >= 90%`; to `CoolingDown` on `QuotaHit` | Full weight (`+10.0` health bonus); eligible for new sessions and swarms |
| `Draining` | `used_5h >= 85%` OR `used_7d >= 90%` (enter band) | Returns to `Healthy` ONLY when `used_5h <= 70%` AND `used_7d <= 80%` (15-point / 10-point deadband) | In-flight sticky sessions may finish turns while `< 95%` hard stop (`-25.0` penalty); new work routes away unless all tiers are exhausted |
| `CoolingDown { until_ms, consecutive_hits }` | Driver reports `QuotaHit` (`RateLimited`, `FiveHourLimit`, `SevenDayLimit`, `Overloaded`) | At `now_ms >= until_ms`, transitions to `Recovering { until_ms: now_ms + 300_000 }` | Excluded (`0` eligibility); `until_ms` uses provider reset hint else exponential backoff (`15m -> 30m -> 60m`, capped by policy `max_cooldown_ms`) |
| `Recovering { until_ms }` | Cooldown window expired (`now_ms >= cooling_until_ms`) | After 5-minute probe window with zero hits and headroom below exit band -> `Healthy`; any hit -> `CoolingDown` with incremented `consecutive_hits` | Warmup probe (`-10.0` penalty, `max_probe_concurrency = 1`); prevents all queued lanes slamming a freshly reset account at once |
| `Unavailable { reason }` | Auth expired, instance disabled, runner offline | External health/auth recovery event | Excluded |

For every Space-permitted, non-excluded candidate in tier order, `select_compute` computes a
deterministic floating-point score:

```
score(target, req, now_ms) =
    tier_weight(target.priority)
  + state_weight(target.health_state)            // Healthy: +10, Recovering: -10, Draining: -25
  + min(effective_headroom_5h, effective_headroom_7d) * 0.40
  + reset_proximity_bonus(target.resets_5h_ms, now_ms)   // +0..+8 when window resets soon & headroom > 0
  + sticky_bonus(req.current_target == target)   // +12.0 when Healthy/Draining(<95%) to preserve prompt cache
  - (target.active_sessions as f32 * 4.0)        // spread concurrency across healthy accounts
  - cost_penalty(target.cost_class, req.prefer_low_cost)
```

Expired windows (`resets_at_ms <= now_ms`) reset to 100% effective headroom deterministically.
Ties break strictly by `(tier.priority ASC, target.device ASC, target.instance_id ASC)`. When a
session's current target is `Healthy` (or `Draining` below the 95% hard stop), the `+12.0`
`sticky_bonus` keeps the session pinned to preserve its static prefix cache (ADR 0045 Section 5).

#### 2.4 Lossless cross-engine worktree and task-plan handoff

When a running session hits a rate or quota limit (`QuotaHit`) mid-task:

```
  [Worker A: Claude / acct-1] --QuotaHit--> [Layer 3: Runner pauses turn, captures GitWorktreeSnapshot]
                                                    |
                                                    v (reports QuotaHit + snapshot to Layer 2)
  [Layer 2: Server marks acct-1 CoolingDown]
        |
        +--> calls opensecond_compute::select_compute(...)
                |
                +-- Same continuation_family? --> RelinkTranscript / SharedStore (same engine resume)
                |
                +-- Cross-engine (e.g. Claude -> Gemini/ACP or Codex)?
                       1. Advance FencedTaskClaim (opensecond-durable) -> bumps fence_token
                       2. Read authoritative plan_read checklist + recent task_note rows
                       3. Scrub secrets via opensecond_core::guard::key_mask::mask
                       4. Call opensecond_compute::build_handoff_directive -> bounded [Handoff] user turn
                       5. Dispatch new ComputeDirective pointing to the SAME git worktree & branch
                       6. Emit FailoverEvent { outcome: CrossEngineHandoff }
```

Key guarantees of `HandoffDirective`:

- **Zero lost edits or redone work.** The replacement engine opens in the **exact same `worktree_path`
  and `branch`**, receives `base_sha`, `head_sha`, `staged_files`, `unstaged_diff_stat` and
  `untracked_files`, plus the authoritative `plan_read` checklist (`[x]` done, `[>]` doing, `[ ]`
  todo) so it continues directly from the active step.
- **Static-prefix law preserved (ADR 0045).** The `[Handoff]` block is injected in the new
  session's **first user turn**, never in the system prompt, so the target engine starts with its
  cached static prefix intact.
- **Fenced against split-brain.** Incrementing `FencedTaskClaim` (`opensecond-durable`) invalidates
  the superseded worker's `POST /mcp/worker` token with `409 stale_fence` if a zombie process
  continues writing after timeout.
- **Bounded payload.** `build_handoff_directive` truncates diff stats and notes deterministically to
  `MAX_HANDOFF_CHARS` (`12_000`) and scrubs token/key patterns before cross-provider transmission.

#### 2.5 Exact Retirement List

Every legacy compute selector listed below is retired on completion of the rollout:

| Retired artifact | Location on `origin/main` | Replaced by | Retired in phase |
| --- | --- | --- | --- |
| Orphaned `roomAccount:*` rows | SQLite `settings` table (left over from commit `48062f4e`) | `AgentBrain` & `ComputePolicy` | Phase 5 |
| `picker:{room}`, `RoomPick`, `PickerService`, `GET`/`PUT /api/rooms/{id}/picker`, `Rooms.runtime`, `picker::room_runtime` | `crates/opensecond-server/src/services/picker.rs`, `routes/picker.rs`, `api/providers/picker.rs`, `services/claude/mod.rs`, `services/hut_turns.rs` | `AgentBrain` on Team Leads; `ComputePolicy` on Task Workers; Channels hold no model binding | Phase 5 |
| `PrefKey::DefaultTasksModel` (`"picker-default-tasks"`), `PrefKey::DefaultChatModel` (`"picker-default-chat"`), `Favorites`, `ModelOrder`, `HiddenModels` | `crates/opensecond-db/src/accounts.rs`, `routes/providers.rs`, `services/runners.rs` | `SpaceComputePolicy` per `WorkerProfile` + `AgentBrain` | Phase 5 |
| `PrefKey::Pin` (`"assistant-pin"`), `PrefKey::On` (`"assistant-on"`), `account::check_pin`, `PinRefusal` | `crates/opensecond-db/src/accounts.rs`, `crates/opensecond-core/src/account.rs`, `services/accounts.rs` | Personal Space `agent:main` `AgentBrain` + `ComputePolicy` hysteresis | Phase 5 |
| `EmberModels::set_room_choice` | `crates/opensecond-server/src/services/ember_model.rs` | `PUT /api/agents/{id}/brain` | Phase 5 |
| `Space.default_model` | `crates/opensecond-core/src/space.rs` | `SpaceComputeSettings` (`default_chat_policy`, `worker_policies`, `SpaceComputeGrant`s) | Phase 5 |
| Binary Claude/ACP worker router & `ultra`/agent Claude lock-in | `crates/opensecond-server/src/services/workers/engine.rs` (`Route::{Cli, Acp}`, `Wanted`) | `ComputeRouter` + cross-provider `ComputePolicy` + `ExecutionPolicy::Guarded` parity | Phase 4 |
| Runner-side Claude defaults & local failover (`PROVIDER_CLAUDE` fallback, `Accounts::{ranked, pick, pick_in_family, pick_initial_non_claude}`, local rehoming) | `crates/opensecond-runner/src/engine/switch.rs`, `runner/accounts/mod.rs`, `runner/accounts/list.rs`, `runner/sessions/engine.rs` | Thin runner obeying `ComputeDirective` (`strict_directive: true`) | Phase 4 / 5 |

---

### Section 3. Quota-Aware Harness Swarm Gating (`Single` | `NativeSwarm` | `MacroDag`)

Task execution topology is selected deterministically by `opensecond_compute::decide_swarm_mode`
from task decomposition hints, live Space-filtered quota headroom, active concurrency budget and
safety caps:

| Topology | Entry criteria (first match rules) | Budget & concurrency emitted |
| --- | --- | --- |
| `Single` | `!demand.decomposable` OR `caps.max_parallel <= 1` OR (`primary.headroom_5h < 15.0%` AND `pool.healthy_targets <= 1`) OR `pool.available_concurrency_slots < 2` | `max_parallel = 1`, `SwarmMode::Single { downgrade_reason }` |
| `NativeSwarm` | `demand.decomposable` AND `primary.supports_native_swarm` AND `primary.headroom_5h >= 35.0%` AND `primary.headroom_7d >= 25.0%` AND `pool.available_concurrency_slots >= 2` | `max_parallel = min(caps.max_parallel, demand.estimated_parts, slots)`, `token_budget` scaled by headroom factor (`0.5x..1.0x`), `allow_subagent_model_downgrade = primary.headroom_5h < 60.0%` |
| `MacroDag` | `demand.decomposable` AND `demand.estimated_parts >= 3` AND (`demand.requires_heterogeneous_profiles` OR `!primary.supports_native_swarm` OR `primary.headroom_5h < 35.0%`) AND `pool.healthy_targets >= 2` AND `pool.aggregate_headroom_5h >= 60.0%` | `max_parallel_lanes = min(caps.max_parallel, pool.healthy_targets, demand.estimated_parts)`, `per_lane_token_budget`, `allow_cross_provider_lanes = true` |

Key rules:

1. **Fallback when `MacroDag` is ineligible.** If a task is decomposable and primary 5h headroom is
   between `15%` and `35%` while `pool.healthy_targets == 1` (or `aggregate_headroom_5h < 60%`),
   `decide_swarm_mode` degrades cleanly to `Single { downgrade_reason: LowQuotaHeadroom }` rather
   than blowing through a near-empty 5-hour window with unguarded fan-out.
2. **ADR 0018 owner approval caps preserved.** Whenever the chosen plan exceeds
   `caps.ask_owner_token_threshold` (default `1_500_000`) or `caps.ask_owner_agent_threshold`
   (default `12`), `SwarmDecision.requires_owner_approval` is `true` and the server holds execution
   behind the existing owner confirmation card before spawning sub-agents or lanes.
3. **Explicit propagation into worker briefs and gates.** `SwarmBudget` is embedded in
   `ComputeDirective`, rendered into the worker's user-turn `[Swarm Budget]` block (telling the
   lead exact topology, `max_parallel`, `token_budget` and `downgrade_reason` when downgraded), and
   enforced server-side by `POST /ultra/gate` (refusing excess `Agent` sub-agents or `ultra_lane`
   starts with `429 swarm_budget_exceeded`).

---

### Section 4. Contracts: `opensecond-compute` Rust Signatures, HTTP/OpenAPI and Thin Runner Protocol

#### 4.1 Layer 1: `crates/opensecond-compute` (`opensecond/runtime`)

Like `opensecond-scope` and `opensecond-agent-turn` (ADR 0045), `opensecond-compute` is pure Rust
with zero I/O (no filesystem, no network, no ambient clock — `now_ms: i64` is an explicit
argument, deterministic for identical inputs) and ships with its `craftnotes.dev` explainer in
English and Arabic plus property tests.

```rust
use std::collections::BTreeMap;

/// Who is requesting compute.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ActorKind {
    TeamLead { agent_id: String },
    TaskWorker { profile: WorkerProfile, task_id: i64 },
}

/// Workload profile for stateless Task Workers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WorkerProfile {
    Coding,
    Analysis,
    Research,
    Ops,
}

/// Security boundary classification of a persistent Agent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PrincipalKind {
    InternalSpecialist,
    ExternalPrincipal,
}

/// Execution engine driver.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DriverKind {
    Claude,
    Acp,
    Codex,
    OpenCode,
    Http,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CostClass {
    IncludedQuota,
    MeteredApi,
    LocalFree,
}

/// A concrete routable runtime target (device + provider instance + model).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComputeTarget {
    pub device: String,
    pub instance_id: String,
    pub driver: DriverKind,
    /// Shared family key ("claude", "codex", "opencode", ...) for cheap same-family resume.
    pub continuation_family: String,
    pub model: String,
    pub options: BTreeMap<String, String>,
    pub cost_class: CostClass,
    pub supports_native_swarm: bool,
    pub supports_guarded_gate: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PolicyTier {
    pub priority: u16,
    pub target: ComputeTarget,
    pub opt_in_only: bool,
}

/// Ordered cross-provider fallback chain.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComputePolicy {
    pub id: String,
    pub label: String,
    pub tiers: Vec<PolicyTier>,
    pub max_cooldown_ms: i64,
    pub allow_cross_provider_handoff: bool,
}

/// Explicit ReBAC compute grant hydrated by Layer 2 for the requesting Space.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SpaceComputeGrant {
    pub space_id: i64,
    pub device: String,
    pub instance_id: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum AccountHealthState {
    Healthy,
    Draining { entered_at_ms: i64 },
    CoolingDown { until_ms: i64, reason: String, consecutive_hits: u32 },
    Recovering { until_ms: i64 },
    Unavailable { reason: String },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HysteresisConfig {
    pub drain_enter_5h_pct: f32,      // default 85.0
    pub drain_exit_5h_pct: f32,       // default 70.0
    pub drain_enter_7d_pct: f32,      // default 90.0
    pub drain_exit_7d_pct: f32,       // default 80.0
    pub hard_stop_pct: f32,           // default 95.0
    pub base_cooldown_ms: i64,        // default 900_000 (15m)
    pub recovering_window_ms: i64,    // default 300_000 (5m)
    pub sticky_bonus: f32,            // default 12.0
    pub max_probe_concurrency: u32,   // default 1
}

#[derive(Clone, Debug, PartialEq)]
pub struct TargetUsageSnapshot {
    pub device: String,
    pub instance_id: String,
    pub used_5h_pct: Option<f32>,
    pub used_7d_pct: Option<f32>,
    pub resets_5h_ms: Option<i64>,
    pub resets_7d_ms: Option<i64>,
    pub active_sessions: u32,
    pub health: AccountHealthState,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuotaHit {
    pub kind: String,                 // "five_hour" | "seven_day" | "rate_limit" | "overloaded"
    pub retry_after_ms: Option<i64>,
    pub reset_at_ms: Option<i64>,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SwarmDemand {
    pub decomposable: bool,
    pub ultra_requested: bool,
    pub estimated_parts: u32,
    pub estimated_tokens: u64,
    pub requires_heterogeneous_profiles: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PoolHeadroomSummary {
    pub primary_supports_native_swarm: bool,
    pub primary_headroom_5h_pct: f32,
    pub primary_headroom_7d_pct: f32,
    pub aggregate_headroom_5h_pct: f32,
    pub healthy_targets: u32,
    pub available_concurrency_slots: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SwarmCaps {
    pub max_parallel: u32,                  // default 4
    pub max_run_tokens: u64,                // default 3_000_000
    pub ask_owner_token_threshold: u64,     // default 1_500_000
    pub ask_owner_agent_threshold: u32,     // default 12
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DowngradeReason {
    NotDecomposable,
    LowQuotaHeadroom,
    ConcurrencySaturated,
    NativeSwarmUnsupported,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SwarmMode {
    Single { downgrade_reason: Option<DowngradeReason> },
    NativeSwarm { max_parallel: u32, token_budget: u64, allow_subagent_model_downgrade: bool },
    MacroDag { max_parallel_lanes: u32, per_lane_token_budget: u64, allow_cross_provider_lanes: bool },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SwarmDecision {
    pub mode: SwarmMode,
    pub requires_owner_approval: bool,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ComputeRequest {
    pub space_id: i64,
    pub actor: ActorKind,
    pub policy: ComputePolicy,
    pub grants: Vec<SpaceComputeGrant>,
    pub snapshots: Vec<TargetUsageSnapshot>,
    pub current_target: Option<(String, String)>, // (device, instance_id)
    pub exclude_targets: Vec<(String, String)>,
    pub prefer_low_cost: bool,
    pub swarm_demand: Option<SwarmDemand>,
    pub swarm_caps: SwarmCaps,
    pub hysteresis: HysteresisConfig,
    pub now_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SwarmBudget {
    pub mode: SwarmMode,
    pub max_parallel: u32,
    pub token_budget: u64,
    pub requires_owner_approval: bool,
}

/// Authoritative instruction sent from Layer 2 to Layer 3 (opensecond-runner).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComputeDirective {
    pub directive_id: String,
    pub space_id: i64,
    pub actor: ActorKind,
    pub target: ComputeTarget,
    pub fence_token: Option<u64>,
    pub swarm_budget: Option<SwarmBudget>,
    pub strict_directive: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ComputeDecision {
    pub selected: ComputeTarget,
    pub score: f32,
    pub same_family_as_current: bool,
    pub requires_cross_engine_handoff: bool,
    pub swarm: Option<SwarmDecision>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitWorktreeSnapshot {
    pub worktree_path: String,
    pub branch: String,
    pub base_sha: String,
    pub head_sha: String,
    pub staged_files: Vec<String>,
    pub unstaged_diff_stat: String,
    pub untracked_files: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanStepSnapshot {
    pub step_id: i64,
    pub title: String,
    pub status: String, // "todo" | "doing" | "done" | "blocked" | "skipped"
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HandoffContext {
    pub task_id: i64,
    pub task_title: String,
    pub from_target: ComputeTarget,
    pub to_target: ComputeTarget,
    pub fence_token: u64,
    pub quota_hit: QuotaHit,
    pub worktree: Option<GitWorktreeSnapshot>,
    pub plan_steps: Vec<PlanStepSnapshot>,
    pub recent_notes: Vec<String>, // pre-masked by key_mask::mask
    pub max_chars: usize,          // default 12_000
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HandoffDirective {
    pub from_target: (String, String),
    pub to_target: (String, String),
    pub fence_token: u64,
    pub worktree_path: Option<String>,
    pub branch: Option<String>,
    pub user_turn_envelope: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RoutingError {
    NoPermittedTargetsInSpace { space_id: i64 },
    AllPermittedTargetsExhausted { earliest_recovery_ms: Option<i64> },
    InvalidPolicy { reason: String },
}

pub fn advance_health_state(
    current: &AccountHealthState,
    usage: &TargetUsageSnapshot,
    hit: Option<&QuotaHit>,
    cfg: &HysteresisConfig,
    now_ms: i64,
) -> AccountHealthState;

pub fn select_compute(req: &ComputeRequest) -> Result<ComputeDecision, RoutingError>;

pub fn decide_swarm_mode(
    demand: &SwarmDemand,
    pool: &PoolHeadroomSummary,
    caps: &SwarmCaps,
) -> SwarmDecision;

pub fn build_handoff_directive(ctx: &HandoffContext) -> HandoffDirective;
```

#### 4.2 Layer 2: HTTP / OpenAPI Contracts (`opensecond-api` + `opensecond-server`)

All payloads use camelCase JSON matching `opensecond-api`. Existing `/api/agents` and
`/api/rooms/{id}/agents` remain backward-compatible during rollout.

| Method & Route | Purpose | Key validation / errors |
| --- | --- | --- |
| `GET /api/agents?space=&principalKind=&includeGuests=` | List Space-scoped persistent Agents (Team Leads) with `homeSpace`, `principalKind` and `brain` | Returns all Spaces only when `space` omitted by owner |
| `POST /api/agents` | Create a Team Lead bound to `homeSpace`, `principalKind` and optional `brain` | `422` if `ExternalPrincipal` targets Personal Space |
| `GET, PUT /api/agents/{id}/brain` | Read or update a Team Lead's persistent Brain (`primary`, `policyId`, `options`) | `403 space_compute_denied` if target lacks grant in agent's `homeSpace` |
| `PUT /api/rooms/{id}/roster` (alias: `PUT /api/rooms/{id}/agents`) | Replace a Scope's Agent roster and visibility | `403 cross_space_agent_forbidden` / `external_principal_channel_forbidden` |
| `POST /api/rooms/{id}/guests` | Invite an external or cross-Space Agent as `thread_guest` on a bounded Thread/Task | `400` on ongoing Channels; enforces `LanePolicy::PerChannel` |
| `GET, POST /api/compute/policies` | List or create ordered cross-provider `ComputePolicy` definitions | `400` on empty tiers or invalid cooldown bounds |
| `PUT, DELETE /api/compute/policies/{id}` | Update or remove a `ComputePolicy` | `409 policy_in_use` if referenced by active Brain or Space profile |
| `GET, PUT /api/spaces/{id}/compute` | Manage a Space's `SpaceComputeGrant`s, default Chat policy and `WorkerProfile` map | `400` on unknown instance; explicit tuples only (no wildcards) |
| `POST /api/compute/preview` | Dry-run `select_compute` + `decide_swarm_mode` for diagnostics and UI transparency | Read-only; zero side effects |

Example `PUT /api/rooms/{id}/roster` request & `403` error:

```json
{
  "visibility": "private",
  "agents": [
    { "agent": "eng-lead", "mode": "active", "lanePolicy": "per_channel", "role": "member" }
  ]
}
```

```json
{
  "error": "agent 'northwind-liaison' is an external_principal for space 3 and cannot join channel 1 in space 1",
  "code": "external_principal_channel_forbidden"
}
```

Example `PUT /api/spaces/{id}/compute`:

```json
{
  "grants": [
    { "device": "workstation", "instanceId": "claude-team" },
    { "device": "workstation", "instanceId": "acp" },
    { "device": "workstation", "instanceId": "codex-pro" }
  ],
  "defaultChatPolicyId": "balanced-chat",
  "workerPolicies": {
    "coding": "coding-cross-provider",
    "analysis": "analysis-cross-provider",
    "research": "research-gemini-first",
    "ops": "ops-guarded-chain"
  }
}
```

#### 4.3 Layer 3: Thin `opensecond-runner` Directive Protocol

`POST /sessions` and `POST /sessions/{id}/turns` on the runner protocol accept an optional
`computeDirective` object (required once `strictDirective: true` cutover finishes in Phase 4):

```json
{
  "directiveId": "dir-01j9k8...",
  "spaceId": 2,
  "actor": { "kind": "task_worker", "profile": "coding", "taskId": 412 },
  "target": {
    "device": "workstation",
    "instanceId": "acp",
    "driver": "acp",
    "continuationFamily": "acp-gemini",
    "model": "gemini-pro-orchestrator-neon",
    "options": { "thinking": "high" }
  },
  "fenceToken": 7,
  "swarmBudget": {
    "mode": "macro_dag",
    "maxParallelLanes": 3,
    "perLaneTokenBudget": 400000,
    "requiresOwnerApproval": false
  },
  "handoff": {
    "worktreePath": "/var/work/t-412",
    "branch": "task/412-compute-cutover",
    "userTurnEnvelope": "[Handoff]\nPrevious engine hit five_hour limit..."
  },
  "strictDirective": true
}
```

Thin-node invariants on `opensecond-runner`:

1. **Exact execution, zero silent substitution.** When `strictDirective` is `true`, the runner
   launches the exact `(instanceId, driver, model, options)` named in `target`. If that instance is
   disabled, missing or expired on the runner, it returns `Refused` immediately rather than falling
   back to Claude or another local account.
2. **Immediate failure & snapshot reporting instead of local rehoming.** On a mid-turn `QuotaHit`,
   the runner stops the turn cleanly, captures `GitWorktreeSnapshot` when running in a git repo,
   emits the structured `QuotaHit` event to the server, and waits for the server's next
   `ComputeDirective` (or `HandoffDirective`).
3. **Local ownership boundaries stay intact.** `opensecond-runner` retains local secret storage
   (`providers/store.rs`), child process supervision, local git worktree lifecycle, SSE live stream
   emission and offline outbox durability (`store/outbox.rs`).
4. **Restart and disconnect safety.** Existing runner sessions survive server restarts and carry
   the stored `directiveId` and `fenceToken` until superseded by a newer directive.
5. **Dual-mode rolling compatibility.** During Phase 4 before Phase 5 removes legacy runner pickers,
   directives with `strictDirective: true` bypass `Accounts::pick` / `Accounts::pick_in_family` and
   bypass `switch::route`'s Claude fallback, while older servers omitting `computeDirective`
   continue working until upgraded.

---

### Section 5. Security and Isolation Invariants

1. **Fail-closed Space compute grants.** A session in Space `S` can never consume quota on an
   instance lacking an explicit `provider_account:<dev>:<inst>#space@space:<S>` grant. Missing
   ReBAC evaluation state fails closed (`RoutingError::NoPermittedTargetsInSpace`).
2. **Zero external-principal bleed into Personal or internal Channels.** `PrincipalKind::ExternalPrincipal`
   agents are refused on `SpaceKind::Personal` creation (`422`) and on any ongoing Channel roster
   outside their bounded client Space (`403`).
3. **Strict Brain and memory partitioning.** Cross-Space or guest invocation on a bounded Thread or
   Task never copies the host Space's `Space(space)` memory or ancestor Scope Cards into the guest
   turn (ADR 0045 Section 3) and never grants the guest access to host Space compute accounts.
4. **Fenced single-writer handoff.** Every cross-engine handoff advances `FencedTaskClaim` in
   `opensecond-durable`. Any lingering tool call from the old worker carrying an old `fence_token`
   is rejected with `409 stale_fence`.
5. **Secret scrubbing across provider boundaries.** Before embedding git diff summaries, command
   tails or `task_note` lines into `HandoffDirective.user_turn_envelope`, Layer 2 passes all text
   through `opensecond_core::guard::key_mask::mask`, preventing credentials seen by Provider A from
   being forwarded to Provider B.
6. **Uniform `Guarded` policy across all drivers.** Every Task Worker runs under
   `ExecutionPolicy::Guarded` (`POST /mcp/worker`, `POST /ultra/gate` / hook gate) and
   `ConnectionGate` (ADR 0046), whether executed by Claude CLI, ACP (`agy`), Codex, or a local
   model.

---

### Section 6. Phased Migration and Rollout Plan

Each phase ships independently without breaking older desktop or mobile clients:

| Phase | Repository | Deliverables |
| --- | --- | --- |
| 1 | `opensecond/opensecond` | This ADR (`0047`). |
| 2 | `opensecond/runtime` | New zero-I/O crate `crates/opensecond-compute` (`ActorKind`, `WorkerProfile`, `ComputePolicy`, `SpaceComputeGrant`, `advance_health_state`, `select_compute`, `decide_swarm_mode`, `build_handoff_directive`), deterministic property tests, and English/Arabic `craftnotes.dev` explainers (`bayt.craftnotes.dev/compute/`). |
| 3 | `opensecond/opensecond` | Pin bump for `opensecond-compute`; SQLite migration adding `agents.home_space`, `agents.principal_kind`, `agents.brain_json`, `space_compute_policies`, `space_compute_grants`; ReBAC schema additions; `GET /api/agents?space=`, `PUT /api/agents/{id}/brain`, `PUT /api/rooms/{id}/roster` (plus `/agents` alias) enforcing Space + principal isolation; `POST /api/channels` honoring `spaceId`. |
| 4 | `opensecond/opensecond` | Server `services::compute` (`ComputeRouter`, fleet `AccountHealthState` hysteresis ledger, `decide_swarm_mode` integration into `services::workers` and `POST /ultra/gate`, cross-engine `HandoffDirective` + `FencedTaskClaim` bump + `GitWorktreeSnapshot`); `ComputeDirective` wire support in `opensecond-api` and thin execution mode (`strictDirective: true`) in `opensecond-runner`. |
| 5 | `opensecond/opensecond` | One-time idempotent startup migration converting existing `assistant-pin`, `picker-default-chat`, `picker-default-tasks` and `Space.default_model` into Personal Space `agent:main` Brain and default `WorkerProfile` policies; delete `roomAccount:*` orphaned rows, `services/picker.rs`, `routes/picker.rs`, `api/providers/picker.rs`, `EmberModels::set_room_choice`, `Rooms.runtime`, `PrefKey::{Pin, On, DefaultChatModel, DefaultTasksModel}`, and runner-side fallback pickers (`Accounts::{ranked, pick, pick_in_family, pick_initial_non_claude}` and `switch::route` Claude fallback). |

**Upgrade compatibility during rollout.** On existing installations upgrading to Phase 5, the
startup migration grants all already-configured provider instances to `space:personal` (preserving
day-zero continuity per ADR 0046), migrates `picker-default-tasks` into `space:personal`'s
`Coding` `ComputePolicy`, and migrates `assistant-pin` (if set) into `agent:main`'s Brain primary
tier so existing owners experience zero broken tasks.

---

### Section 7. Alternatives Considered

1. **Keep model pickers on Channels (`picker:{room}` + `RoomPick`).** Rejected. Once multiple
   Team Leads collaborate in one Channel (ADR 0045), a Channel-level model binding either forces
   heterogeneous Agents onto one model or silently overrides an Agent's persona-tuned Brain.
2. **Allow mixed `continuation_family` members inside existing `PoolPolicy`.** Rejected.
   `PoolPolicy` assumes every member can use `RelinkTranscript` or `SharedStore` directly. Mixing
   providers inside `PoolPolicy` without a separate `ComputePolicy` and explicit `HandoffDirective`
   would either drop conversation state silently or fail `--resume` across incompatible transcript
   formats.
3. **Keep autonomous routing and failover on `opensecond-runner` by replicating ReBAC and quota
   ledgers to every machine.** Rejected. Replicating Space ReBAC grants, fleet-wide 5h/7d quotas
   across peer machines and `FencedTaskClaim` state onto N runners reintroduces split-brain races
   and violates ADR 0046's thin-execution boundary.
4. **Keep `task.ultra` as a quota-blind binary toggle.** Rejected. Launching a 4-lane or 12-agent
   fan-out when a Space's primary account is at 88% of its 5-hour window exhausts the pool mid-run
   and stalls dependent tasks, whereas downgrading to `Single` or shifting to cross-provider
   `MacroDag` lanes preserves throughput within available quota.

## Consequences

### Positive

- **Zero cross-Space or external-principal leakage.** Space ownership on Agents, explicit
  `SpaceComputeGrant`s and strict roster validation prevent external-facing agents or cross-Space
  runs from entering Personal Channels or spending another Space's quota.
- **One unified, testable routing engine.** Putting `select_compute`, hysteresis, `decide_swarm_mode`
  and `build_handoff_directive` in zero-I/O `opensecond-compute` allows deterministic property
  testing across quota exhaustion, reset edges, swarm downgrades and failover chains before wiring
  the server.
- **Resilient multi-provider throughput.** Coding, analysis, research and ops workers share one
  clean abstraction capable of failing over across Claude, Gemini/ACP, Codex and local models
  without losing git worktree changes or repeating completed plan steps.
- **Thin, predictable runners.** `opensecond-runner` stops carrying duplicated policy/ranking logic
  and executes exact server-issued `ComputeDirective`s.

### Negative

- **Additional library pin and server coordination.** Implementation spans `opensecond/runtime`
  (`opensecond-compute`) and `opensecond/opensecond`, requiring coordinated Phase 2-5 rollout across
  server and runner versions.
- **Cross-engine handoff latency.** Switching between incompatible `continuation_family` drivers
  starts a fresh provider process and pays one cold `[Handoff]` user-turn prime instead of a
  same-family `--resume`.

### Risks and Guardrails

1. **Prompt-cache churn from aggressive rebalancing.** Hysteresis (`70%/80%` exit deadband,
   `85%/90%` drain entry) combined with the `+12.0` `sticky_bonus` keeps active turns pinned to
   healthy accounts and restricts switching strictly to draining/cooldown boundaries.
2. **Stale runner versions during Phase 4 cutover.** Keep `strictDirective` optional during Phase 4
   so older paired runners still work while updated runners obey exact directives; enforce
   `strictDirective: true` across the fleet in Phase 5.
3. **Secret leakage in cross-engine handoffs.** Masking all notes and diffs through
   `opensecond_core::guard::key_mask::mask` and bounding `HandoffDirective` to `12_000` characters
   is enforced directly inside the handoff builder test suite.
