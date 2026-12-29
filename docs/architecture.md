# Architecture

opensecond is one repository for every part of the product: the Rust server, the Electron desktop app, the
React Native mobile app, the web app, and the TypeScript packages they share. The decision and
its reasons are in [ADR 0003](adr/0003-monorepo-layout.md).

## The rule

**The Rust server is the single source of truth for the API.** The schemas come from the
`opensecond-api` types, and the paths from the server's handlers. Tests hold the generated OpenAPI
document to what the server really does:

- every served route is documented, and every documented one is served;
- real responses are validated against the document;
- every live-stream event is a `LiveEvent`.

A snapshot test keeps `crates/opensecond-server/openapi.json` current. `@opensecond/api-types` is
generated from that file, and a CI job fails if the committed types differ. [ADR 0003](adr/0003-monorepo-layout.md)
has the details. These checks arrive with the server's first slice and the first TypeScript package;
the Status table below says what exists today.

Design tokens have one committed source, `packages/design-tokens/tokens.json`. The TypeScript
package's build step generates its code from it, so there is no generated token file to keep in step.

## Layout

```
opensecond/
├── apps/
│   ├── desktop/          Electron + React/TypeScript desktop app (@opensecond/desktop)
│   ├── mobile/           React Native app, iOS and Android
│   └── web/              web app, TypeScript and React
├── crates/
│   ├── opensecond-server/      the server: an axum binary, and the OpenAPI document it serves
│   ├── opensecond-core/        domain logic, no I/O
│   ├── opensecond-db/          SeaORM entities and migrations
│   ├── opensecond-api/         request and response types, the OpenAPI schemas
│   ├── opensecond-client/      blocking Rust HTTP client for the CLI and tests
│   ├── opensecond-cli/         the `opensecond` command line, on opensecond-client
│   ├── opensecond-identity/    machine keys, machine ids and signed statements
│   ├── opensecond-relay/       the relay and the account directory: one binary (the directory so far)
│   ├── opensecond-sealed/      sealed sessions: the Noise handshake, records and CPace pairing, no I/O
│   ├── opensecond-runner/      the runner: runs coding-agent sessions on each machine for the server
│   ├── opensecond-acp/         one Agent Client Protocol client: an agent process over stdio
│   └── opensecond-plugin-sdk/  narrow SDK contracts between the server microkernel and built-in plugins
├── plugins/                    built-in microkernel plugins (opensecond-plugin-*, workspace glob plugins/*)
│   ├── beliefs/                grounding and belief revision plugin
│   ├── briefings/              meeting prep, nightly rollups, and report digests
│   ├── calendar/               calendar day/week/month view, reminders, and cloud/Mac bridge
│   ├── calls/                  recorded-call pipelines, live rolling transcripts, and copilot hints
│   ├── compact/                observation masking and session compaction trigger
│   ├── connectors/             inbound external connector bridge
│   ├── dark/                   off-the-record room orchestration and routing policy
│   ├── family/                 shared-home member directory, room reminders, and family endpoints
│   ├── focus/                  attention stack, turn routing, and task-plan DAG
│   ├── hands/                  browser CDP/desk automation, Chrome relay, and Mac helper integration
│   ├── health/                 health and screen-time ingestion and cues
│   ├── memory/                 retrieval, profile synthesis, and learning observations
│   ├── messaging/              Slack, Gmail, IMAP, WhatsApp, voice notes, routing, and send guardrails
│   ├── notes/                  owner quick notes, daily diary entries, and diary search bridge
│   ├── onboarding/             guided First Steps checklist and cards
│   ├── perceive/               local/hosted relevance perception gate
│   ├── routines/               daily/weekly routines, quiet hours, and schedule-source projection
│   ├── theme/                  cross-device colour/typography theme preferences and contrast checks
│   ├── voice/                  realtime voice calls, voice asks, and dictation transcription
│   └── wake/                   Value of Computation gate on event wakes
├── packages/             TypeScript packages, one pnpm workspace
│   ├── api-types/        TS schemas generated from the server's OpenAPI document
│   ├── client-api/       shared HTTP/SSE transport and REST endpoint facades
│   ├── connect/          TS route rules and statements, on the shared vectors
│   └── design-tokens/    Layer 0 design tokens (colours, type, spacing, motion)
├── docs/
│   ├── adr/              architecture decision records
│   └── architecture.md   this page
├── deploy/               the self-host package: Docker image and compose file
│   └── relay/            (planned) the relay's container image and compose file
├── xtask/                Rust task runner: macOS bundle, release
├── patches/              fixes to npm packages, applied by pnpm on install
├── Cargo.toml            the Rust workspace
├── package.json          the pnpm workspace root
├── pnpm-workspace.yaml
└── .github/workflows/    CI
```

| Folder | Why it exists |
| --- | --- |
| `apps/` | Everything a user installs or opens; each app is built and shipped on its own. |
| `apps/desktop` | The macOS, Windows, and Linux desktop app, built with Electron, React, and TypeScript ([ADR 0040](adr/0040-electron-desktop-and-design-system.md)), speaking HTTP/SSE to `opensecond-server`. It can run the server on its own computer, the built-in server ([ADR 0030](adr/0030-the-hut-inside-the-app.md)): the binary ships in the bundle and is driven as a process, never linked. |
| `apps/mobile` | The iOS and Android app, in React Native, one codebase for both phones. |
| `apps/web` | The browser app, in TypeScript and React, sharing the generated client with mobile. |
| `crates/` | Core Rust libraries, the server microkernel, and `opensecond-plugin-sdk`, so `crates/*` is part of the Rust workspace's member glob. |
| `crates/opensecond-server` | The HTTP/SSE server: routing, middleware, wiring. It is the only place that serves the API, so it owns `openapi.json`. |
| `crates/opensecond-core` | Domain rules (pairing, sessions, rooms, ETags, agents and approvals) with no I/O, so they're unit-tested without a database or network; shared across the Rust crates. |
| `crates/opensecond-db` | SeaORM entities, migrations and repositories in one place, the only crate that knows the server's schema. |
| `crates/opensecond-api` | The contract types every Rust side shares, and their OpenAPI schemas (optional feature). |
| `crates/opensecond-client` | A blocking Rust client for the contract, used by the CLI and integration tests. |
| `crates/opensecond-cli` | The `opensecond` command line ([docs/cli.md](cli.md)): sign in with a pairing code, status, doctor, machines (`huts`), channels (`rooms`), ask, chat and tasks, as text or `--json`. A binary on `opensecond-client`, so it speaks the contract directly. |
| `crates/opensecond-identity` | A machine's Ed25519 keys, the machine id derived from the public key, and the one encoding of every signed statement ([ADR 0007](adr/0007-connectivity.md)): [`opensecond-runtime-identity`](https://github.com/opensecond/runtime), pinned by commit, bound to OpenSecond's prefixes and pairing address. No I/O, so every side signs and checks the same bytes. |
| `crates/opensecond-relay` | The relay machines dial out to and the account directory, one binary ([ADR 0007](adr/0007-connectivity.md)). The directory is built (`src/directory/`, with its own SQLite file and migrations, since the server's schema in `opensecond-db` is not the relay's); the gateway is planned. |
| `crates/opensecond-sealed` | Sealed sessions between a device and a machine ([ADR 0008](adr/0008-end-to-end-encryption.md), [sealed.md](sealed.md)): the `Noise_XX_25519_ChaChaPoly_SHA256` handshake on snow, with a 25519 that refuses an all-zero key agreement, the hellos and static statements, records, rekeying and close codes, and the CPace pairing exchange on ristretto255, as state machines over bytes. It does no I/O: opensecond-client and opensecond-server drive it; the relay never depends on it. Its tests write and check the vectors in `crates/opensecond-api/tests/fixtures/connect/sealed/`. |
| `crates/opensecond-runner` | The runner on each machine, the other side of the runner protocol ([ADR 0017](adr/0017-runners-machines-and-accounts.md), [ADR 0033](adr/0033-the-runner-in-rust.md)): Claude Code sessions through its command line, accounts and their limits, machine samples, and the service it installs as. Its own SQLite file, as the relay has. |
| `crates/opensecond-acp` | One client for the Agent Client Protocol: an agent's process over its standard input and output (JSON-RPC 2.0, one message per line), the version handshake (offers 2, takes 1 or 2), sign-in, sessions new, loaded or resumed, prompts and their updates, cancel, and the agent's permission requests for the caller to answer. The runner's ACP engine drives its sessions on it. |
| `crates/opensecond-plugin-sdk` | Public contracts between the `opensecond-server` microkernel and built-in plugins: manifests, lifecycle hooks, storage handles, tool/router registrars, and reader traits ([ADR 0042](adr/0042-microkernel-plugin-architecture.md)). |
| `plugins/` | Built-in microkernel plugins, laid out as `plugins/<short-name>` with package name `opensecond-plugin-<short-name>` (workspace glob `plugins/*`). Only plugin crates belong directly under `plugins/`; `crates/opensecond-plugin-sdk/tests/workspace_boundaries.rs` enforces the layout and dependency boundary. |
| `packages/` | TypeScript shared by mobile and web, kept in one pnpm workspace. |
| `packages/api-types` | Generated TypeScript schemas from the server's OpenAPI document, so clients share one checked contract. |
| `packages/client-api` | Shared Layer 1 HTTP/SSE transport, wire constants, and domain REST endpoint facades consumed by Desktop and Mobile. |
| `packages/connect` | (planned) The route rules and the statement encoding in TypeScript for mobile and web, held to the Rust ones by the shared test vectors in `crates/opensecond-api/tests/fixtures/connect/`. |
| `packages/tool-lines` | How a session's tool calls read in the desktop and phone apps: one plain line per call (a verb and what it acted on), its input and output kept short, without the harness's own notes, and with anything that looks like a secret or a key's path masked. |
| `packages/design-tokens` | One source of colours, type and spacing, read by the TS builds and app stylesheets. |
| `docs/` | Decisions (`adr/`) and this map, next to the code they describe. |
| `deploy/` | What self-hosters run: the server's Docker image and a compose file. |
| `deploy/relay/` | (planned) What a self-hosted relay runs: its container image and a compose file. |
| `xtask/` | Repository tasks in Rust (the macOS bundle, release), so there are no shell scripts to keep in sync. |
| `patches/` | Fixes to npm packages that their releases don't have yet, applied by pnpm on every install (`patchedDependencies` in `pnpm-workspace.yaml`), so a fix lives in the repository instead of a fork. |
| Root files | `Cargo.toml` is the Rust workspace, `package.json` and `pnpm-workspace.yaml` the JS one, `.github/workflows` CI for both. |

## Dependencies between the parts

```
apps/desktop ──► HTTP/SSE ──► opensecond-server ──► opensecond-api, opensecond-core, opensecond-db
       └── sidecar process (ADR 0030) ──► opensecond-server
opensecond-server ──► opensecond-plugin-* ──► opensecond-plugin-sdk, opensecond-api, opensecond-core
opensecond-cli ──► opensecond-client, opensecond-api, opensecond-identity
opensecond-relay ──► opensecond-api, opensecond-identity
opensecond-sealed ──► opensecond-identity
opensecond-runner ──► (tests only) opensecond-api
opensecond-db ──► opensecond-core
xtask ──► opensecond-api (the release feed), opensecond-core
mobile, web ──► packages/client-api ──► packages/api-types ◄── crates/opensecond-server/openapi.json
            └─► packages/design-tokens

planned (ADR 0007, ADR 0008):
opensecond-client, opensecond-server ──► opensecond-identity, opensecond-sealed
mobile, web ──► packages/connect ◄── crates/opensecond-api/tests/fixtures/connect/ (the vectors)
```

- `opensecond-core` depends on no other workspace crate and does no I/O, so domain rules
  (pairing, sessions, rooms, ETags, approvals) are unit-tested without a database or network.
- `opensecond-identity` depends on no other workspace crate and does no I/O: the server keeps the
  key file, and callers send what is signed.
- `opensecond-sealed` depends only on `opensecond-identity` among the workspace's crates, and does no
  I/O: its drivers own the byte streams, the deadlines and the inner yamux.
- `opensecond-api` depends only on `opensecond-identity`, whose keys, ids and signatures the connect,
  relay and directory types carry. It is serde types, with optional `openapi` (utoipa) and
  `validate` (garde) features.
- `opensecond-db` maps between its entities and `opensecond-core`'s domain types. Application code
  contains no SQL: the schema is defined in migrations.
- `opensecond-server` wires everything once, in `main`, into axum `State`. It uses constructor
  injection with no container.
- Built-in plugins live in `plugins/<short-name>` (`opensecond-plugin-<short-name>`) while
  `opensecond-plugin-sdk` stays in `crates/opensecond-plugin-sdk`. An automated test
  (`crates/opensecond-plugin-sdk/tests/workspace_boundaries.rs`) inspects `cargo metadata` and the
  `plugins/` directory to guarantee every crate under `plugins/` is an `opensecond-plugin-*`
  crate and that no plugin crate (nor the SDK) depends directly or transitively on
  `opensecond-server`, `opensecond-db`, or sibling plugins.
- `apps/desktop` doesn't link `opensecond-server`: the built-in server it runs is the server's binary,
  bundled beside the app and started as a process (its `serve`, `pair --json`, `id` and
  `--version`), and spoken to over HTTP like any server.

## Plugging an area into the server

Three places in `crates/opensecond-server` take every feature area: the MCP endpoint's tools, the
settings actions and the state's keys. Each is a registry, so an area adds a module of its own
and a line ([ADR 0009](adr/0009-mcp-settings-and-state-groundwork.md) has the reasons). The
area's logic lives in its service (`services/<area>.rs`), tested on its own; these are thin.

- **An MCP tool** (`POST` at `opensecond_api::paths::MCP_ROOM`, called by a channel's agent session): a
  module `src/mcp/tools/<area>.rs` (declared with `mod <area>;` in `src/mcp/tools/mod.rs`) with a
  type implementing `Tool`: its `name`, its `description`, an `Args` type deriving `Deserialize`,
  `utoipa::ToSchema` and `garde::Validate` (or `NoArgs`), and `async fn call(&self, ctx:
  &ToolContext, args)`, which calls the area's service through `ctx.app` and acts in `ctx.room`.
  Then one line in `room_tools()`: `tool(<area>::TheTool),`. Its test calls the endpoint
  (`tests/server/common.rs` has the helpers: `rpc`, `call_tool`, `text`): `tools/list` lists it,
  `tools/call` does what it says.
- **A settings action** (`POST /api/settings`): a module `src/settings/<area>.rs` (declared in
  `src/settings/mod.rs`) with a type implementing `Action`: its `key` (the body field, already
  in `ORDER`, which fixes when it runs) and `async fn apply(&self, ctx: &ActionContext, body:
  &Body)`, which reads its field (and any that go with it), does nothing for a field of the wrong
  kind, and refuses with `ActionError::Refused` (400 `{ ok: false, error }`). Then one line in
  `actions()`: `action(<area>::TheAction),`; and the field in `opensecond-api`'s `SettingsRequest`.
- **A state key** (`GET /api/state` and every settings answer): the area's service as a field
  of `services::state::Sections`, its line where `AppState::new` makes the `Sections`, and the
  key read from it in `StateService::state`'s `State`, in place of its stand-in
  (`issues: self.sections.tasks.issues().await?,`; a service error that is not a
  `DbError` goes through `.map_err(StateError::section)?`).

## Microkernel vs. Built-in Plugins

OpenSecond splits `opensecond-server` into a narrow microkernel host and isolated built-in plugins
under `plugins/*` ([ADR 0042](adr/0042-microkernel-plugin-architecture.md)), enforced by
`crates/opensecond-plugin-sdk/tests/workspace_boundaries.rs`. Every `plugins/<short-name>` crate
must be named `opensecond-plugin-<short-name>`, and neither the SDK nor any plugin may depend
directly, transitively, in dev-dependencies, or in build-dependencies on `opensecond-server`,
`opensecond-db`, or sibling plugins.

### Microkernel Core (`crates/opensecond-server`)

- **Context Nodes, Rooms, and Scopes:** room lifecycle, conversation tree, Space ownership, pins,
  uploads, and per-room context tracking.
- **Actors, Auth, ReBAC, and Guardrails:** device pairing, sessions, agent permissions, approval
  gates, outward-action guardrails, and secret links.
- **Work Contracts, Tasks, Threads, Runners, and Workers:** task board/plans, task threads, runner
  pairing/links, worker orchestration, and coding-agent session transport.
- **Compute, Providers, and Pools:** provider instances, failover pools, routing policies, and
  built-in AI switching.
- **Event Bus, Live, and State:** `LiveHub` SSE, `GET /api/state`, `POST /api/settings`, activity
  log, and durable scheduling seams.
- **Plugin Host:** `PluginRegistry`, `HookBus`, `ToolRegistry`, `KernelEventBus`, isolated
  `plugin_<id>_*` SQLite storage handles, and external plugin adapter.
- **Sealed Relay Uplink & Connections Gate:** `uplink/`, `sealed/`, OAuth/vault token handling,
  Space-scoped connection routing, and dependency outage tracking.

### Built-in Plugins (`plugins/*`, 20 crates)

| Plugin | Crate | Owned Domain | Route Prefix / Surface |
| --- | --- | --- | --- |
| `beliefs` | `opensecond-plugin-beliefs` | Grounding and belief revision | `/api/plugins/beliefs` |
| `briefings` | `opensecond-plugin-briefings` | Meeting prep, nightly rollups, report digests | `/api/plugins/briefings`, hooks, MCP tools |
| `calendar` | `opensecond-plugin-calendar` | Calendar day/week/month view, reminders, focus blocks, cloud/Mac bridge | `/api/calendar`, MCP tools (`calendar`, `reminders`, `add_event`, `add_reminder`) |
| `calls` | `opensecond-plugin-calls` | Recorded-call pipelines, live rolling transcripts, copilot hints, transcript parsing | `/api/calls` (`/api/calls/*`), MCP tools (`mac_record`, `call_transcribe`) |
| `compact` | `opensecond-plugin-compact` | Observation masking and session compaction trigger | `/api/plugins/compact`, `before_turn_compact` |
| `connectors` | `opensecond-plugin-connectors` | Inbound external connector bridge | `/api/plugins/jisr`, webhooks, MCP tools |
| `dark` | `opensecond-plugin-dark` | Off-the-record room orchestration and routing policy | `/api/plugins/dark` (zero tools/hooks) |
| `family` | `opensecond-plugin-family` | Shared-home member directory, room reminders, family endpoints | `/family` (`/family/*`, currently `501` while gated off) |
| `focus` | `opensecond-plugin-focus` | Attention stack, turn routing, task-plan DAG | `/api/plugins/focus`, hooks, MCP tools |
| `hands` | `opensecond-plugin-hands` | CDP/desk browser automation, Chrome profile discovery and relay, Mac helper | `/api/browser` (`/api/browser/*`, `/api/chrome/*`, `/chrome/*`, `/api/mac/*`), 25 `browser_*`/`chrome_pair`/`mac_*` MCP tools |
| `health` | `opensecond-plugin-health` | Health and screen-time ingestion and cues | `/api/plugins/health`, hooks, MCP tools |
| `memory` | `opensecond-plugin-memory` | Retrieval, profile synthesis, learning observations | `/api/plugins/memory`, hooks, MCP tools |
| `messaging` | `opensecond-plugin-messaging` | Slack, Gmail, IMAP, WhatsApp, voice notes, intake routing, send guardrails | `/api/whatsapp` (`/api/whatsapp`, `/api/whatsapp/in`, `/wa/{token}`, `/gmail/callback`), 18 messaging MCP tools |
| `notes` | `opensecond-plugin-notes` | Owner quick notes, daily diary entries, note search bridge | `/api/notes`, MCP tools (`notes`, `note_search`, `diary_write`) |
| `onboarding` | `opensecond-plugin-onboarding` | Guided First Steps checklist and chat cards | `/api/onboarding`, hooks, `show_onboarding_card` |
| `perceive` | `opensecond-plugin-perceive` | Local/hosted relevance perception gate | `/api/plugins/perceive`, hooks, MCP tools |
| `routines` | `opensecond-plugin-routines` | Daily/weekly routine schedules, quiet hours, schedule-source projection | MCP tool (`set_routines`), `AssistantSchedule` |
| `theme` | `opensecond-plugin-theme` | Cross-device colour/typography theme preferences, contrast validation | `/api/theme`, MCP tool (`theme`) |
| `voice` | `opensecond-plugin-voice` | Realtime voice calls, voice asks, streaming dictation transcription | `/api/voice` (`/api/voice/*`, `/api/transcribe`) |
| `wake` | `opensecond-plugin-wake` | Value of Computation gate on event wakes | `/api/plugins/wake`, `wake_gate` |

### Vertical Extraction Roadmap Status

Complete: all 20 built-in microkernel plugins live in isolated crates under `plugins/*` with zero
dependency on `opensecond-server`, `opensecond-db`, or sibling plugins. `crates/opensecond-server`
now acts strictly as a thin microkernel host and adapter layer for every vertical domain.

## Status

| Part | Exists today |
| --- | --- |
| Workspace, CI (fmt, clippy, rustdoc, tests, builds, coverage, deny, machete, secret scan, workflow lint) | yes |
| `crates/opensecond-api`, `crates/opensecond-client` | in progress |
| `apps/desktop`, `xtask` | yes |
| `crates/opensecond-server`, `opensecond-core`, `opensecond-db` (ADR 0002 first) | in progress |
| OpenAPI document, its snapshot and route tests | with the server's first slice |
| `@opensecond/api-types` & `@opensecond/client-api` and the `js` CI job | yes (drift-checked against OpenAPI) |
| `packages/design-tokens` | yes |
| `apps/mobile` | yes: the React Native app (iOS and Android), checked by the `js` CI job (ADR 0003), consuming `@opensecond/api-types` and `@opensecond/client-api` |
| `apps/web`, `deploy/` | placeholders |
| The MCP endpoint and its tools, the settings actions, the state's sections (ADR 0009) | yes: the registries, with `theme`, `ui` and the theme routes; the areas add theirs |
| Tasks, projects, areas, findings, artifacts, runs and the plan (ADR 0015) | yes: the tables, the board and the state's keys, `/api/tasks*`, `/api/artifacts/*`, `/api/scheduled`, their settings actions and tools; the workers, runner sessions and projects' channels plug in when their areas land |
| Task plans (ADR 0035): a task's steps (`plan_steps`), the plan tools, each task's plan in the state and on its page | yes: behind `--task-plans` (`OPENSECOND_TASK_PLANS`), off by default |
| The agent runtime (a CLI session per channel, failover, interrupt), the wake rule, check-ins, watches, routines and the assistant's own tools (ADR 0014) | yes: `Silent` unless `OPENSECOND_AGENT_COMMAND` is set |
| The assistant's workers (a CLI session per task on `POST /mcp/worker`), ultra runs (`POST /ultra/gate`) and the guard rails: grants, the chat's OK, a card's Send it, Go ahead cards, outward steps, the ask guard, keys masked (ADR 0018) | yes: workers run when `OPENSECOND_AGENT_COMMAND` is set; the ask guard's judge with it |
| The agent's model provider, saved from the apps (ADR 0028), and the OpenAI bridge the CLI reaches `openai` and `openai-compatible` through, on its own loopback listener (ADR 0029) | yes: the bridge listens when `OPENSECOND_AGENT_COMMAND` is set |
| Releases on GitHub (ADR 0032, docs/releasing.md): `cargo xtask release`, `release.yml`, the signed feed | yes: the first tag still to cut |
| The desktop updater (ADR 0005) reading GitHub's releases | in progress |
| Connectivity (ADR 0007): `crates/opensecond-identity`, the connect, relay and directory types in `opensecond-api`, and the shared vectors | yes |
| Connectivity (ADR 0007): the account directory (`crates/opensecond-relay`, `opensecond-relay serve --role directory`, docs/directory.md) | yes: plain HTTP behind a TLS proxy until the gateway brings TLS |
| End-to-end encryption (ADR 0008): `crates/opensecond-sealed` and sealed.md's vectors | yes |
| The machine's uplink and sealed sessions (ADR 0007 part 7, ADR 0008): `OPENSECOND_RELAY`, `opensecond-server`'s `uplink/` and `sealed/` (the handshake per stream, device keys on their rows, pairing sessions and the sealed pairing routes, tickets and their retirement, marks) | yes |
| The client's routes (ADR 0007 part 4, ADR 0008): `opensecond-client`'s `routes/` (the race, moving back, hold-downs, the plain-HTTP token rule, the relay's close codes) and `transport/sealed/` (`Sealed<RelayDial>`, tickets, pairing through the relay) | yes: the apps' stores, Connections and `packages/connect` come next |
| Connectivity (ADR 0007): the server's probe (`GET /api/connect/probe`) | yes: direct listeners; relayed probes come with sealed sessions |
| Connectivity (ADR 0007): the server's route list, routes and their race in `opensecond-client` and `packages/connect`, the relay's gateway (`crates/opensecond-relay`, `deploy/relay/`), the machine's uplink, account sign-in | planned |
