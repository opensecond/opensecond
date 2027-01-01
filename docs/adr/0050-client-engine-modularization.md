# 0050. Client Engine Modularization: 4-Layer DAG, Port Interfaces, Lazy Chunking, and Preloading

- Status: Accepted
- Date: 2026-12-28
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
  bounded 128-entry LRU cache, plus shared headless view-model subpaths
  `@opensecond/content-core/mentions` in `packages/content-core/src/mentions.ts` and
  `@opensecond/content-core/composer` in `packages/content-core/src/composer.ts`),
  `@opensecond/design-tokens` (`.`, `./colors`, `./spacing`, `./typography`, `./motion`), and
  `@opensecond/tool-lines`. Never imports Layer 1, Layer 2, or platform adapters.
- **Layer 1 — Transport, Connectivity, and Microkernel:** `@opensecond/connect` (including the pure
  primary/fallback connection health state machine subpath `@opensecond/connect/failover` in
  `packages/connect/src/failoverMachine.ts`: `createFailoverMachine`, `isTransportFailure`,
  `DEFAULT_FAILURE_THRESHOLD = 3`, built on `./reachability`), `@opensecond/client-api` (depends on
  `@opensecond/api-types` and `@opensecond/connect/reachability`; `packages/client-api/src/wire.ts`,
  exposed via `@opensecond/client-api` and `@opensecond/client-api/wire`, is the single wire source
  of truth for SSE `v=5` entity event constants `AGENT_UPDATED_EVENT`, `ROOM_UPDATED_EVENT`,
  `GROUP_INFO_UPDATED_EVENT`, `THREAD_UPDATED_EVENT`, `APPROVAL_UPDATED_EVENT`,
  `SPACE_UPDATED_EVENT`, `HOME_ENTITY_SSE_EVENTS`, and helpers `parseSseSeq` and `extractRoomId`;
  it also exposes shared REST endpoint facades over narrow `Pick<OpenSecondHttp, ...>` ports):
  - `@opensecond/client-api/workItems` (`packages/client-api/src/workItems.ts`:
    `createWorkItemsClient` over `WorkItemsHttp` for `/api/issues/board`,
    `/api/threads/{id}/work/*`, and `/api/builds/provenance`).
  - `@opensecond/client-api/endpoints` (`packages/client-api/src/endpoints/index.ts`, also
    re-exported from `@opensecond/client-api`) and all **21** per-domain subpath exports (**22**
    `./endpoints*` subpaths total):
    - `agents`, `approvals`, `auth`, `chat`, `connections`, `devices`, `files`, `issues`, `notes`,
      `ops`, `plugins`, `providers` (including agent-provider endpoints `getAgentProvider`,
      `saveAgentProvider`, `forgetAgentProvider`, and `testAgentProvider`), `roomNotifications`,
      `scopes`, `sessions`, `settings`, `spaces`, `state`, `tasks`, `threads`, and `workspace`
      (`packages/client-api/src/endpoints/<domain>.ts`, each exposing `create<Domain>Client` and
      `<Domain>Http`).
  - `@opensecond/client-api/liveFocus` (`packages/client-api/src/liveFocus.ts`: `LIVE_FOCUS_PATH`,
    `setLiveFocus`, `LiveFocusHttp`).
  And `@opensecond/client-kernel` (including the passive zero-dependency ring buffer subpath
  `@opensecond/client-kernel/perf` in `packages/client-kernel/src/perf.ts`: `createClientPerfBuffer`,
  `DEFAULT_PERF_BUFFER_CAPACITY = 256`, spans, counters, and nearest-rank `p50`/`p95` summaries).
  Never imports Layer 2 or platform adapters.
- **Layer 2 — Acyclic Stateful Engines:**
  - `@opensecond/client-live` — `liveStore`, `workingTurns`, and `homeLive` (`followHomeLive`).
  - `@opensecond/client-sync` — modular SQLite mirror stores, FTS5 search, 2-phase bootstrap
    planning, `prefetchPolicy`, `sseGapTracker`, durable FIFO outbox, `createIdlePrefetcher`,
    `createSyncEngine`, and pure Layer 2 coordinator/state/view-model subpaths:
    `@opensecond/client-sync/deltaCoordinator` (`packages/client-sync/src/deltaCoordinator.ts`:
    `createDeltaSyncCoordinator` composing `createSyncClient`, `createSseGapTracker`,
    `planStage2RoomBatches`, and `resolveNetworkPrefetchBudget`),
    `@opensecond/client-sync/draftsStore` (`packages/client-sync/src/draftsStore.ts`: shared vanilla
    Zustand drafts store core, quote/attachment helpers, and `formatDraftPreview`),
    `@opensecond/client-sync/needsViewModel` (`packages/client-sync/src/needsViewModel.ts`), and
    `@opensecond/client-sync/threadViewModel` (`packages/client-sync/src/threadViewModel.ts`).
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
`@opensecond/content-core/{thumbHash,mentions,composer}`, `@opensecond/design-tokens` (`.`,
`./colors`, `./spacing`, `./typography`, `./motion`), `@opensecond/connect/failover`, and
`@opensecond/client-kernel/{perf,host,ui}`, verifies Layer 2 purity (zero `node:*`, bare Node
built-ins, platform/Electron, React/DOM, `@opensecond/client-sync-node`, or DOM globals across
transitive local module graphs) for
`@opensecond/client-sync/{deltaCoordinator,draftsStore,needsViewModel,threadViewModel}`, and
verifies that SSE `v=5` entity event constants live solely in `packages/client-api/src/wire.ts`
without literal re-declarations in `homeLive.ts` or `syncTypes.ts`. It also verifies that all 22
`@opensecond/client-api/endpoints*` subpath exports (`./endpoints`, `agents`, `approvals`, `auth`,
`chat`, `connections`, `devices`, `files`, `issues`, `notes`, `ops`, `plugins`, `providers`,
`roomNotifications`, `scopes`, `sessions`, `settings`, `spaces`, `state`, `tasks`, `threads`,
`workspace`) exist in `packages/client-api/package.json` with no unguarded `./endpoints/*` exports,
resolve to `./src/endpoints/*.ts`, are reachable from `./endpoints`, and obey Layer 1 purity (zero
Layer 2, `node:*`, React, DOM, or Electron imports); enforces the prebuilt `publishConfig` /
`tsconfig.build.json` / `check:build` / gitignored & prettierignored `dist/` / extensionless
`src/` import contract across all 11 client workspace packages (with auto-discovery of every
`packages/*/package.json` so new packages cannot bypass it); checks
that `apps/desktop/src/plugins/kernel.ts` imports `@opensecond/client-kernel` so Desktop cannot
silently regress to a kernel-less architecture; and guards host wiring so
`apps/desktop/src/state/workspaceStore/deltaSyncLazy.ts` imports
`@opensecond/client-sync/deltaCoordinator`, `apps/desktop/src/state/workspaceStore/composerSlice.ts`
imports `@opensecond/client-sync/draftsStore`, and `apps/mobile/src/state/drafts.ts` imports
`@opensecond/client-sync/draftsStore`. The CI `js` job runs `pnpm -r --if-present run check` on
every `packages/**` change, covering `@opensecond/api-types`, `@opensecond/design-tokens`,
`@opensecond/client-kernel`, `@opensecond/client-sync`, `@opensecond/client-sync-node`, and
`@opensecond/client-live`.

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
  `upsertRoomMessages`, `searchMessages`, `clearServer`, `clearAll`, plus durable outbox
  `MIRROR_OUTBOX_*` operations) backed by `DesktopMirrorHost`
  (`apps/desktop/electron/mirrorCache.ts`).
- **Narrow structural HTTP endpoint ports** (`AgentsHttp`, `ApprovalsHttp`, `AuthHttp`, `ChatHttp`,
  `ConnectionsHttp`, `DevicesHttp`, `FilesHttp`, `IssuesHttp`, `NotesHttp`, `OpsHttp`,
  `PluginsHttp`, `ProvidersHttp`, `RoomNotificationsHttp`, `ScopesHttp`, `SessionsHttp`,
  `SettingsHttp`, `SpacesHttp`, `StateHttp`, `TasksHttp`, `ThreadsHttp`, `WorkspaceHttp`,
  `WorkItemsHttp`, and `LiveFocusHttp`) in `@opensecond/client-api`:
  allow both Mobile and Desktop transports to bind shared REST facades without coupling to a single
  concrete HTTP class.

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
  `apps/desktop/src/state/mirrorHydration.ts`,
  `apps/desktop/src/state/workspaceStore/mirrorPreload.ts`, and
  `apps/desktop/src/state/workspaceStore/deltaSyncLazy.ts` with
  `@opensecond/client-sync/prefetchPolicy`, `@opensecond/client-sync/mappers`, and
  `@opensecond/client-sync/deltaCoordinator` into the manual `mirror-sync-lazy` chunk, dynamically
  imported via `import("./mirrorHydration.ts")` in `apps/desktop/src/state/offlineCache.ts` and
  `import("./mirrorPreload.ts")` / `import("./deltaSyncLazy.ts")` in
  `apps/desktop/src/state/workspaceStore/sync.ts` so mirror hydration, preload, and delta sync
  recovery logic stay out of the entry JS bundle.
- **Renderer (`desktop-kernel-lazy`):** `apps/desktop/vite.config.ts` groups
  `apps/desktop/src/plugins/kernel.ts` with `packages/client-kernel/src/{registry,manifest,lifecycle}.ts`
  into the manual `desktop-kernel-lazy` chunk, dynamically imported via
  `import("@/plugins/kernel.ts")` in `apps/desktop/src/app/WorkspaceShell.tsx` to bind
  `bindDesktopKernelLifecycle(store)` without inflating the renderer entry chunk.
- **Renderer (`home-live-lazy`):** `apps/desktop/vite.config.ts` groups
  `apps/desktop/src/api/client/homeLiveLazy.ts`, `packages/client-live/src/homeLive.ts`, and
  `packages/client-api/src/{liveFocus,http}.ts` into the manual `home-live-lazy` chunk, dynamically
  imported via `import("./homeLiveLazy.ts")` by `setLiveFocus` and `followHomeLive` in
  `apps/desktop/src/api/client/state.ts`.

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

### 6. Desktop Kernel Lifecycle, Multiplexed Home SSE, and 0ms Optimistic Send Invariants

Desktop enforces three Wave 3 runtime invariants over `@opensecond/client-kernel`,
`@opensecond/client-live`, and `@opensecond/client-api`:

- **Desktop `@opensecond/client-kernel` lifecycle host (`desktop-kernel-lazy`):**
  `apps/desktop/src/plugins/kernel.ts` creates Desktop's `ClientKernel` (`createDesktopKernel`,
  `platform: "desktop"`) with fault-isolated `onPluginError` accounting
  (`desktopPerf.incrementCounter("plugin_error")`) and typed service tokens `DESKTOP_STORE_TOKEN`
  (`StoreApi<WorkspaceState>`) and `DESKTOP_PERF_TOKEN` (`ClientPerfBuffer`).
  `apps/desktop/src/app/WorkspaceShell.tsx` lazily loads `desktop-kernel-lazy` via
  `import("@/plugins/kernel.ts")` and calls `bindDesktopKernelLifecycle(store)`, dispatching
  normalized `ClientLifecycleEvent` transitions (`boot`, `server_change`, `sign_out`,
  `network_change` via `toDesktopNetworkLink`, and `foreground`/`background` from DOM
  `visibilitychange`/`focus`/`blur` and `online`/`offline` listeners) and unsubscribing cleanly on
  unmount. `boundaries.test.ts` mechanically requires `apps/desktop/src/plugins/kernel.ts` to import
  `@opensecond/client-kernel`.
- **Multiplexed Home SSE (`home-live-lazy` + `PUT /api/live/focus` with graceful `startRoomStream`
  fallback):** `apps/desktop/src/api/client/state.ts` dynamically loads
  `apps/desktop/src/api/client/homeLiveLazy.ts` (`home-live-lazy`), adapting
  `@opensecond/client-live/homeLive` (`followHomeLive` via `runFollowHomeLive`) and
  `@opensecond/client-api/liveFocus` (`setLiveFocus` via `runSetLiveFocus`, calling
  `PUT /api/live/focus`) onto `ApiTransport` with `401` token renewal and `ReadableStream.tee()`
  side-channel fan-out for workspace SSE events (`approvals`, `room_notifications`, `room_context`,
  `rooms`, `task_live`, `goals`, `onboarding_changed`, `plugin_event`, `provision`, and unscoped
  `chat_message`). `apps/desktop/src/state/workspaceStore/sync.ts` opens the stream via
  `startLiveStream` -> `startHomeStream` (tracking `homeStreamId`, `homeLastSeq`, `homeFocusRoom`,
  and `homeStreamSupported`). Room switches (`navigationSlice.ts` -> `sync.focusLiveRoom(roomId)`)
  retarget focus in place via `PUT /api/live/focus` (`pushLiveFocus`, guarded by monotonic
  `homeFocusSyncSeq`) without tearing down SSE or clearing `liveStore.byRoom[prevFocus]` (keeping
  background turns visible and LRU-protected). On `streamNotFound`, `pushLiveFocus` resets
  `homeStreamId` and restarts `startHomeStream`. When an older server lacks multiplexed Home SSE
  (`onUnsupported` or `setLiveFocus` returning `unsupported`), Desktop sets
  `rt.homeStreamSupported = false`, stops the Home stream, and falls back gracefully to per-room
  `startRoomStream`.
- **0ms optimistic sends, dedup reconciliation, and reconnect auto-retry:** `sendMessage`
  (`apps/desktop/src/state/workspaceStore/chatActionsSlice.ts`) mints a unique `clientId`
  (`desktop-...`) and monotonic negative `optimisticId` (`rt.nextOptimisticId`, `-1`, `-2`, ...),
  records `OptimisticMessageMeta` (`clientId`, `roomId`, `text`, `fileCount`, `baseMaxRealId`,
  `queued`) in `rt.optimisticMeta`, and inserts the optimistic bubble immediately into
  `roomMessages` (or `queuedByRoom` when `queueBehind` is true during a busy turn) before awaiting
  `postTalk(reqWithClientId)`, capturing `send_optimistic` and `send_ack` spans on `desktopPerf`.
  `compareChatMsgOrder` (`apps/desktop/src/state/workspaceStore/helpers.ts`) sorts positive server
  IDs ascending followed by negative optimistic IDs descending at the tail. Server acknowledgment
  (`reply.id` or `reply.queued`) promotes the optimistic entry in place (or drops it if SSE already
  delivered the real row); `reconcileOptimisticMessages` deduplicates incoming SSE/refresh messages
  1-to-1 against in-flight negative-ID entries by `clientId` first, then by `(mine, !event,
  real.id > baseMaxRealId, trimmed text, fileCount)` fallback. Failures roll back the optimistic
  entry and enqueue a `FailedOutgoing` item with `clientId` and `retryable`
  (`isRetryableSendFailure`: true while offline or on transport failures; false on non-408 `4xx`
  responses). When connectivity recovers from `"reconnecting"`, `"offline"`, or `"no_internet"` to
  `"live"` or `"fallback"` (via `connectionSlice.ts` failover transitions or `sync.ts` SSE
  reconnection), `sync.retryPendingFailedSends()` drains `retryable: true` entries serially via
  `retryFailedSend` (preserving `clientId` for idempotency), guarded by `rt.autoRetryInFlight`.

### 7. Core Client Convergence: Design Tokens, Shared REST Facades, Headless View-Models, Durable Outbox, Diagnostics, Offline FTS5, and SDK Build Pipelines

Cross-client convergence pillars tighten runtime consistency without altering backend wire
contracts:

- **Layer 0 `@opensecond/design-tokens`:** Exposes `.`, `./colors` (36-key Morning light and Evening
  dark semantic palettes plus `getSemanticColors`), `./spacing` (`SPACING`, `RADII`), `./typography`
  (`TYPOGRAPHY`), and `./motion` (`MOTION_DURATION_MS`, `MOTION_EASING`) with zero runtime
  dependencies, DOM globals, React, or Node built-ins. Desktop consumes it as a Vite-bundled
  `devDependency`, and Mobile consumes it as a workspace `dependency`.
- **All 22 shared `@opensecond/client-api/endpoints*` REST facades:** `./endpoints` plus all 21
  per-domain subpaths (`agents`, `approvals`, `auth`, `chat`, `connections`, `devices`, `files`,
  `issues`, `notes`, `ops`, `plugins`, `providers`, `roomNotifications`, `scopes`, `sessions`,
  `settings`, `spaces`, `state`, `tasks`, `threads`, `workspace`) are consolidated in Layer 1 behind
  narrow `Pick<OpenSecondHttp, ...>` ports. `providers` also covers the agent-provider endpoints
  (`getAgentProvider`, `saveAgentProvider`, `forgetAgentProvider`, `testAgentProvider`). Both
  Desktop and Mobile delegate matching wire methods to these facades while preserving platform-only
  helpers and error/fallback semantics.
- **Shared Layer 2 coordinator, drafts core, and Desktop lazy delta sync with SSE gap recovery:**
  `@opensecond/client-sync/deltaCoordinator` (`createDeltaSyncCoordinator`) and
  `@opensecond/client-sync/draftsStore` (shared vanilla Zustand drafts core consumed by both
  Desktop's `apps/desktop/src/state/workspaceStore/composerSlice.ts` and Mobile's
  `apps/mobile/src/state/drafts.ts`, importing wire limits directly from
  `@opensecond/client-api/wire`) run cleanly as pure Layer 2 subpaths. On Desktop,
  `apps/desktop/src/state/workspaceStore/deltaSyncLazy.ts` (bundled in `mirror-sync-lazy`) wires
  `createDeltaSyncCoordinator` for SSE gap recovery with a `250 ms` reorder grace window, coalesced
  `/api/sync?since=` catch-up requests, graceful fallback on `404`/`405` when an older server lacks
  delta sync, and a `60 s` safety poll while live and delta-supported.
- **Shared headless view-models:** Layer 0 `@opensecond/content-core/mentions`
  (`packages/content-core/src/mentions.ts`: mention formatting, masking, span matching, RTL
  detection, active-query extraction, and candidate filtering) and
  `@opensecond/content-core/composer` (`packages/content-core/src/composer.ts`: send/stop/wait
  actions, busy-send hints, slash shortcut matching, and draft normalization), plus Layer 2
  `@opensecond/client-sync/needsViewModel` (`packages/client-sync/src/needsViewModel.ts`: decision
  gates, risk tiers, horizon ranking, weight filters, failure messages, and pending counts) and
  `@opensecond/client-sync/threadViewModel` (`packages/client-sync/src/threadViewModel.ts`: thread
  group classification, ordering, status labels, reply counts, and summaries) keep presentation
  logic pure and platform-neutral.
- **Unified durable SQLite mutation queue & Desktop durable outbox (`@opensecond/client-sync/outbox`):**
  Extends `OutboxKind` with `create_note`, `create_task`, `diary_save`, `pin_message`, and
  `decide_approval`, adds overloaded `enqueueMutation`, `listPendingMutations`,
  `countPendingMutations`, `removeMutation`, and `retryFailedMutations`, and expands
  `isRetryableError` (`0 | 401 | 404 | 408 | 429 | >= 500`). Mobile backs `syncQueue.ts` onto a
  dedicated passive SQLite outbox processor (isolated from `syncEngine.outbox` FIFO chat sends via
  a `"mobile-queue:"` partition prefix and `"__local_unpaired__"` fallback for pre-pairing Ember
  Lite captures) with idempotent one-time AsyncStorage-to-SQLite migration, mirrors `diary/store.ts`
  unsent edits as `diary_save` rows, and adds optional `enqueueOfflineRetry` hooks on retryable
  pin/approval failures in `optimisticMutations.ts`. On Desktop, `MIRROR_OUTBOX_*` IPC channels
  served through the lazy `mirror-cache.cjs` main-process chunk back both `failedSends` and ops
  reports (`kind: "ops_report"`, `clientId: "ops-report:<messageId>"`, with a one-time
  `localStorage` migration into SQLite) durably across reloads without adding SQLite code to
  `dist/main/index.cjs`.
- **Passive `ClientPerfBuffer` Diagnostics surfaces on Desktop and Mobile:** Both clients instantiate
  passive ring buffers over `@opensecond/client-kernel/perf` (`desktopPerf` /
  `getDesktopPerfSnapshot` in `apps/desktop/src/state/clientPerf.ts`, and `mobilePerf` /
  `getMobilePerfSnapshot` in `apps/mobile/src/state/clientPerf.ts`), collecting spans, counters,
  and nearest-rank `p50`/`p95` summaries for Diagnostics surfaces with zero network overhead.
- **Mobile offline FTS5 search (`searchHomeCachedMessages`):**
  `apps/mobile/src/features/team/HomeScreen.tsx` exposes `searchHomeCachedMessages`, querying
  `syncEngine.searchCachedMessages` over the local SQLite FTS5 mirror and recording search timing on
  `mobilePerf`.
- **Desktop lazy persistent media disk cache and per-room scroll/unread memory:**
  `apps/desktop/electron/mediaCache.ts` builds as a standalone lazy main-process chunk
  (`dist/main/media-cache.cjs`, loaded on first IPC call via `createRequire` alongside
  `mirror-cache.cjs` to keep `dist/main/index.cjs` under `140_000` bytes). It caches fetched media
  under `<userData>/media-cache/` keyed by SHA-256 of normalized `(serverUrl, urlPath)` with POSIX
  `0700`/`0600` modes, bounded LRU eviction (`256 MiB` total / `32 MiB` single item), and cache
  clearing alongside server sign-out/wipe. `apps/desktop/src/features/chat/roomScrollMemory.ts`
  maintains a bounded 100-room LRU of `{ scrollTop, atBottom }` offsets and inline unread-divider
  boundaries (`data-testid="unread-messages-divider"`) captured on room entry before unread counts
  clear.
- **Prebuilt ESM + `.d.ts` `publishConfig` / `check:build` pipelines across all 11 workspace packages:**
  All 11 client workspace packages (`@opensecond/api-types`, `@opensecond/bot-icons`,
  `@opensecond/content-core`, `@opensecond/design-tokens`, `@opensecond/tool-lines`,
  `@opensecond/connect`, `@opensecond/client-api`, `@opensecond/client-kernel`,
  `@opensecond/client-live`, `@opensecond/client-sync`, and `@opensecond/client-sync-node`) declare
  `"files": ["dist", "src"]`, `publishConfig.main` (`./dist/index.js`), `publishConfig.types`
  (`./dist/index.d.ts`), and `publishConfig.exports` covering every subpath in live `exports` with
  `{ types: "./dist/*.d.ts", import: "./dist/*.js" }`. Their `src/` trees keep extensionless
  relative imports so React Native Metro stays compatible, while `build` emits into gitignored and
  prettierignored `dist/` via `tsconfig.build.json` and rewrites relative specifiers in emitted
  `.js`/`.d.ts` files to `.js` (or `/index.js` for directory targets; `@opensecond/connect`'s
  `build` also copies `src/tr46Bridge.{js,d.ts}` into `dist/`). Each package's `check:build`
  verifies all emitted artifacts exist and dynamically imports every emitted module, with
  workspace-dependent packages (`client-api`, `client-live`, `client-sync`, `client-sync-node`)
  using Node 22 `module.registerHooks` to resolve `@opensecond/*` imports against built upstream
  `publishConfig.exports[*].import` outputs (building any missing upstream workspace `dist/` on
  demand during standalone filtered runs so the real published ESM graph is always verified).

### 8. Extraction Readiness Criteria (`opensecond/client-core`)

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
3. **[In progress — all 11 workspace packages emit prebuilt ESM/`.d.ts`; OpenAPI release versioning pending]**
   Workspace packages emit versioned `.d.ts` declarations and ESM build artifacts alongside their
   `exports` maps, and `@opensecond/api-types` is versioned against OpenAPI releases. All 11 client
   workspace packages (`api-types`, `bot-icons`, `content-core`, `design-tokens`, `tool-lines`,
   `connect`, `client-api`, `client-kernel`, `client-live`, `client-sync`, `client-sync-node`) now
   ship `publishConfig` (`main`, `types`, and full `exports`), `tsconfig.build.json`, gitignored
   and prettierignored `dist/`, and `check:build` verification while keeping extensionless relative
   imports in `src/` for React Native Metro and rewriting `.js` (or `/index.js`) specifiers in
   emitted `dist/` files, mechanically enforced with auto-discovery by `boundaries.test.ts`; only
   `@opensecond/api-types` OpenAPI release versioning remains for external publication.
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
- Shared REST endpoint facades under `@opensecond/client-api/endpoints*` (all 21 pure Core subpaths:
  `./endpoints`, `agents`, `approvals`, `auth`, `chat`, `connections`, `devices`, `files`,
  `notes`, `ops`, `plugins`, `providers` — including agent-provider endpoints —
  `roomNotifications`, `scheduled`, `scopes`, `sessions`, `settings`, `spaces`, `state`, `threads`,
  `workspace`) deduplicate wire paths and request shapes across Mobile and Desktop behind narrow
  `Pick<OpenSecondHttp, ...>` ports, while Tasks/Issues/WorkItems/Projects/Goals/Proposals HTTP
  clients and view-models live strictly outside Core in `@opensecond/ext-tasks/{api,work-items,needs,mirror}`.
  Pure Layer 2 `@opensecond/client-sync/{deltaCoordinator,draftsStore,threadViewModel}` and shared
  headless view-models (`@opensecond/content-core/{mentions,composer}`) keep sync recovery, draft
  state, interaction, and status logic pure across platforms over strictly the 11 Core mirror
  tables (`MIRROR_SCHEMA_VERSION = 3`, zero `work_item_*` tables), while Desktop's lazy-chunked
  `mirror-sync-lazy` (including `deltaSyncLazy.ts` with `250 ms` reorder grace, coalesced
  `/api/sync?since=`, `404`/`405` fallback, and `60 s` safety poll), `desktop-kernel-lazy`,
  `home-live-lazy` (with `PUT /api/live/focus` and `startRoomStream` fallback), `media-cache.cjs`,
  `MIRROR_OUTBOX_*` durable outbox in `mirror-cache.cjs` (including `kind: "ops_report"` with
  one-time `localStorage` migration), `roomScrollMemory.ts`, and 0ms optimistic
  send/reconcile/auto-retry path, paired with Mobile's `searchHomeCachedMessages` offline FTS5
  search and passive `ClientPerfBuffer` Diagnostics surfaces on both clients, keep entry bundles
  lean and resilient to disconnects.
- Prebuilt ESM + `.d.ts` `publishConfig` and `check:build` pipelines across all 11 client workspace
  packages advance Extraction Readiness Gate #3 without breaking React Native Metro compatibility
  (extensionless `src/` imports, `.js`-rewritten gitignored `dist/`).
- Keeping `packages/client-*` inside the monorepo until the remaining extraction readiness gates
  (port interface stabilization, remaining package `.d.ts`/ESM build outputs plus OpenAPI release
  versioning, and hermetic test suites) are satisfied avoids cross-repo version skew while
  preserving an explicit exit bar.
