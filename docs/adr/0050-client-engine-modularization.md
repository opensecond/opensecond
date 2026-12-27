# 0050. Client Engine Modularization: 4-Layer DAG, Port Interfaces, Lazy Chunking, and Preloading

- Status: Accepted
- Date: 2026-12-27
- Builds on: [ADR 0040](0040-electron-desktop-and-design-system.md) (Electron desktop and design
  system), [ADR 0048](0048-local-first-mirror-and-5g-transport.md) (local-first SQLite mirror,
  cursor delta sync, and low-bandwidth cellular transport),
  [ADR 0049](0049-client-microkernel-and-modular-packages.md) (client microkernel and modular
  TypeScript packages)

## Context

ADR 0049 established a three-layer workspace split and extracted `@opensecond/client-kernel`,
`@opensecond/content-core`, `@opensecond/client-api`, and `@opensecond/client-sync`. Subsequent
extractions moved the stateful live-turn and multiplexed Home SSE engine
(`@opensecond/client-live`), the full `SyncEngine` orchestrator (`@opensecond/client-sync`), the
Node 22 SQLite driver (`@opensecond/client-sync-node`), and Desktop's Electron SQLite mirror
(`DesktopMirrorHost`) out of `apps/mobile` and `apps/desktop`.

That progression exposed boundaries that ADR 0049's three-layer grouping did not enforce explicitly:

- Layer 0 pure primitives needed strict protection from importing Layer 1 transport/kernel code.
- Layer 1 transport/kernel packages needed strict protection from importing stateful Layer 2
  engines or Node adapters.
- Stateful Layer 2 engines (`client-sync` and `client-live`) needed an explicit acyclic dependency
  direction (`client-sync -> client-live` only).
- `node:sqlite` had to stay isolated from pure packages and Mobile production bundles, while
  Electron's DOM-free main process required subpath imports to avoid pulling browser-typed fetch
  surfaces into `tsconfig.electron.json`.
- Desktop's main-process startup budget (`140_000` bytes) and renderer entry budget required lazy
  chunking for SQLite mirror and preloading logic.
- Background hydration needed deterministic tiering, room-switch prioritization, and active-turn
  contention rules shared across Mobile and Desktop.

## Decision

### 1. 4-Layer Client Package DAG and Mechanical Enforcement

Refine the TypeScript client workspace into four strict dependency layers plus thin platform shells:

- **Layer 0 — Zero-I/O Primitives and Schemas:** `@opensecond/api-types`, `@opensecond/bot-icons`,
  `@opensecond/content-core` (including the pure zero-dependency ThumbHash decoder and PNG data-URI
  encoder subpath `@opensecond/content-core/thumbHash` in `packages/content-core/src/thumbHash.ts`:
  `decodeThumbHashBase64`, `thumbHashToApproximateAspectRatio`, `thumbHashToRGBA`,
  `rgbaToPngDataUri`, `thumbHashToDataUri`, `clearThumbHashCache`, `resolveImageAspectRatio`, with a
  bounded 128-entry LRU cache), and `@opensecond/tool-lines` (plus reserved
  `@opensecond/design-tokens`). Never imports Layer 1, Layer 2, or platform adapters.
- **Layer 1 — Transport, Connectivity, and Microkernel:** `@opensecond/connect` (including the pure
  primary/fallback connection health state machine subpath `@opensecond/connect/failover` in
  `packages/connect/src/failoverMachine.ts`: `createFailoverMachine`, `isTransportFailure`,
  `DEFAULT_FAILURE_THRESHOLD = 3`, built on `./reachability`), `@opensecond/client-api` (depends on
  `@opensecond/api-types` and `@opensecond/connect/reachability`; `packages/client-api/src/wire.ts`,
  exposed via `@opensecond/client-api` and `@opensecond/client-api/wire`, is the single wire source
  of truth for SSE `v=5` entity event constants `AGENT_UPDATED_EVENT`, `ROOM_UPDATED_EVENT`,
  `GROUP_INFO_UPDATED_EVENT`, `THREAD_UPDATED_EVENT`, `APPROVAL_UPDATED_EVENT`,
  `SPACE_UPDATED_EVENT`, `HOME_ENTITY_SSE_EVENTS`, and helpers `parseSseSeq` and `extractRoomId`),
  and `@opensecond/client-kernel` (including the passive zero-dependency ring buffer subpath
  `@opensecond/client-kernel/perf` in `packages/client-kernel/src/perf.ts`: `createClientPerfBuffer`,
  `DEFAULT_PERF_BUFFER_CAPACITY = 256`, spans, counters, and nearest-rank `p50`/`p95` summaries).
  Never imports Layer 2 or platform adapters.
- **Layer 2 — Acyclic Stateful Engines:**
  - `@opensecond/client-live` — `liveStore`, `workingTurns`, and `homeLive` (`followHomeLive`).
  - `@opensecond/client-sync` — modular SQLite mirror stores, FTS5 search, 2-phase bootstrap
    planning, `prefetchPolicy`, `sseGapTracker`, durable FIFO outbox, `createIdlePrefetcher`, and
    `createSyncEngine`.
  - Dependency direction is strictly one-way: `client-sync -> client-live`.
    `@opensecond/client-live` never imports `@opensecond/client-sync` or
    `@opensecond/client-sync-node`.
- **Platform Adapters:**
  - `@opensecond/client-sync-node` — `createNodeSqliteAdapter` over Node 22 built-in `node:sqlite`.
    Imports only `node:sqlite`, `@opensecond/client-sync`, and local relative modules. Forbidden in
    all pure packages and in Mobile production sources outside tests and the
    `apps/mobile/src/mirror/nodeSqliteAdapter.ts` dev test helper shim.
  - `apps/mobile/src/mirror/expoSqliteAdapter.ts` — native `expo-sqlite` adapter implementing the
    same `SqliteAdapter` port.
- **Layer 3 — Thin App Shells and Isolated Feature Plugins:** `apps/mobile` and `apps/desktop`
  provide native platform adapters, IPC/UI bindings, and isolated feature plugins registered via
  `@opensecond/client-kernel` without importing sibling plugins directly.

`packages/client-kernel/src/boundaries.test.ts` mechanically enforces all four DAG layer rules,
acyclic Layer 2, framework neutrality, explicit `package.json` `exports` maps, Node adapter
isolation (including blocking Mobile production imports of the `nodeSqliteAdapter` shim), and
sibling-plugin boundaries. It also verifies the `package.json` `exports` entries and Layer 0/1
purity (zero `node:*`, DOM, React, Electron, or Layer-2 imports) for
`@opensecond/content-core/thumbHash`, `@opensecond/connect/failover`, and
`@opensecond/client-kernel/perf`, and verifies that SSE `v=5` entity event constants live solely in
`packages/client-api/src/wire.ts` without literal re-declarations in `homeLive.ts` or
`syncTypes.ts`. The CI `js` job runs `pnpm -r --if-present run check` on every `packages/**`
change, covering `@opensecond/client-kernel`, `@opensecond/client-sync`,
`@opensecond/client-sync-node`, and `@opensecond/client-live`.

### 2. Exact Port Interfaces and Electron DOM-Free Subpath Invariant

Platform-neutral engines depend solely on narrow injected ports:

- **`SqliteAdapter`** (`packages/client-sync/src/sqlite.ts`): `execSync`, `runSync`,
  `getFirstSync`, `getAllSync`, `withTransactionSync`, optional
  `withTransactionAsync(fn: (tx: SqliteAsyncTransaction) => Promise<T>)`, and `closeSync`.
- **`SyncQueryBridge`** (`packages/client-sync/src/syncEngine.ts`, supplied via
  `SyncEngineDeps.queryBridge`): `getRoomState`, `setRoomState`, and optional
  `updateAllRoomStates`, `removeRoomState`, `invalidateRoomState`, `setSpaces`, `setAgents`,
  `setAgentInfo`, `setGroupInfo`, and `invalidateWorkItem` (alongside `SyncEngineApi`,
  `SyncEngineChatStore`, `SyncEngineDraftTarget`, and `LegacySnapshotAdapter` in `SyncEngineDeps`).
- **`PrefetchImageLoader`** (`packages/client-sync/src/idlePrefetch.ts`):
  `load(path, options?: { thumbWidth?: number; thumbFormat?: "webp" | "jpeg" | null; signal?: AbortSignal }): Promise<string>`.
- **`DesktopMirrorBridge`** (`apps/desktop/src/shared/ipc.ts`, exposed on
  `OpenSecondBridge.mirror`): async `contextBridge` IPC surface (`hydrateColdState`,
  `hydrateTopRooms`, `listRoomMessages`, `getRoom`, `applySyncEnvelope`, `ingestLegacyState`,
  `upsertRoomMessages`, `searchMessages`, `clearServer`, `clearAll`) backed by `DesktopMirrorHost`
  (`apps/desktop/electron/mirrorCache.ts`).

Isolating `node:sqlite` in `@opensecond/client-sync-node` keeps `@opensecond/client-sync` pure for
Hermes, browsers, and Node. Because Electron's main process compiles under
`apps/desktop/tsconfig.electron.json` (`"lib": ["ES2023"]`, `"types": ["node"]`, no DOM lib),
importing the root `@opensecond/client-sync` barrel would pull in browser/DOM-typed fetch surfaces
from `syncEngine.ts` and `@opensecond/client-api`. Electron main and
`apps/desktop/src/shared/ipc.ts` therefore import explicit DOM-free subpaths
(`@opensecond/client-sync/sqlite`, `@opensecond/client-sync/mappers`,
`@opensecond/client-sync/mirrorDb`), with `apps/desktop/electron/nodeFetch.d.ts` supplying only the
missing `BodyInit` alias for Node 22 `@types/node`.

### 3. Lazy Electron Main-Process and Renderer Chunking

- **Main process (`dist/main/mirror-cache.cjs`):** `apps/desktop/scripts/build-electron.ts` bundles
  `electron/mirrorCache.ts` as a standalone CommonJS chunk alongside `dist/main/worker-join.cjs` and
  `dist/main/sealed-homes.cjs`. `loadMirrorHost()` in `apps/desktop/electron/main.ts` loads it on
  the first mirror IPC call via `createRequire(__filename)(path.join(__dirname, "mirror-cache.cjs"))`,
  keeping SQLite mirror code out of `dist/main/index.cjs` and preserving the `140_000`-byte
  `mainRawBytes` startup budget in `apps/desktop/scripts/check-size-budget.mjs`.
- **Renderer (`mirror-sync-lazy`):** `apps/desktop/vite.config.ts` groups
  `apps/desktop/src/state/mirrorHydration.ts` and
  `apps/desktop/src/state/workspaceStore/mirrorPreload.ts` with
  `@opensecond/client-sync/prefetchPolicy` and `@opensecond/client-sync/mappers` into the manual
  `mirror-sync-lazy` chunk, dynamically imported via `import("./mirrorHydration.ts")` in
  `apps/desktop/src/state/offlineCache.ts` and `import("./mirrorPreload.ts")` in
  `apps/desktop/src/state/workspaceStore/sync.ts` so mirror hydration and preload logic stay out of
  the entry JS bundle.

### 4. Preloading Invariants

Shared preloading policy in `packages/client-sync/src/bootstrap.ts`, `prefetchPolicy.ts`,
`idlePrefetch.ts`, and `syncEngine.ts` preserves three invariants:

- **Tiered Stage-1 bootstrap:** `resolveNetworkPrefetchBudget().stage1RoomsLimit` caps Stage-1
  bootstrap to `STAGE1_ROOMS_LIMIT = 8` on fast links, `STAGE1_ROOMS_LIMIT_CELLULAR = 3` on
  cellular, and `STAGE1_ROOMS_LIMIT_SLOW = 2` on slow links (explicit slow flag, RTT `>= 600 ms`,
  or cellular RTT `>= 350 ms`), hydrating `STAGE1_MESSAGES_PER_ROOM = 25` messages per room. Stage-2
  background hydration follows in chunks of `STAGE2_BATCH_SIZE = 5` at
  `STAGE2_MESSAGES_PER_ROOM = 30`, capped at `24` fast / `8` cellular / `3` slow rooms.
- **`prioritizeRooms` fast path:** Bypasses the default `60_000 ms` `prefetchCooldownMs` for visible
  uncached rooms, shares `inFlightRooms` promise deduplication with background `runNow`, skips fresh
  rooms via `isRoomCacheFresh`, caps to `topRoomsCount` on cellular, returns immediately on the
  `"slow"` tier, and honors offline and pending-send guards.
- **Active-turn contention split:** Hard contention (`hasPendingSend() || isOffline() ||
  !canNetwork()`) pauses and aborts all prefetch work. During active streaming turns
  (`hasActiveTurn()`), heavy N+1 metadata fetches (`agents.list`, `agents.info`,
  `scopes.groupInfo`) and WebP thumbnail downloads (`imageLoader.load`) are skipped or aborted via
  `metaController` and `thumbController` without stamping `lastCompletedAt`, while lightweight room
  text hydration continues at `concurrency: 1`.

### 5. Desktop Mirror Hydration, Bounded RAM LRU, Write Retirement, and FTS5 Search Invariants

Desktop enforces four invariants around its SQLite mirror and renderer caches:

- **Single-IPC bulk top-N mirror hydration (`hydrateTopRooms`):**
  `IPC_CHANNELS.MIRROR_HYDRATE_TOP_ROOMS` (`opensecond:mirror:hydrateTopRooms`), backed by
  `DesktopMirrorHost.hydrateTopRooms` (`apps/desktop/electron/mirrorCache.ts`), returns
  `HydratedTopRoomsState` (`HydratedMirrorState` + `roomMessagesByRoom` + `roomHasEarlierByRoom`)
  in a single IPC round-trip. It selects non-archived rooms ordered by recency (`lastMessageAt`,
  `lastMessageId`, `updatedAt`, `id`) up to `maxRooms` (default `DEFAULT_TOP_ROOMS = 35`, hard cap
  `MAX_TOP_ROOMS = 100`), hydrating up to `KEPT_CACHED_MESSAGES = 200` messages for the active room
  and `TOP_HYDRATE_MESSAGES_PER_ROOM = 50` per non-active room (fetching `messagesPerRoom + 1` rows
  to compute accurate `roomHasEarlierByRoom`). `hydrateColdStartImpl`
  (`apps/desktop/src/state/mirrorHydration.ts`) tries `hydrateTopRooms` first, falling back to
  `hydrateColdState` and then one-time legacy JSON migration.
- **Bounded renderer RAM LRU (`40` rooms / `200` messages):**
  `apps/desktop/src/state/workspaceStore/roomMemoryLru.ts` (`MAX_HOT_ROOMS = 40`,
  `MAX_HOT_MESSAGES_PER_ROOM = 200`, `pruneRoomMemory`, `pruneStoreRooms`) bounds loaded renderer
  room caches across hydration, room switching, sync ingestion, and preloading. Eviction removes
  least-recently-used rooms above `40` while protecting the active room plus rooms with non-empty
  drafts or active live turns (`collectProtectedRoomIds` over `drafts`, `live.byRoom`, and
  `live.lanes`). Non-active rooms exceeding `200` messages are trimmed to the newest `200`
  (`slice(-200)`) with `roomHasEarlier[roomId]` set to `true` so scrolling back reloads older
  history seamlessly.
- **Mirror-only write retirement with one-time legacy JSON migration:**
  `apps/desktop/src/state/offlineCache.ts` routes debounced (`250 ms`) `persistWorkspaceSnapshot`
  and `persistRoomSnapshot` writes exclusively to SQLite (`bridge.mirror.ingestLegacyState` /
  `bridge.mirror.upsertRoomMessages`) whenever `hasMirrorPersistence()` (`isElectronMirrorBridge`)
  is true, retiring Electron JSON snapshot writes (`bridge.cache.writeWorkspace` /
  `bridge.cache.writeRoom` remain browser-fallback only). On cold-start or per-room mirror miss,
  `mirrorHydration.ts` reads legacy JSON snapshots once and migrates them into SQLite guarded by
  monotonic `serverGen` cancellation; `clearServerOfflineCache` / `clearAllOfflineCache` still
  clear both stores to purge any residual legacy files.
- **FTS5 Spotlight search invariants:** `apps/desktop/src/features/shell/SpotlightDialog.tsx`
  queries `bridge.mirror.searchMessages` (backed by `@opensecond/client-sync` FTS5 via
  `IPC_CHANNELS.MIRROR_SEARCH_MESSAGES`) only when Spotlight is open outside warm-demo mode, a
  `primaryUrl` is set, the trimmed query is `>= 2` characters, and the Recall filter is `"all"` or
  `"chats"`. Queries are debounced (`MESSAGE_SEARCH_DEBOUNCE_MS = 80` ms), guarded against stale
  out-of-order responses by a monotonic `searchSeqRef` counter plus cleanup cancellation, capped at
  `MAX_MESSAGE_HITS = 8` contextual snippets (`buildMessageSnippet`, max `140` chars), and navigate
  directly to the hit's room (`openRoom(hit.roomId)`).

### 6. Extraction Readiness Criteria (`opensecond/client-core`)

Splitting `packages/client-*` into a standalone `opensecond/client-core` repository becomes ready
once all of the following hold:

1. Port interfaces (`SqliteAdapter`, `SyncQueryBridge`, `SyncEngineDeps`, `PrefetchImageLoader`,
   `OpenSecondHttp`, `HomeLiveHttp`) stabilize without breaking churn across Mobile and Desktop
   releases.
2. **[Completed]** Duplicated SSE `v=5` entity event constants and parsing helpers are consolidated
   into `@opensecond/client-api` (`packages/client-api/src/wire.ts`) as the single wire source of
   truth: `AGENT_UPDATED_EVENT`, `ROOM_UPDATED_EVENT`, `GROUP_INFO_UPDATED_EVENT`,
   `THREAD_UPDATED_EVENT`, `APPROVAL_UPDATED_EVENT`, `SPACE_UPDATED_EVENT`,
   `HOME_ENTITY_SSE_EVENTS`, `parseSseSeq`, and `extractRoomId`. `packages/client-live/src/homeLive.ts`
   imports and re-exports them from `@opensecond/client-api` (aliasing `parseHomeLiveSeq` and
   `extractHomeLiveRoomId`), and `packages/client-sync/src/syncTypes.ts` re-exports them from
   `@opensecond/client-api/wire`, mechanically enforced by `boundaries.test.ts`.
3. Workspace packages emit versioned `.d.ts` declarations and ESM build artifacts alongside their
   `exports` maps, and `@opensecond/api-types` is versioned against OpenAPI releases.
4. All contract, sync, live, and boundary test suites execute hermetically without monorepo app
   paths.

## Consequences

- Layer inversions, `client-live -> client-sync` cycles, and accidental `node:sqlite` leaks into
  pure packages or Mobile production code fail fast in CI via `boundaries.test.ts`.
- Electron main preserves both its DOM-free TypeScript configuration and its `140_000`-byte startup
  bundle budget while still running the same `@opensecond/client-sync` SQLite engine as Mobile.
- SSE `v=5` entity wire constants and seq/room parsing helpers are consolidated in Layer 1
  (`@opensecond/client-api/wire`) while preserving acyclic Layer 2 (`client-live` and
  `client-sync` both import and re-export from `@opensecond/client-api` without importing each
  other).
- Keeping `packages/client-*` inside the monorepo until the remaining extraction readiness gates
  (port interface stabilization, versioned `.d.ts`/ESM build outputs, and hermetic test suites) are
  satisfied avoids cross-repo version skew while preserving an explicit exit bar.
