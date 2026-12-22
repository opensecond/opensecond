# 0043. Jisr External Connector Bridge (`opensecond-plugin-connectors`)

- Status: Proposed
- Date: 2026-12-07
- Builds on: [ADR 0002](0002-rust-server.md) (Rust server), [ADR 0003](0003-monorepo-layout.md) (monorepo layout), [ADR 0009](0009-mcp-settings-and-state-groundwork.md) (MCP, settings, and state registries), [ADR 0040](0040-electron-desktop-and-design-system.md) (Electron desktop and Design System), [ADR 0041](0041-three-plane-infrastructure-ux.md) (three-plane infrastructure UX and Connections plane), [ADR 0042](0042-microkernel-plugin-architecture.md) (microkernel and built-in plugin architecture)

## Context

OpenSecond needs a vendor-neutral, durable bridge for ingesting external signals (starting with GitHub issues, pull requests, issue comments, check/workflow updates, and notifications) into the microkernel event stream and operator views without bloating `opensecond-server`'s core service graph or coupling external provider protocols directly into `AppState`.

To keep protocol normalization, retry semantics, lease fencing, and cursor checkpoints reusable across standalone CLI tools, workers, and embedded apps, the connector runtime lives in the external `jisr` library family (`opensecond-connector-core`, `opensecond-connector-runtime`, and `opensecond-connector-github`). Wrapping those libraries in a dedicated built-in microkernel plugin (`plugins/connectors`, package `opensecond-plugin-connectors`) with an async `sqlx` SQLite storage adapter completes [ADR 0042](0042-microkernel-plugin-architecture.md) Phase 2e while upholding strict safety boundaries:

1. **Strictly inbound-only isolation.** External bridge connectors must never execute outbound mutations, post comments, modify tickets, or dispatch actions back to upstream providers.
2. **Fail-open fresh installs.** Unconfigured servers, developer checkouts, and CI runs must boot cleanly with zero network traffic, zero required credentials, and `PluginHealthStatus::Healthy`.
3. **Resumable sync across restarts.** Incremental checkpoints (`ETag` / `If-Modified-Since` / `since` watermarks), deduplication markers, worker leases, and connection health must persist durably in SQLite when configured.
4. **Zero secret persistence.** API tokens and webhook HMAC secrets must never be written into SQLite configuration tables, OpenAPI payloads, logs, or UI responses.

## Decision

We introduce `plugins/connectors` (`opensecond-plugin-connectors`) as the 8th built-in microkernel plugin (`plugin_id = "jisr"`), bridging `opensecond-connector-core`, `opensecond-connector-runtime`, and `opensecond-connector-github` into OpenSecond's microkernel alongside an async `sqlx` `StateStore`/`EventSink` adapter (`JisrSqliteStore`) using the canonical `opensecond-connector-sqlite` v1 schema.

### 1. Layered Architecture & Crate Dependencies

```
+-------------------------------------------------------------------+
|                  Desktop UI (apps/desktop, lazy)                  |
|    PluginSlot("settings.panel") -> JisrSettingsPanel.tsx          |
|    Uses PluginSettingsKit + createPluginSummaryStore              |
+---------------------------------+---------------------------------+
                                  | /api/plugins/jisr/*
+---------------------------------v---------------------------------+
|                opensecond-plugin-connectors (ADR 0042 Phase 2e)           |
|  - Manifest, SQLite config/connections (plugin_jisr_connections)  |
|  - OpenApiRouter (/api/plugins/jisr/*) & MCP tools (jisr_*)       |
|  - JisrSqliteStore (sqlx) -> KernelEventBus -> LiveHub            |
|  - EnvOrMemorySecretStore (env var names only, zero unsafe)       |
+---------------------------------+---------------------------------+
                                  |
         +------------------------+------------------------+
         v                        v                        v
+-----------------+    +--------------------+    +------------------+
|  opensecond-connector-runtime   |    |    opensecond-connector-github     |    |  sqlx SqlitePool |
| Hybrid push+pull|    | HMAC-SHA256 webhook|    | WAL StateStore + |
| Leases & backoff|    | ETag/304 REST pull |    | EventSink tables |
+--------+--------+    +---------+----------+    +--------+---------+
         |                       |                        |
         +-----------------------+------------------------+
                                 v
                           +-----------+
                           | opensecond-connector-core |  (zero-I/O contracts)
                           +-----------+
```

Workspace dependencies pin `opensecond-connector-core`, `opensecond-connector-runtime`, and `opensecond-connector-github` to an immutable git commit revision in `Cargo.toml` and allow-list the upstream repository in `deny.toml` matching `bunyan-*`. `opensecond-plugin-connectors` implements `opensecond_connector_core::{StateStore, EventSink}` directly over OpenSecond's workspace `sea_orm::sqlx::SqlitePool` (`libsqlite3-sys 0.40.0` / SQLite 3.54.1) rather than pulling `opensecond-connector-sqlite`/`rusqlite`, keeping a single SQLite driver across the workspace with zero advisory ignores.

### 2. Strictly Inbound-Only & Vendor-Neutral Boundary

- `opensecond-connector-github` implements only `opensecond_connector_core::IngestConnector` with `Capabilities::read_watch()` (`read: true, watch: true, act: false`) and issues strictly read-only HTTP `GET` requests.
- `opensecond-plugin-connectors` never wires `opensecond_connector_core::ActionConnector`, exposes zero write/mutation MCP tools or HTTP proxy actions against external providers, and keeps core OpenSecond types free of provider-specific schemas.
- `before_turn_context` is opt-in (`injectTurnContext: false` by default) and strictly reads from an in-memory bounded ring of already-ingested `SignalEvent` summaries (zero disk or network I/O on the turn critical path, bounded by `min(maxContextTokens, remaining_token_budget)` and subject to [ADR 0042](0042-microkernel-plugin-architecture.md)'s `150 ms` per-plugin / `250 ms` phase timeout).

### 3. Fail-Open & Disabled-by-Default Posture

On fresh installs and in tests:

- Plugin config defaults to `enabled: false`, `backgroundPolling: false`, `injectTurnContext: false`, and an in-memory `JisrSqliteStore::open_in_memory()`.
- Registration (`OpenSecondPlugin::init`) validates plugin metadata and opens the store without making any outbound HTTP requests or spawning background polling tasks when disabled or when zero connections are configured.
- `OpenSecondPlugin::health()` reports `PluginHealthStatus::Healthy` when disabled or idle with zero connections, ensuring `GET /api/plugins` reports all 8 built-in plugins healthy out of the box.
- Explicit sync (`POST /api/plugins/jisr/sync`) and webhook ingestion (`POST /api/plugins/jisr/webhooks/github/{connection_id}`) return `503 Service Unavailable` when the plugin is disabled (after webhook signature authentication succeeds).

### 4. Storage Split & Secret Isolation

- **OpenSecond plugin storage (`PluginStoreHandle`):** Migration `0001_jisr_tables.sql` creates `plugin_jisr_connections` (`connection_id`, `connector_id`, `enabled`, `config_json`, `updated_at_secs`) and persists global plugin settings under `plugin:jisr:config`.
- **Jisr operational storage (`JisrSqliteStore` over `sqlx`):** Manages the canonical `jisr_cursors`, `jisr_dedupe`, `jisr_leases`, `jisr_health`, and `jisr_events` tables in WAL mode (`foreign_keys = ON`, `busy_timeout = 5000`). When `sqlitePath` is configured, cursor checkpoints (`ETag`, `If-Modified-Since`, `since_utc`, pagination offsets) resume seamlessly across server restarts.
- **Secret isolation:** Connection definitions store only environment variable names (`tokenEnv`, `webhookSecretEnv`). `EnvOrMemorySecretStore` resolves credentials at runtime from process environment variables or an ephemeral in-memory map (for deterministic tests without calling `unsafe` `std::env::set_var`). Raw secrets are never serialized in SQLite rows, OpenAPI payloads, logs, or SSE events.

### 5. Commit-After-Persist Event Stream & Webhook Authentication

- **`OpenSecondBridgeSink`:** Wraps `Arc<JisrSqliteStore>` as a `opensecond_connector_core::EventSink`. When a batch arrives (from polling or webhooks):
  1. `JisrSqliteStore::emit_batch` persists events durably first (`INSERT OR IGNORE`).
  2. An in-memory bounded ring cache and telemetry counters update atomically.
  3. Compact metadata notifications emit onto `KernelEventBus` (`plugin_id = "jisr"`, topic `"signal_ingested"`), bridging automatically to `LiveHub` SSE `plugin_event` frames.
  4. Only after `emit_batch` succeeds does `opensecond-connector-runtime` or `opensecond_connector_github::ingest_webhook` invoke `mark_seen` and commit `put_cursor`.
- **Scoped webhook authentication:** Management endpoints under `/api/plugins/jisr/*` enforce standard session bearer auth (`Viewer` for `GET`/`HEAD`, `SignedIn` for `POST`/`DELETE`). `POST /api/plugins/jisr/webhooks/github/{connection_id}` is exempted from OpenSecond session bearer auth in `routes/mod.rs` and authenticated directly before JSON deserialization via constant-time `X-Hub-Signature-256` HMAC-SHA256 verification (`opensecond_connector_github::verify_signature_256`). Missing secrets, unknown connection IDs, missing headers, malformed signatures, or signature mismatches all uniformly return `401 Unauthorized` without revealing whether a connection exists.
- **Remote endpoint safety:** `apiBaseUrl` validation requires `https://` for remote hosts while allowing loopback `http://` (`127.0.0.1`, `localhost`, `::1`) for local test harnesses.

### 6. HTTP Routes, MCP Tools, and Lazy Desktop UI

- **Routes (`/api/plugins/jisr/*`):**
  - `GET /status` — non-sensitive plugin config, storage mode, connector counts, and telemetry.
  - `POST /config` — update enablement, polling cadence, turn-context cap, or SQLite path.
  - `GET /connectors` — list configured connections, manifest capabilities (`act: false`), health, and cursor summaries.
  - `POST /connectors` — create or update a GitHub inbound connector target.
  - `DELETE /connectors/{connection_id}` — remove a configured connector.
  - `GET /events` — list recent canonical `SignalEvent` items (newest first, bounded `limit`).
  - `POST /sync` — trigger an on-demand bounded pull cycle (single connection or all enabled connections).
  - `POST /webhooks/github/{connection_id}` — HMAC-SHA256 verified inbound GitHub webhook receiver.
- **MCP tools (`ToolScope::Room`):** `jisr_status`, `jisr_recent`, and `jisr_sync`.
- **Desktop UI:** Lazy-loaded `JisrSettingsPanel.tsx` registered under `("jisr", "jisr-settings")`, built strictly on `PluginSettingsKit` and `createPluginSummaryStore` to keep renderer bundle size within `pnpm check:size`.

## Consequences

### Positive

- **Clean microkernel isolation:** External connector protocols, HTTP retry state, and SQLite cursor tables stay isolated inside `plugins/connectors` (`opensecond-plugin-connectors`) and `jisr-*` without modifying `AppState` fields, core migrations, or `room_tools()`.
- **Crash-safe, low-bandwidth ingestion:** Conditional `ETag`/`If-Modified-Since` requests (`304 Not Modified`), `X-RateLimit-*`/`Retry-After` deferral, lease fencing, and commit-after-persist deduplication prevent duplicate event storms and quota exhaustion.
- **Observable live updates:** Ingested external signals and manual sync completions flow uniformly into `KernelEventBus` / `LiveHub` SSE and `GET /api/plugins` health telemetry.

### Risks & Guardrails

1. **Duplicate TLS crypto providers in workspace dependency graph.**
   - *Guardrail:* `opensecond-connector-github`'s `reqwest` configuration activates `aws-lc-rs` alongside OpenSecond's `ring` provider. `JisrService` explicitly installs `rustls::crypto::ring::default_provider()` idempotently prior to constructing HTTP clients so `reqwest::Client::builder()` never panics on ambiguous providers.
2. **Webhook spoofing or enumeration.**
   - *Guardrail:* Constant-time `X-Hub-Signature-256` verification runs over raw bytes before JSON parsing, and unknown connections, unconfigured webhook secrets, and mismatched digests all yield an identical `401 Unauthorized`.
3. **Hot-path latency & Desktop bundle budget.**
   - *Guardrail:* `before_turn_context` never performs I/O and returns immediately when disabled; `JisrSettingsPanel.tsx` is code-split via `React.lazy()` and shares `PluginSettingsKit` + `createPluginSummaryStore`.
