# 0048. Local-First Client Mirror, Cursor Delta Sync, and 5G Transport Architecture

- Status: Proposed
- Date: 2026-12-24
- Builds on: [ADR 0002](0002-rust-server.md) (axum, SeaORM on SQLite, opaque device tokens),
  [ADR 0007](0007-connectivity.md) (direct routes first, relay fallback, account sign-in),
  [ADR 0008](0008-end-to-end-encryption.md) (sealed Noise sessions over relay),
  [ADR 0010](0010-chat-files-history-and-health.md) (chat files, history pagination, server health),
  [ADR 0015](0015-tasks-projects-and-plan.md) (one transaction per change, rules in core),
  [ADR 0016](0016-memory-and-recall.md) and [ADR 0034](0034-memory-for-shipping.md) (memory, FTS5
  and sidecar vector recall), [ADR 0038](0038-conversation-tree-and-hut-execution.md) (conversation
  tree), [ADR 0040](0040-electron-desktop-and-design-system.md) (Electron desktop),
  [ADR 0042](0042-microkernel-plugin-architecture.md) (microkernel and zero-I/O core boundaries),
  [ADR 0045](0045-spaces-scopes-agents-and-turns.md) (Spaces, Scopes, Agents, static prefix,
  Channels), [ADR 0046](0046-connections-architecture.md) (Connections), and
  [ADR 0047](0047-compute-routing-and-space-scoped-agents.md) (compute routing, Agent Brains,
  Space isolation)
- Landed prerequisites on `main`: buffered SSE `v=5` delivery (PR #499), `AppState` eight
  sub-kernel decomposition (PR #500), and Group Info / Agent Info / cross-Space Guest isolation
  (`ReadableScope`, canonical `AgentMode`, `share_past_messages`, `group_brief`, `lead_agent_id`,
  PRs #505–#506)
- Supersedes in part:
  - ADR 0007, unconditional 500 ms direct-LAN head-start on cellular and HTTP/1.1-only WebSocket
    relay framing (replaced by cellular-aware immediate relay dialing, 1.5 s foreground liveness
    probing with OS network-change reset, and Phase 3 HTTP/3 QUIC / WebTransport with connection
    migration)
  - ADR 0008, Noise XX-only handshake waiting on `Accept` before application traffic (Phase 1
    enables existing 8,192-byte `EARLY_DATA` piggybacking; Phase 3 adds `Noise_IK` 0-RTT session
    resumption for pinned devices with strict idempotent-read replay protection)
  - ADR 0010, monolithic `GET /api/state` as the primary client sync path (superseded by monotonic
    `sync_seq` delta sync via `GET /api/sync?since=&rooms=&limit=`, live SSE `v=5` typed entity
    events, and a local-first SQLite mirror; `/api/state` and `/api/history` remain intact for
    backward compatibility)

Words used here. A **Local-First Mirror** is a normalized, persistent client-side SQLite database
that backs every screen render and survives restarts. A **Server Partition (`server_id`)** is the
canonical tenant key derived from a paired server's pinned machine identity (or normalized URL
plus storage slot before pinning), isolating every row and cached media file per server. A **Sync
Cursor (`sync_seq`)** is a strictly monotonic integer sequence assigned inside the same server
SQLite transaction as each domain mutation. A **Change Log (`sync_changes`)** is the bounded,
append-only server table recording `(seq, entity_kind, entity_id, room_id, space_id, op, updated_at)`.
A **Delta Envelope** is the single 1-RTT response returned by `GET /api/sync`. A **Reset Fallback
(`reset: true`)** signals that a client cursor fell outside the server's retention floor or ahead
of its sequence (for example after restore or primary handover), triggering a transactional mirror
refresh while preserving local drafts and pending outbox items. An **Outbox** is the durable client
queue for optimistic writes waiting on server confirmation. A **Draft** is a persisted per-room
composer record holding text, quote references, and staged attachment references. **Early Data
(`EARLY_DATA`)** is the encrypted first-flight payload frame sent immediately after Noise msg3 (or
in flight 1 under `Noise_IK`). **Readable Scope (`ReadableScope`)** is the pure fail-closed
visibility predicate governing host-Space versus cross-Space Guest access (PR #505).

## Context

Live measurements were collected on a regional 5G cellular path through the EU-Central relay
(`eu-central-relay.opensecond.ai`) to a personal home server running production-scale SQLite
databases: `opensecond.db` at **472 MB** (WAL, `synchronous=NORMAL`, `mmap_size=256 MB`, 288,517
`docs`/`docs_fts` rows, 103,864 `messages`, 6,447 `rooms`, 6,404 `thread_work` rows) and sidecar
`vecs.db` at **477 MB** (`mmap_size=512 MB`).

| Probe (regional 5G / home uplink) | Measured Latency |
| --- | --- |
| EU-Central relay (`eu-central-relay.opensecond.ai`, warm) | **75 ms** |
| EU-Central relay (cold TLS) | 208 ms |
| US-East relay (`relay.opensecond.ai`, warm / cold) | 170 / 482 ms |
| Regional comparison (`eu-south-1` / `eu-central-1` / `me-central-1` TCP) | 111 / 125 / 171 ms |
| End-to-end 1 RTT over sealed relay on 5G (`RTT_e2e`) | **~160–185 ms** |
| `GET /api/state` 200 (server time) | p50 **156 ms** · p95 260 ms · max 386 ms |
| `GET /api/state` 304 (server time, `n=41`) | **18/41 (44%) slow: 126–233 ms** |
| `GET /api/threads/{id}` (server time) | p50 **151 ms** · max 154 ms |
| `POST /api/talk` (server time) | p50 36 ms · p95 57 ms |

The headline finding is clear: **relay geography is not the bottleneck.** EU-Central is already
faster than nearer cloud regions because subsea routing transits Europe. Instead, **five structural
bottlenecks** dominate user-perceived latency on 5G:

### 1. Cellular Zombie WebSockets (30–45 s stalls)

`SealedSessionClient` (`packages/connect/src/relay/transport.ts`) sends a sealed ping every
`25_000 ms` but ignores `pong` responses and has neither a pong timeout nor a foreground liveness
probe. When iOS suspends the app or a 5G cell handoff silently drops TCP, resumed requests stall
until client abort (`30 s` for `/api/state`, `45 s` `idleMs` for SSE). Because
`apps/mobile/src/connect/mobileTransport.ts` skips `reportRelayFailure()` whenever
`init.signal?.aborted` is true, timeout aborts leave the dead socket marked connected.
`mobileTransport.networkChanged()` is also unwired from OS network-change events.

### 2. Multi-RTT Cold-Start Waterfall (~1.8–2.8 s on 5G)

Every cold launch pays unnecessary sequential waits and round trips:

- `RACE_TIMINGS.DIRECT_HEAD_START_MS = 500` (`packages/connect/src/routes/race.ts`) delays relay
  dialing for 500 ms while blackholed RFC 1918 / CGNAT private LAN literals hang on cellular.
  Because `finish()` aborts direct probes before `PROBE_TIMEOUT_MS = 2_500`,
  `packages/connect/src/routes/manager.ts` never holds them down, repeating the stall on every
  reconnect.
- The saved relay HTTPS URL is inserted as a `"public"` direct route in `mobileTransport.ts`,
  producing a wasted `GET /api/connect/probe` → `404` against the relay.
- `apps/mobile/App.tsx` and `apps/mobile/src/services.ts` invoke `refreshConnectRoutes()` on every
  foreground transition, calling unimplemented `GET /api/connect` (23 wasted `404`s in 50 min).
- Both server (`crates/opensecond-sealed/src/device.rs`, `EARLY_DATA = 8192`) and client
  (`packages/connect/src/sealed/device.ts`, `EARLY_DATA_MAX = 8192`) implement early-data
  piggybacking after Noise msg3, yet `SealedSessionClient.openSingleAttempt()` blocks on
  `await link.acceptPromise` before returning (`+1 RTT_e2e`).
- `AuthSession.access` (`apps/mobile/src/api/auth.ts`) is memory-only, serializing every cold start
  behind `POST /api/auth/refresh` plus a blocking `SecureStore` write (`+1 RTT_e2e`).
- Keychain loading and synchronous parsing of the up-to-4 MB `opensecond-state.json` blob execute
  serially on the JS thread.

### 3. Monolithic `/api/state` Refetch Storms, RAM-Only Metadata & Ephemeral Drafts

- `GET /api/state?room=&slim=1` (`crates/opensecond-server/src/services/state.rs`) bundles ~70
  fields (60 messages alongside `rooms[]`, `issues[]`, `taskThreads[200]`, `executions[]`,
  `sessions[]`, `projects`, `goals`, `todos`, `areas`, `report`, `did[40]`, `accounts`, `usage`,
  `health`, `browser`, `chrome`, and `cloudVms`). There is no lightweight chat delta endpoint wired
  on mobile; `chatStore.catchUp(room)` (`apps/mobile/src/state/chat.ts`) is dead code never called
  outside tests despite `GET /api/history?room=&after=` (`crates/opensecond-server/src/routes/history.rs`)
  already existing on the server.
- Live traces show each room switch firing **2–3× full `GET /api/state`** (132–238 ms each) plus
  `GET /api/live` and `POST /api/seen` (whose write invalidates the cache and triggers rebuild #3).
  Sending a single message triggered **4× `GET /api/state`** within 4 seconds.
- `ChatScreen.tsx` (`apps/mobile/src/features/chat/ChatScreen.tsx`) eagerly mounts `usePicker(room)`,
  fanning out 5 requests (`providers`, `providers/preferences`, `pools`, `agents/{id}/brain`,
  `compute/policies`) for a hidden menu label. Older mobile builds also still hit the retired
  picker route.
- `HomeScreen` opens no SSE stream, polling `GET /api/state` every `3 s`
  (`apps/mobile/src/state/statePolling.ts`).
- Only 1 of 8 cached room ETags is restored on boot (`apps/mobile/src/services.ts`), and all 8
  rooms are marked stale (`apps/mobile/src/state/stateSnapshot.ts`).
- Rich domain metadata — Agent Info, Group Info rosters, canonical thread details, facts, notes,
  approvals, connections, machines, providers, pools, and message traces — lives only in volatile
  RAM. Per-room composer drafts (text, quotes, staged attachment references) are ephemeral and lost
  across restarts or room switches.

### 4. Server `StateVersioner` Thrashing & SQLite Hot-Paths

- `routes/state.rs` computes `ETag::of(&body)`. When `StateStamp` misses, the server runs the full
  `StateService::build()` plus JSON encode before returning `304`, causing 44% of live `304`s to
  take 126–233 ms.
- Spurious stamp invalidators trigger unnecessary misses: `RunnerService::heard`
  (`crates/opensecond-server/src/services/runners/mod.rs`) calls `bump_global()` when only
  non-rendered `look.at` changes (every 20 s); `MachineStore::take` writes telemetry rows
  (`machine_latest`/`machine_point`) to `opensecond.db` every 20 s, bumping SQLite
  `PRAGMA data_version`; `ThreadService::poll` (`crates/opensecond-server/src/services/threads.rs`)
  bumps global unconditionally every 30 s; `AuthService::mark_seen` writes `devices.seen_at` every
  61 s despite 10-minute rounding in state; `KeyFile::text()`
  (`crates/opensecond-server/src/services/push/keys.rs`) fails to cache missing-file `Err` results;
  `store_if_unchanged` (`crates/opensecond-server/src/services/state_version.rs`) discards completed
  builds whenever any unrelated write lands mid-build.
- `StateService::build()` fans 43+ concurrent futures into one shared read+write pool
  (`MAX_CONNECTIONS = 8` in `crates/opensecond-db/src/lib.rs`). Inside `SnapshotStore::read`
  (`crates/opensecond-db/src/snapshot.rs`), a `2N` sequential N+1 loop queries `last_said` and
  `count_unread` per top-level room.
- `CanonicalThreadService::detail` (`crates/opensecond-server/src/services/canonical_threads.rs`,
  p50 `151 ms`) runs ~25–35+ strictly sequential queries (no `tokio::join!`), loading all 6,404
  tasks since Unix epoch and all 6,447 rooms without pagination or an `ETag`.
- `RecallStore` (`crates/opensecond-db/src/recall.rs`) uses `.starts_with()`, producing
  case-insensitive SQLite `LIKE` full scans across 288,517 `docs` rows while holding the single
  `BEGIN IMMEDIATE` write lock (214 slow-scan warnings in recent logs).
- `opensecond.db` (472 MB) exceeds its `256 MB` `mmap_size`, causing page-fault churn. HTTP
  compression supports gzip only above 16 KiB with no `zstd` and no pre-compressed cache.

### 5. Blocking Pre-Turn Hooks, Synchronous `/compact`, SSE Token Waste & UI Bottlenecks

- `apps/mobile/src/api/endpoints/chat.ts` awaits `liteToken()` synchronously before
  `POST /api/talk` (`+150–500 ms` on token expiry) even though background token sync already runs
  periodically.
- Server PR #499 added buffered SSE `v=5` (`?delivery=buffered`: 4 s typing heartbeats, 500 ms step
  debounce, single `chat_message` + `turn_end`), yet mobile (`apps/mobile/src/api/live.ts`) still
  opens `v=4` (30 ms token chunks, ~33 Hz) while PR #498's `WorkingGroup` hides `liveText` until
  `turn_end` — paying full bandwidth and JS render cost for hidden tokens.
- Shadow `CompactPlugin::before_turn_compact` (`plugins/compact/src/store.rs`) blocks turns
  sequentially with unindexed queries under a 150 ms timeout (228 `before_turn_context` and 11
  `before_turn_compact` timeouts in recent logs). `scopes.snapshot()` runs up to 3× per turn.
- The runner triggers synchronous on-return `/compact` after 6–12 min idle at 241K–268K tokens,
  stalling an incoming user turn for **10–30 s**.
- `RunnerAssistant::finish_live_answer_with_usage` runs an extra synchronous session RPC plus 5
  sequential SQLite artifact writes before emitting `chat_message`.
- `apps/mobile/src/features/chat/MessageList.tsx` uses untuned `FlatList` (`windowSize={21}`),
  passing inline closures that defeat `memo(UserBubble)` / `memo(AssistantBubble)`.
  `Bubbles.tsx` and `apps/mobile/src/ui/Markdown.tsx` parse Markdown twice per message.
  `apps/mobile/src/features/files/ServerImage.tsx` passes raw relay URLs to React Native `<Image>`,
  bypassing `mobileTransport`'s sealed tunnel and downloading full-resolution originals.

### Why a Local-First Mirror Is Simpler Than Ad-Hoc Caching

Patching individual endpoints with ad-hoc query invalidations, extra JSON files, and screen-local
caches multiplies coherence bugs: every mutation has to guess which keys to invalidate, partial
snapshots disagree on unread counts and group rosters, drafts still vanish, and cold boot still
parses one monolithic blob on the JS thread. A single normalized SQLite mirror driven by one
monotonic `sync_seq` cursor and one Sync Engine replaces dozens of special-case invalidation paths
with one deterministic state machine shared across Mobile and Desktop.

## Decision

We adopt a **3-phase architecture** moving OpenSecond from request-driven monolithic state polling
to a **Local-First Client Mirror** fed by a **cursor-based delta sync protocol** over a
**resilient, low-RTT sealed transport**.

```
+------------------------------------------------------------------------------+
| Client Apps (Mobile: expo-sqlite / Desktop: Electron SQLite)                 |
|   Screens render strictly from reactive projections over the local mirror    |
|   (0 ms cached room switch, instant Agent/Group Info, durable Drafts/Outbox) |
+--------------------------------------+---------------------------------------+
                                       |
+--------------------------------------v---------------------------------------+
| Client Sync Engine (single owner)                                            |
|   Bootstrap (since=0) | Delta catch-up (?since=) | SSE v5 patch + gap check  |
|   Optimistic writes -> Outbox FIFO | Idle prefetch (Agents, Groups, top 5)   |
+--------------------------------------+---------------------------------------+
                                       |
+--------------------------------------v---------------------------------------+
| Sealed Relay Transport (packages/connect, opensecond-sealed, opensecond-relay)|
|   Phase 1: 1.5 s ping/pong probe, NetInfo reset, parallel dial, EARLY_DATA   |
|   Phase 3: HTTP/3 QUIC / WebTransport + Noise_IK 0-RTT + native Nitro crypto |
+--------------------------------------+---------------------------------------+
                                       |
+--------------------------------------v---------------------------------------+
| Server Microkernel (ADR 0042 + 8 sub-kernels)                                |
|   opensecond-server  routes/sync.rs, routes/live.rs, /uploads?w=, SyncService|
|                      inside ChatKernel (zero new AppState::Inner fields)     |
|   opensecond-api     SyncQuery, SyncResponse, SyncTombstone, SSE v5 DTOs     |
|   opensecond-db      sync_changes + sync_metadata, split RW pools, 1G mmap   |
|   opensecond-core    Pure sync cursor/plan/retention/gap/LRU/scope policy    |
+------------------------------------------------------------------------------+
```

| Phase | Scope | Primary Goal |
| --- | --- | --- |
| **Phase 1** | Transport quick wins, server hot paths, SSE `v=5`, persisted drafts | Eliminate 30–45 s hangs, cut cold start to ~700–950 ms, `< 2 ms` `304`s, zero lost drafts |
| **Phase 2** | Local-first SQLite mirror, `sync_changes` + `GET /api/sync`, global Home SSE, thumbnails | 0 ms warm/prefetched switches, instant Agent/Group Info, 500–700 ms cold fresh, no 3 s polling |
| **Phase 3** | HTTP/3 QUIC / WebTransport, `Noise_IK` 0-RTT, Nitro native crypto/Zstd, `FlashList` | ~220–350 ms cold fresh, 0 ms cell-handoff migration, 60–120 fps chat rendering |

---

## Phase 1 Contract: Transport, Server Hot Paths & Persisted Drafts

Phase 1 delivers ~70% of perceived snappiness with minimal surface area and zero breaking wire
changes. Every invariant below must hold before Phase 2 cutover:

1. **Foreground liveness probe & NetInfo reset (`packages/connect`, `apps/mobile`).**
   - `SealedSessionClient` tracks `pong` timestamps and fires a sealed liveness probe immediately
     on foreground resume with a **1.5 s pong timeout** (plus periodic heartbeat timeout when
     active). On timeout, it tears down and reconnects the relay WebSocket instead of waiting 30–45 s.
   - Timeout aborts in `apps/mobile/src/connect/mobileTransport.ts` count toward
     `reportRelayFailure()` so dead sockets are never left marked healthy.
   - OS network-interface transitions (NetInfo Wi-Fi ↔ cellular, cell handoff) and `AppState`
     `active` transitions invoke `mobileTransport.networkChanged()`.

2. **Cellular-aware relay dialing & dead-route removal.**
   - On cellular links, bypass `RACE_TIMINGS.DIRECT_HEAD_START_MS = 500` and dial the relay at
     `t = 0`. On Wi-Fi, either race relay in parallel or record aborted direct probes cleanly so
     unreachable private LAN addresses enter hold-down in `packages/connect/src/routes/manager.ts`.
   - Never classify the relay HTTPS URL (`https://<relay-host>`) as a `"public"` direct route; skip
     `/api/connect/probe` against relay hosts.
   - Remove the unimplemented `GET /api/connect` resume call from `apps/mobile/App.tsx` and
     `apps/mobile/src/services.ts`.

3. **`EARLY_DATA` piggybacking & persisted access token (`-2 RTT_e2e` on cold boot).**
   - Unblock `SealedSessionClient.openSingleAttempt()` so the first idempotent boot request rides
     inside the existing 8,192-byte `EARLY_DATA` frame immediately after Noise msg3 rather than
     waiting on `await link.acceptPromise` (`-1 RTT_e2e`).
   - Persist `AuthSession.access` and its expiry timestamp in OS Keychain (`expo-secure-store`)
     alongside the rotated refresh token while keeping single-flight refresh rotation intact
     (`-1 RTT_e2e` on cold boot while unexpired).
   - Run Keychain hydration and local snapshot read concurrently (`Promise.all`) rather than
     serially.

4. **Mobile SSE `v=5`, non-blocking send & refetch hygiene.**
   - Switch `apps/mobile/src/api/live.ts` from `v=4` to `v=5` (`?delivery=buffered`: 4 s typing
     heartbeats, 500 ms step debounce, single committed `chat_message` + `turn_end`), eliminating
     the ~33 Hz hidden-token churn.
   - Remove synchronous `await liteToken()` from `POST /api/talk` in
     `apps/mobile/src/api/endpoints/chat.ts`; rely on background refresh and reactive `401` retry.
   - Make `useSeen` (`apps/mobile/src/features/chat/useSeen.ts`) optimistic without invalidating
     `/api/state`. Stop refetching `/api/state` on SSE `chat_message` / `turn_end` when the frame
     already carries the committed message.
   - Lazy-mount `usePicker(room)` in `ChatScreen.tsx` only when the user opens the picker UI.
   - Restore all 8 cached room ETags on startup instead of only 1.
   - Wrap `MessageList.tsx` row handlers in `useCallback` so `memo(UserBubble)` and
     `memo(AssistantBubble)` stay intact across ticks.

5. **Semantic `StateVersioner` & SQLite read/write tuning.**
   - `RunnerService::heard` skips `bump_global()` when only non-rendered `look.at` updates.
   - `ThreadService::poll` bumps the version epoch only when thread fields actually change.
   - Decouple high-frequency `machine_latest` / `machine_point` telemetry writes from `StateStamp`
     invalidation (via a dedicated telemetry counter or separate DB file so `PRAGMA data_version`
     on `opensecond.db` does not churn every 20 s).
   - Throttle `AuthService::mark_seen` writes to align with the 10-minute display rounding bucket.
   - Cache missing-file `Err` outcomes in `KeyFile::text()` with bounded TTL so disk misses do not
     repeat per request.
   - Avoid discarding freshly built responses in `StateVersioner::store_if_unchanged` when
     unrelated mutations occurred mid-build.
   - Replace `.starts_with()` (`LIKE`) in `crates/opensecond-db/src/recall.rs` (`put`,
     `forget_transcript`) with B-tree range predicates (`>= prefix AND < upper_bound`) so queries
     use `docs_source_reference` instead of scanning 288,517 rows under `BEGIN IMMEDIATE`.
   - Split SQLite pools in `crates/opensecond-db/src/lib.rs`: a dedicated read-only WAL pool
     (`read_only(true)`, 16–32 connections) and a serialized writer pool (`max_connections = 1`).
   - Raise `opensecond.db` `PRAGMA mmap_size` to `1073741824` (1 GiB, exceeding the 472 MB file).
   - Move Shadow `CompactPlugin::before_turn_compact` off the synchronous turn path; evaluate
     `scopes.snapshot()` once per turn and pass it down.
   - Enable `zstd` (preferred) alongside `gzip` HTTP compression with a **1 KiB** threshold and
     pre-compressed response caching on hot `GET /api/state` and `GET /api/sync` bodies.

6. **Proactive idle `/compact` & non-blocking turn finish.**
   - Schedule `/compact` proactively during idle windows before prompt-cache expiry instead of
     running synchronous on-return `/compact` (10–30 s pause) when the user sends a queued turn.
   - Emit `chat_message` on SSE immediately once the final assistant text is committed; execute
     post-turn usage RPC and secondary artifact bookkeeping asynchronously.

7. **Persisted per-room drafts invariants.**
   - Every room draft stores `text`, `quotes_json` (multi-quote references), `attachments_json`
     (pending staged attachment refs), and `updated_at`, keyed by `(server_id, room_id)`.
   - Writes debounce at `<= 200 ms` during typing and flush immediately on room blur, navigation,
     or app backgrounding.
   - Drafts survive room switches and cold restarts. A draft is cleared atomically **only** on
     server send ACK or atomic handoff into `outbox`, and is wiped cleanly on server switch or
     sign-out. Draft content is never transmitted until explicit user send.

---

## Phase 2 Contract: Local-First SQLite Mirror & Cursor Delta Sync Engine

Phase 2 replaces the monolithic JSON snapshot and 3 s polling with a normalized SQLite mirror
shared conceptually across Mobile (`expo-sqlite`) and Desktop (Electron main-process SQLite,
replacing per-file JSON snapshots in `apps/desktop/src/state/offlineCache.ts`), synced via a
monotonic server change log.

### 4.1 Client SQLite Schema (`expo-sqlite` on Mobile; compatible with Desktop)

Both clients run the same logical DDL and migration runner under:

```sql
PRAGMA journal_mode = WAL;
PRAGMA synchronous = NORMAL;
PRAGMA foreign_keys = ON;
```

Mobile opens `expo-sqlite` with a synchronous read helper at startup so the first frame hydrates
cached state in **15–30 ms**. Every table is strictly partitioned by `server_id TEXT NOT NULL` as
its leading primary-key and index column. `server_id` is derived from the pinned machine identity
key (falling back to normalized server URL + slot prefix from `apps/mobile/src/api/server.ts` when
unpinned). Switching/removing a server or signing out runs one atomic transaction deleting every row
for that `server_id` and removing its media cache directory.

```sql
-- 1. Cursor & mirror metadata per paired server
CREATE TABLE sync_meta (
  server_id           TEXT PRIMARY KEY,
  last_seq            INTEGER NOT NULL DEFAULT 0,
  bootstrap_at        TEXT,
  schema_version      INTEGER NOT NULL,
  server_schema_epoch TEXT,
  etag                TEXT,
  updated_at          TEXT NOT NULL
);

-- 2. Spaces
CREATE TABLE spaces (
  server_id   TEXT NOT NULL,
  id          INTEGER NOT NULL,
  name        TEXT NOT NULL,
  kind        TEXT NOT NULL,
  icon        TEXT,
  is_personal INTEGER NOT NULL DEFAULT 0,
  sort_order  INTEGER NOT NULL DEFAULT 0,
  archived    INTEGER NOT NULL DEFAULT 0,
  data_json   TEXT NOT NULL,
  updated_at  TEXT NOT NULL,
  deleted_at  TEXT,
  PRIMARY KEY (server_id, id)
);

-- 3. Rooms (Channels, direct 1:1 DMs, bounded task threads)
CREATE TABLE rooms (
  server_id              TEXT NOT NULL,
  id                     INTEGER NOT NULL,
  space_id               INTEGER NOT NULL,
  parent_id              INTEGER,
  task_id                INTEGER,
  name                   TEXT NOT NULL,
  kind                   TEXT NOT NULL,
  visibility             TEXT NOT NULL,
  archived               INTEGER NOT NULL DEFAULT 0,
  starred                INTEGER NOT NULL DEFAULT 0,
  unread_count           INTEGER NOT NULL DEFAULT 0,
  needs_count            INTEGER NOT NULL DEFAULT 0,
  last_message_id        INTEGER,
  last_message_preview   TEXT,
  last_message_at        TEXT,
  last_mine              INTEGER NOT NULL DEFAULT 0,
  lead_agent_id          TEXT,
  group_brief            TEXT,
  group_brief_version    INTEGER NOT NULL DEFAULT 0,
  group_brief_updated_by TEXT,
  notification_mode      TEXT,
  oldest_loaded_msg_id   INTEGER,
  newest_loaded_msg_id   INTEGER,
  has_earlier            INTEGER NOT NULL DEFAULT 1,
  data_json              TEXT NOT NULL,
  updated_at             TEXT NOT NULL,
  deleted_at             TEXT,
  PRIMARY KEY (server_id, id)
);
CREATE INDEX idx_rooms_space_activity
  ON rooms (server_id, archived, space_id, last_message_at DESC);

-- 4. Agents (full Agent Info: identity, role, persona summary, brain/model, spaces, avatar)
CREATE TABLE agents (
  server_id           TEXT NOT NULL,
  id                  TEXT NOT NULL,
  name                TEXT NOT NULL,
  role                TEXT,
  persona_summary     TEXT,
  instructions        TEXT,
  avatar              TEXT,
  home_space_id       INTEGER NOT NULL,
  principal_kind      TEXT NOT NULL,
  active              INTEGER NOT NULL DEFAULT 1,
  availability_status TEXT NOT NULL DEFAULT 'available',
  dm_room_id          INTEGER,
  brain_model         TEXT,
  brain_provider      TEXT,
  brain_json          TEXT,
  spaces_json         TEXT NOT NULL DEFAULT '[]',
  notification_mode   TEXT,
  monthly_limit_cents INTEGER,
  budget_spent_cents  INTEGER NOT NULL DEFAULT 0,
  data_json           TEXT NOT NULL,
  etag                TEXT,
  updated_at          TEXT NOT NULL,
  deleted_at          TEXT,
  PRIMARY KEY (server_id, id)
);
CREATE INDEX idx_agents_space
  ON agents (server_id, home_space_id, active);

-- 5. Group Info roster (per-room membership, mode, guest isolation metadata)
CREATE TABLE room_members (
  server_id                 TEXT NOT NULL,
  room_id                   INTEGER NOT NULL,
  agent_id                  TEXT NOT NULL,
  mode                      TEXT NOT NULL CHECK (mode IN ('active', 'listen', 'mention')),
  is_lead                   INTEGER NOT NULL DEFAULT 0,
  is_guest                  INTEGER NOT NULL DEFAULT 0,
  share_past_messages       INTEGER NOT NULL DEFAULT 1,
  history_cutoff_message_id INTEGER,
  joined_at                 TEXT NOT NULL,
  availability_status       TEXT NOT NULL DEFAULT 'available',
  data_json                 TEXT NOT NULL,
  updated_at                TEXT NOT NULL,
  PRIMARY KEY (server_id, room_id, agent_id)
);
CREATE INDEX idx_room_members_agent
  ON room_members (server_id, agent_id);

-- 6. Messages (append/upsert & contiguous range pagination)
CREATE TABLE messages (
  server_id         TEXT NOT NULL,
  room_id           INTEGER NOT NULL,
  id                INTEGER NOT NULL,
  client_id         TEXT,
  sender_kind       TEXT NOT NULL,
  sender_id         TEXT,
  agent_id          TEXT,
  author_name       TEXT,
  body_text         TEXT NOT NULL DEFAULT '',
  blocks_json       TEXT NOT NULL DEFAULT '[]',
  reply_to_id       INTEGER,
  is_guest_authored INTEGER NOT NULL DEFAULT 0,
  created_at        TEXT NOT NULL,
  updated_at        TEXT NOT NULL,
  deleted_at        TEXT,
  PRIMARY KEY (server_id, room_id, id)
);
CREATE INDEX idx_messages_room_page
  ON messages (server_id, room_id, id DESC);
CREATE UNIQUE INDEX idx_messages_client_id
  ON messages (server_id, client_id)
  WHERE client_id IS NOT NULL;

-- 7. Canonical threads (list summary + cached detail JSON + ETag)
CREATE TABLE threads (
  server_id         TEXT NOT NULL,
  id                INTEGER NOT NULL,
  room_id           INTEGER,
  space_id          INTEGER,
  parent_room_id    INTEGER,
  task_id           INTEGER,
  title             TEXT NOT NULL,
  status            TEXT NOT NULL,
  phase             TEXT,
  urgency_tier      TEXT,
  assignee_agent_id TEXT,
  needs_you         INTEGER NOT NULL DEFAULT 0,
  summary_json      TEXT NOT NULL,
  detail_json       TEXT,
  etag              TEXT,
  detail_fetched_at TEXT,
  updated_at        TEXT NOT NULL,
  deleted_at        TEXT,
  PRIMARY KEY (server_id, id)
);
CREATE INDEX idx_threads_needs_updated
  ON threads (server_id, needs_you DESC, updated_at DESC);

-- 8. Generic cached domain slices (facts, notes, approvals, connections, machines,
--    providers, pools, room_notifications, message_traces, pinned_messages, room_context)
CREATE TABLE entities_cache (
  server_id    TEXT NOT NULL,
  kind         TEXT NOT NULL,
  entity_key   TEXT NOT NULL,
  room_id      INTEGER,
  payload_json TEXT NOT NULL,
  etag         TEXT,
  sync_seq     INTEGER NOT NULL DEFAULT 0,
  updated_at   TEXT NOT NULL,
  expires_at   TEXT,
  PRIMARY KEY (server_id, kind, entity_key)
);
CREATE INDEX idx_entities_cache_room
  ON entities_cache (server_id, room_id, kind);

-- 9. Persisted per-room composer drafts
CREATE TABLE drafts (
  server_id        TEXT NOT NULL,
  room_id          INTEGER NOT NULL,
  text             TEXT NOT NULL DEFAULT '',
  quotes_json      TEXT NOT NULL DEFAULT '[]',
  attachments_json TEXT NOT NULL DEFAULT '[]',
  updated_at       TEXT NOT NULL,
  PRIMARY KEY (server_id, room_id)
);

-- 10. Optimistic offline outbox (messages, seen markers, settings, captures)
CREATE TABLE outbox (
  server_id     TEXT NOT NULL,
  client_id     TEXT NOT NULL,
  kind          TEXT NOT NULL,
  room_id       INTEGER,
  target_id     TEXT,
  payload_json  TEXT NOT NULL,
  status        TEXT NOT NULL CHECK (status IN ('pending', 'sending', 'failed')),
  attempts      INTEGER NOT NULL DEFAULT 0,
  next_retry_at TEXT,
  last_error    TEXT,
  created_at    TEXT NOT NULL,
  updated_at    TEXT NOT NULL,
  PRIMARY KEY (server_id, client_id)
);
CREATE INDEX idx_outbox_pending
  ON outbox (server_id, status, next_retry_at ASC, created_at ASC);

-- 11. Resized media thumbnail cache with LRU eviction byte budget
CREATE TABLE media_cache (
  server_id        TEXT NOT NULL,
  media_key        TEXT NOT NULL,
  local_path       TEXT NOT NULL,
  mime_type        TEXT NOT NULL,
  width            INTEGER,
  height           INTEGER,
  byte_size        INTEGER NOT NULL,
  etag             TEXT,
  last_accessed_at TEXT NOT NULL,
  created_at       TEXT NOT NULL,
  PRIMARY KEY (server_id, media_key)
);
CREATE INDEX idx_media_cache_lru
  ON media_cache (server_id, last_accessed_at ASC);
```

Pagination invariant for `messages`: each room tracks `[oldest_loaded_msg_id, newest_loaded_msg_id]`
and `has_earlier`. Scrolling up (`GET /api/history?room=<id>&before=<oldest_loaded_msg_id>`)
extends the contiguous lower bound. Delta sync appends messages with `id > newest_loaded_msg_id`;
if a single delta page would skip older unseen messages in a busy room, the room marks a gap flag
or drains via `hasMore` so timeline gaps never render silently.

Media caching invariant: `ServerImage` routes all authenticated downloads through
`mobileTransport` (so sealed relay sessions work identically to API calls), requests server-resized
WebP thumbnails (`GET /uploads/{path}?w=400&fmt=webp`, 20–60 KB vs multi-MB originals), caps upload
quality on mobile, and evicts entries strictly by `last_accessed_at ASC` when total bytes per
`server_id` exceed the budget (**150 MB** default on Mobile, **500 MB** on Desktop).

### 4.2 Server Delta Sync Protocol

#### Monotonic Change Log (`crates/opensecond-db`)

An additive SeaORM migration introduces two server tables:

```sql
CREATE TABLE sync_changes (
  seq         INTEGER PRIMARY KEY AUTOINCREMENT,
  entity_kind TEXT NOT NULL,   -- space | room | agent | room_member | message | thread | approval | entity_cache
  entity_id   TEXT NOT NULL,
  room_id     INTEGER,
  space_id    INTEGER,
  op          TEXT NOT NULL CHECK (op IN ('upsert', 'delete')),
  updated_at  TEXT NOT NULL
);
CREATE INDEX idx_sync_changes_room_seq ON sync_changes (room_id, seq);
CREATE INDEX idx_sync_changes_entity   ON sync_changes (entity_kind, entity_id);

CREATE TABLE sync_metadata (
  id                  INTEGER PRIMARY KEY CHECK (id = 1),
  min_retained_seq    INTEGER NOT NULL DEFAULT 0,
  server_schema_epoch TEXT NOT NULL,
  updated_at          TEXT NOT NULL
);
```

Invariants:
- **Transactional recording:** Every mutation to spaces, rooms, agents, room rosters, messages,
  threads, approvals, or cached entities calls `SyncChangeStore::record_in_tx(tx, ...)` inside the
  **same SQLite transaction** as the domain row update. No committed mutation may be invisible to
  `sync_changes`.
- **Bounded retention & `reset: true` fallback:** A periodic pruner retains the latest
  **50,000 rows or 14 days** (whichever keeps more safety margin, bounded by a hard row cap) and
  advances `sync_metadata.min_retained_seq` monotonically. When a client asks for `since` where
  `0 < since < min_retained_seq` or `since > current_max_seq` (for example after database restore
  or primary handover), the server returns `reset: true` with a fresh bootstrap snapshot and the
  current `seq`.

#### Delta Endpoint: `GET /api/sync?since=<seq>&rooms=<csv>&limit=<n>`

Declared with `#[utoipa::path]` in `crates/opensecond-server/src/routes/sync.rs` and generated into
`@opensecond/api-types`.

- `since`: last applied `sync_seq` (`0` requests bootstrap snapshot).
- `rooms`: optional comma-separated list of prioritized room IDs for `messagesByRoom` hydration
  (capped server-side by pure policy in `opensecond-core`).
- `limit`: optional change-page cap (default `250`, hard max `1000`).
- Response headers: weak `ETag` (`W/"sync-<seq>-<rooms_hash>"`) honoring `If-None-Match` with a
  **< 2 ms** `304 Not Modified`, `Cache-Control: private, no-cache`, and `zstd` / `gzip`
  compression at `>= 1 KiB`.
- Execution: parallel `tokio::join!` queries over the split read-only SQLite pool; eliminates the
  `2N` N+1 loop in `SnapshotStore::read` with grouped room-summary SQL; paired with refactored
  targeted queries + `ETag` on `GET /api/threads/{id}` (`CanonicalThreadService::detail`,
  `151 ms → ~12 ms`).

Example 1-RTT delta envelope:

```json
{
  "seq": 48219,
  "reset": false,
  "hasMore": false,
  "serverTime": "2026-12-24T11:30:00.124Z",
  "spaces": [],
  "rooms": [],
  "agents": [],
  "roomMembers": [],
  "messagesByRoom": {
    "14": [
      { "id": 91820, "room": 14, "clientId": "0194b...", "senderKind": "assistant", "text": "..." }
    ]
  },
  "threads": [],
  "approvals": [],
  "tombstones": [
    { "entityKind": "room_member", "entityId": "14:researcher", "roomId": 14, "seq": 48218 }
  ]
}
```

#### Live SSE `v=5` Monotonic `seq` & Global Home Stream

Every entity event frame on SSE `v=5` carries an SSE `id: <seq>` line and a JSON `seq` field so
clients can apply patches idempotently, detect missed sequences, and resume with `Last-Event-ID`.

| SSE `event:` name | Payload Scope | Existing / New |
| --- | --- | --- |
| `chat_message` | Committed message (with `seq`, optional `clientId`, `isGuestAuthored`) | Extended |
| `agent_updated` | Agent Info metadata, availability, Brain summary, or delete tombstone | New |
| `room_updated` | Room preview, unread count, `group_brief`, `lead_agent_id`, archive state | New |
| `group_info_updated` | Roster mutation (`mode`, `isLead`, `isGuest`, `sharePastMessages`, removal) | New |
| `thread_updated` | Canonical thread summary, `phase`, `urgencyTier`, status, or removal | New |
| `approval_updated` | Approval created, answered, expired, or withdrawn | New |
| `space_updated` | Space created, renamed, reordered, archived, or removed | New |
| `typing`, `step`, `plan`, `subagent`, `turn_end`, `queue`, `room_notifications`, `room_context`, `task_live` | Ephemeral live turn progress (buffered 4 s typing heartbeats, 500 ms step debounce) | Retained |

A lightweight **Global Home SSE stream** (`GET /api/live?v=5&scope=home`, supporting
`Last-Event-ID` / `?since=<seq>`) emits workspace-wide typed entity events and room preview updates
without sending room token streams — retiring the `3 s` `statePolling.ts` loop on `HomeScreen`.

### 4.3 Client Sync Engine & UX Invariants

One Sync Engine owns all synchronization state for both Mobile and Desktop:

1. **Instant cold hydration:** On launch, synchronously load active `rooms`, `spaces`, `agents`,
   active room `messages` (last 50), `drafts`, and `sync_meta.last_seq` from SQLite (**15–30 ms**).
2. **Bootstrap & delta catch-up:** Issue `GET /api/sync?since=<last_seq>&rooms=<top5>` immediately
   upon transport readiness (and on foreground resume). While `hasMore === true`, drain subsequent
   pages sequentially advancing `last_seq` inside one transaction per page.
3. **SSE patching & gap detection:** Apply incoming SSE `v=5` entity frames directly to SQLite and
   emit reactive store updates. Duplicate or older frames (`event.seq <= applied_seq`) are ignored
   idempotently. If `event.seq > last_seq + 1`, wait a **250 ms** reorder grace window and then
   issue one coalesced `GET /api/sync?since=<last_seq>`.
4. **Optimistic writes & durable Outbox:** User sends (UUIDv7 `client_id`), coalesced `seen`
   markers, draft updates, room/agent/group settings changes, approval decisions, and offline
   notes/tasks write locally first and enqueue into `outbox`. A single FIFO flusher drains pending
   items with exponential backoff whenever transport is reachable.
5. **Idle background prefetch:** Once the visible screen settles and transport is idle, prefetch:
   - **All Agent Info** records (identity, role, persona summary, Brain, spaces, avatar),
   - **All Group Info** rosters (`room_members`), and
   - The **top 5 active rooms** (last 50 messages + inline WebP thumbnails).
   Opening any Agent Info screen, Group Info screen, or top channel renders immediately at **0 ms**
   with zero spinner or flash.

Deterministic reconciliation rules:
- **Committed entities:** Server-authoritative `seq`-ordered last-write-wins (LWW).
- **Optimistic messages:** Reconciled by unique `(server_id, client_id)` — the temporary negative
  or pending row is swapped atomically with the server-assigned `MessageId` when echoed by ACK,
  SSE, or `/api/sync`.
- **`group_brief` concurrent edits:** Optimistic concurrency via `group_brief_version`; on version
  conflict (`409`), the client refreshes the authoritative record and surfaces a merge notice rather
  than silently overwriting.
- **Reset recovery (`reset: true`):** Replace all server-synced rows for `server_id` in one SQLite
  transaction, **never deleting** `drafts` or pending `outbox` rows.
- **Single read path:** UI components read exclusively from reactive mirror projections and never
  trigger cascading `GET /api/state` refetches.

### 4.4 Microkernel Boundary Rules (ADR 0042 + PR #500)

| Crate / Layer | Owns | Strictly Forbidden |
| --- | --- | --- |
| `crates/opensecond-core` (`sync` module) | Pure, deterministic `SyncCursor`, `SyncPlan` (`Bootstrap \| Delta \| ResetRequired`), retention window policy, room-list caps & pagination slicing, `SyncEntityKind`, `SyncOp`, `Tombstone`, SSE gap/coalescing state machine, LRU media eviction planner, `ReadableScope` delta filter rules | Zero I/O, zero SQLite, zero HTTP/SSE, zero wall clock |
| `crates/opensecond-db` | SeaORM migrations for `sync_changes` & `sync_metadata`, `SyncChangeStore` (`record_in_tx`, cursor queries, pruning), split read/write SQLite pools, `mmap_size = 1 GiB`, `RecallStore` range-scan fix, grouped room-summary query | Zero HTTP routing, zero client UX policy |
| `crates/opensecond-api` | OpenAPI DTOs (`SyncQuery`, `SyncResponse`, `SyncTombstone`, typed SSE `v=5` entity payloads), exported to `@opensecond/api-types` | Zero storage or runtime orchestration |
| `crates/opensecond-server` | Thin route handlers (`routes/sync.rs`, extended `routes/live.rs`, thumbnail query on uploads), `SyncService` composed inside `ChatKernel` (**zero** new top-level fields on `AppState::Inner`), `zstd`/`gzip` middleware | Zero business policy duplicated in routes |

---

## Phase 3 Contract: Transport & Rendering Ceiling

Phase 3 removes the remaining transport, CPU, and UI-thread ceilings once Phases 1–2 are stable.

1. **HTTP/3 QUIC / WebTransport relay transport (`crates/opensecond-relay`, `packages/connect`).**
   - Upgrade relay TLS/ALPN (`crates/opensecond-relay/src/tls.rs`, `server.rs`, `gateway/`,
     `deploy/relay/Caddyfile`) from HTTP/1.1-only WebSockets to HTTP/3 QUIC / WebTransport while
     keeping automatic HTTP/1.1 WebSocket fallback for restrictive networks.
   - Replaces the 3-RTT TCP+TLS+WS setup and eliminates cross-stream TCP head-of-line blocking by
     mapping logical HTTP requests and SSE streams to independent QUIC bidirectional streams
     instead of yamux over one TCP connection.
   - Native QUIC connection migration keeps sessions alive transparently across Wi-Fi ↔ 5G switches
     and cellular tower handoffs (**0 ms migration stall**).

2. **`Noise_IK` 0-RTT session resumption (`crates/opensecond-sealed`, `packages/connect`).**
   - Keep `Noise_XX_25519_ChaChaPoly_SHA256` for initial pairing and unpinned servers.
   - Negotiate `Noise_IK_25519_ChaChaPoly_SHA256` when the client pins the server's static X25519
     public key (`KeptMachine`), allowing the first encrypted request (`GET /api/sync?since=...`)
     to travel in the first handshake flight (0-RTT).
   - **Mandatory replay-protection invariant:** 0-RTT early payloads are accepted **only** for
     idempotent read-only routes (`GET /api/sync`, `/api/history`, `/api/state`, `/api/health`) and
     are guarded by a bounded ephemeral-key replay cache plus a tight anti-replay timestamp window.
     Any mutating request arriving in 0-RTT early data is rejected (`425 Too Early`) and waits for
     handshake completion.

3. **Native mobile crypto & Zstd (`react-native-nitro-modules`).**
   - Offload X25519, Ed25519, ChaCha20-Poly1305, and Zstd/Gzip compression from Hermes onto native
     Swift (`CryptoKit` + `libzstd`) and Kotlin (`BoringSSL` + `zstd-jni`) via
     `react-native-nitro-modules` (already a dependency of `apps/mobile`), preserving the pure-JS
     `@opensecond/connect` implementation for tests and web builds.

4. **60–120 fps chat rendering & memoized Markdown AST.**
   - Migrate `apps/mobile/src/features/chat/MessageList.tsx` to `FlashList` with recycled item
     types (`bubble`, `media`, `group_event`, `trace`).
   - Parse Markdown once into a cached AST keyed by `(message_id, updated_at)`, removing the double
     parse between `Bubbles.tsx` and `apps/mobile/src/ui/Markdown.tsx`.
   - Replace per-row inline SVG gradients and eager `SwipeReplyRow` worklet allocations with
     lightweight recycled components so scrolling and live updates stay at 60–120 fps.

---

## Migration, Privacy/Security & Verification Plan

### Multi-Server Isolation & Secret Hygiene

- Every mirror table and media directory (`<cache>/media/<server_id_hash>/`) is partitioned by
  `server_id`. Cross-server queries are disallowed by the storage wrapper.
- Bearer tokens, refresh tokens, device private keys, and Lite tokens are **never** stored in
  SQLite; they remain strictly in OS Keychain (`expo-secure-store`) / Electron `safeStorage`.
- Sign-out or server removal atomically deletes all SQLite rows for `server_id`, deletes the
  server's media cache directory, and clears its Keychain keys.

### Guest-Isolation Compliance (PR #505 Invariants Preserved)

`/api/sync` and SSE `v=5` must strictly uphold every cross-Space Guest isolation guarantee:

1. **Device-session authentication only:** `/api/sync` and `/api/live` require a valid paired device
   session. Runner/agent MCP `ExecutionTokenRegistry` leases are rejected fail-closed and can never
   read delta sync or SSE streams.
2. **Scoped filtering before serialization:** Every `sync_changes` row records `space_id` and
   `room_id`. Any non-owner or scoped sync projection applies `ReadableScope` and
   `opensecond_core::group_info::effective_history_cutoff(share_past_messages, history_cutoff_message_id, joined_at)`
   fail-closed **before** serialization so host-Space memory, facts, and sibling channels never leak.
3. **Provenance & pills preserved:** Guest-authored messages retain `is_guest_authored` across
   delta sync, SSE, and local SQLite. Membership, mode, lead, brief, and history-sharing changes
   continue to emit structured `GroupEventBlock` timeline pills.
4. **Untrusted `group_brief` & lead enforcement:** `group_brief`, `group_brief_version`, and
   `group_brief_updated_by` stay framed as lower-precedence untrusted room metadata; guest agents
   cannot hold `lead_agent_id`.
5. **Atomic member removal:** Removing an agent from a group atomically records a `room_member`
   delete tombstone in `sync_changes`, broadcasts `group_info_updated` over SSE, revokes
   `ExecutionTokenRegistry` leases, and cancels in-flight lane turns.

### Rollback Safety & Backward Compatibility

- Server migrations (`sync_changes`, `sync_metadata`) are purely additive. Legacy `GET /api/state`
  and `GET /api/history` remain supported throughout rollout so older mobile/desktop builds
  continue functioning untouched.
- Client mirror upgrades use `sync_meta.schema_version`: incompatible local schemas safely drop
  and re-bootstrap server-synced tables (`since=0`) while preserving `drafts` and pending `outbox`
  entries.
- Every Phase 2 and Phase 3 capability degrades cleanly under feature flags and protocol
  negotiation: `HTTP/3 WebTransport` → `HTTP/1.1 WebSocket`, `Noise_IK` → `Noise_XX`, `zstd` →
  `gzip`, and `GET /api/sync` → `GET /api/state` + `GET /api/history`.

### Measurable Latency KPIs

| User Action / Metric (5G over Sealed Relay) | Current Baseline | Phase 1 Target | Phase 2 Target | Phase 3 Target |
| --- | --- | --- | --- | --- |
| Cold launch → cached messages visible | 80–350 ms | 40–100 ms | **15–30 ms** | 15–30 ms |
| Cold launch → fresh data | ~1.8–2.8 s | ~700–950 ms | ~500–700 ms | **~220–350 ms** |
| Background resume (5G cell handoff) | 30–45 s stall | ~175 ms / 1.5 s fail-fast | ~175 ms delta | **0 ms migration** |
| Room switch (warm 5G) | ~400–900 ms | ~180–250 ms | **0 ms vis · ~175 ms** | 0 ms vis · ~175 ms |
| Room switch (uncached / Agent / Group Info) | ~400–900 ms + flash | ~250–350 ms | **0 ms (prefetched)** | 0 ms (prefetched) |
| Thread detail (`GET /api/threads/{id}`) | ~330–450 ms (151 srv) | ~300 ms | **~185 ms (12 ms srv)** | ~185 ms |
| Send → server ACK | ~200–700 ms | ~175–210 ms | ~175–190 ms | ~165–180 ms |
| Server `GET /api/state` `304` p95 | 200 ms (44% rebuild) | **< 2 ms** | < 2 ms | < 2 ms |
| Server pre-turn overhead | 150–400 ms (+10–30 s compact) | < 30 ms | **< 15 ms** | < 15 ms |
| Live-turn SSE / JS update rate | ~33 Hz (`v=4`, hidden) | 1–2 Hz (`v=5`) | 1–2 Hz | **60–120 fps (`FlashList`)** |
| Inline thumbnails over relay | broken / multi-MB raw | works via tunnel | **20–60 KB WebP cached** | instant cached |

### Verification Matrix

- **`crates/opensecond-core`:** Deterministic unit and property tests covering `SyncPlan` cursor
  boundaries (`since=0`, retained delta, expired cursor → `ResetRequired`, ahead cursor →
  `ResetRequired`), SSE gap coalescing, LRU byte-budget eviction, and `ReadableScope` filtering.
- **`crates/opensecond-db`:** Migration idempotency tests (`PRAGMA foreign_keys = ON`),
  transactional atomicity of domain write + `sync_changes` row, retention pruning floor tests,
  split RW pool concurrency checks, and `EXPLAIN QUERY PLAN` assertions confirming
  `docs_source_reference` B-tree range scan usage in `RecallStore`.
- **`crates/opensecond-server`:** OpenAPI schema contract tests (`@opensecond/api-types`),
  `GET /api/sync` `304 Not Modified` / pagination / `reset: true` / `zstd` tests, `StateVersioner`
  non-rendered churn regression tests, and adversarial negative tests verifying MCP leases are
  rejected and cross-Space Guest cutoffs/scopes never leak through `/api/sync` or SSE `v=5`.
- **Mobile & Desktop (`vitest`):** SQLite mirror migration tests, draft durability across restarts
  and room switches, `outbox` FIFO deduplication and `client_id` reconciliation, `reset: true`
  preserving local drafts/outbox, atomic `server_id` wipe on sign-out, 1.5 s zombie-socket
  fail-fast simulation, and `Noise_IK` 0-RTT mutation rejection (`425 Too Early`).
- **Field telemetry:** Compare p50/p95 cold-launch, room-switch, resume, `304`, and thumbnail
  latencies on cellular before and after each phase cutover against the KPI table above.

## Consequences

- **Benefits:** Cellular handoff stalls vanish; cold launch renders cached state immediately and
  reaches fresh data in 1–2 RTTs (0–1 RTT in Phase 3); switching between top channels, Agent Info,
  and Group Info feels instantaneous; drafts and offline captures survive restarts and outages;
  server CPU and SQLite lock contention drop sharply because hot reads stop rebuilding monolithic
  state snapshots and `HomeScreen` stops polling every 3 s.
- **Costs & trade-offs:** Adds SQLite schema migrations on both server (`sync_changes`,
  `sync_metadata`) and clients (11-table mirror); every mutating transaction incurs one extra
  `sync_changes` insert plus periodic pruning; Phase 3 introduces HTTP/3 deployment complexity,
  0-RTT replay-defense state, and native Swift/Kotlin Nitro module maintenance.
- **Mitigations:** Pure policy lives in `opensecond-core` with deterministic tests; `sync_changes`
  is bounded and prunable with automatic `reset: true` recovery; 0-RTT early data is locked down
  to idempotent reads only; fallback negotiation preserves HTTP/1.1 WebSocket, `Noise_XX`, `gzip`,
  and legacy `/api/state` compatibility throughout rollout.
