# 0051. Client Extension Host SDK and Vertical-Slice Extensions

- Status: Accepted (Implemented)
- Date: 2026-12-28
- Builds on: [ADR 0042](0042-microkernel-plugin-architecture.md) (server microkernel plugins),
  [ADR 0049](0049-client-microkernel-and-modular-packages.md) (client microkernel and modular
  TypeScript packages), [ADR 0050](0050-client-engine-modularization.md) (4-layer client DAG,
  port interfaces, and lazy chunking)

## Context

ADR 0049 and ADR 0050 modularized the core client engine (`@opensecond/client-api`,
`@opensecond/client-live`, `@opensecond/client-sync`, and `@opensecond/client-kernel`). However,
optional product features such as Focus and Health still coupled directly into core app shells:

- Desktop's `workStripItems.ts` imported `useRoomFocusState` straight from `@/plugins/focus/`,
  while `registry.ts` statically listed built-in plugin slot imports.
- Mobile's `SettingsGroupScreen.tsx` imported Focus config hooks and `HealthRow` directly, and
  `RootStack.tsx` statically imported `FocusScreen`.
- Client plugins lacked a host SDK for scoped HTTP, namespaced storage, filtered live events,
  dynamic routes, commands, typed non-UI contribution points, server-enablement syncing, and full
  disposal (`unregisterPlugin`).

Rapid iteration requires a "Delete-One-Extension" invariant: removing or disabling an optional
feature must leave the core shell compiling, rendering, and passing tests with zero fallout.

## Decision

### 1. Client Extension Host SDK (`@opensecond/client-kernel/host`)

Upgrade `@opensecond/client-kernel` (Layer 1, zero DOM/React/Node/Layer-2 dependencies) with a
minimal VS Code-inspired extension host contract in `packages/client-kernel/src/host.ts`:

- **Disposal:** `Disposable`, `toDisposable`, and LIFO idempotent `CompositeDisposable`.
- **Host service tokens:** `HOST_HTTP_TOKEN` (`HostHttpClient` accepting canonical `/api/...`
  paths), `HOST_STORAGE_TOKEN` (`HostStorage`, plus `createMemoryHostStorage` and
  `createNamespacedStorage` isolating keys under `ext:<pluginId>:`), `HOST_NAVIGATION_TOKEN`
  (`HostNavigation`), `HOST_UI_TOKEN` (`HostUiBridge` providing shell-agnostic `confirm`,
  `notify`, `copyText`, and `openExternal`, plus `HostUiTone`, `HostUiConfirmOptions`,
  `HostUiNotifyOptions`, and the safe headless/test `createNoopHostUi()` factory, exported from
  `@opensecond/client-kernel/host` and re-exported from `@opensecond/client-kernel`), and
  `HOST_MESSAGE_BLOCKS_TOKEN` (`MessageBlockRegistry` / `createMessageBlockRegistry` for
  fault-isolated, plugin-registered message block rendering with automatic cleanup on plugin
  disposal).
- **Pluggable durable outbox:** `@opensecond/client-sync` (`syncEngine.ts`) exposes
  `OutboxHandler`, `outboxHandlers`, and `registerOutboxHandler(kind, handler)` so plugins and
  hosts register durable SQLite outbox mutation handlers without hardcoding domain logic inside the
  core sync engine.
- **Live event bus:** `ClientLiveEvent`, `ClientEventFilter`, `matchesClientEventFilter`,
  `ctx.onEvent` (gated on `"events"` capability), and fault-isolated `kernel.emitEvent` with
  optional `onEventError`.
- **Dynamic extension points:**
  - Routes (`routes` manifest declarations gated on `"routes"`, `ctx.registerRoute`,
    `kernel.resolveRoute`, `kernel.resolveRoutes`).
  - Commands (`commands` manifest declarations gated on `"commands"`, `ctx.registerCommand`,
    `kernel.listCommands`, `kernel.executeCommand`).
  - Typed non-UI contributions (`ctx.registerContribution`, `kernel.resolveContributions`)
    sorted by descending priority and registration order.
- **Full lifecycle & server sync:** `plugin.dispose`, `kernel.unregisterPlugin` (runs disposables
  and clears every slot, route, command, contribution, and event subscription owned by the
  plugin), and `kernel.syncServerPlugins` (toggling known plugins and disabling absent
  `serverManaged: true` plugins).

### 2. Self-Contained Vertical-Slice Extension Packages (`opensecond/extensions`)

Model each optional client feature as a standalone package hosted in
[`https://github.com/opensecond/extensions`](https://github.com/opensecond/extensions) under the
VS Code-style vertical layout `extensions/<name>/client/` (reserving `extensions/<name>/server/` for
future server plugins). Each package commits prebuilt ESM (`dist/*.js`) and TypeScript declarations
(`dist/*.d.ts`) with zero install scripts, declares `@opensecond/client-kernel` and
`@opensecond/api-types` as `peerDependencies`, and exposes `.`, `./manifest`, `./api`, `./model`,
`./store`, and `./plugin` (plus `./view` for the 6 declarative extensions).

All 19 built-in client features are extracted and consumed via a single 40-hex commit SHA
pin (`github:opensecond/extensions#<sha>&path:extensions/<name>/client`), with `19/19` Desktop and
Mobile parity (`@opensecond/ext-connectors` was renamed from `ext-jisr` / `extensions/jisr`):

- **Desktop built-ins (all 19 in `devDependencies`, Vite-bundled into lazy chunks):**
  `@opensecond/ext-briefings`, `@opensecond/ext-browser`, `@opensecond/ext-calendar`,
  `@opensecond/ext-cloud-vm`, `@opensecond/ext-compact`, `@opensecond/ext-connectors`,
  `@opensecond/ext-dark`, `@opensecond/ext-diary`, `@opensecond/ext-focus`,
  `@opensecond/ext-health`, `@opensecond/ext-memory`, `@opensecond/ext-onboarding`,
  `@opensecond/ext-ops`, `@opensecond/ext-perceive`, `@opensecond/ext-routines`,
  `@opensecond/ext-screen`, `@opensecond/ext-tasks`, `@opensecond/ext-theme`, and
  `@opensecond/ext-wake`.
- **Mobile built-ins (all 19 in `dependencies`, `19/19` parity):**
  The exact same 19 packages, with `@opensecond/ext-calendar/view` and
  `@opensecond/ext-memory/view` added for declarative Mobile parity alongside the rich `./mobile`
  subpaths and Tier-1 JSON views.
- **Shared core logic:** `@opensecond/ext-focus` (Focus API client, shared helpers,
  generation-guarded room store, live-event refresh, `"work_strip.room_focus"` contribution
  point) and `@opensecond/ext-health` (Health API client, formatting helpers, summary store,
  live-event refresh, optional Apple Health lifecycle callbacks), alongside the rich extensions
  (`browser`, `cloud-vm`, `diary`, `ops`, `memory`).

#### Tier 2 Colocated Rich Custom Views (`./desktop` and `./mobile`)

Beyond Tier 1 pure `./view` documents for the 6 simple extensions, the 7 rich extensions ship
colocated platform UI subpaths directly inside `opensecond/extensions`, built against
`@opensecond/design-tokens` and `HOST_UI_TOKEN` (`HostUiBridge`):

- **`./desktop` (all 7 rich extensions):** `focus`, `memory`, `calendar`, `cloud-vm`, `ops`,
  `diary` (including `QuickNoteModal` and `QuickNoteView`), and `browser` export `./desktop`
  (`dist/desktop/index.{d.ts,js}`).
- **`./mobile` (5 rich extensions):** `focus`, `cloud-vm`, `ops`, `diary`, and `browser` export
  `./mobile` (`dist/mobile/index.{d.ts,js}`); `memory` remains Desktop-only for rich UI.
- **Zero-platform-coupling contract:** Both `dist/desktop/**/*.js` and `dist/mobile/**/*.js`
  import only `react`, `react/jsx-runtime`, `@opensecond/api-types`, `@opensecond/client-kernel`,
  `@opensecond/design-tokens`, and non-escaping local relative modules—with zero CSS imports and
  zero `react-native`, `expo-*`, `electron`, `react-dom`, or `node:*` imports (`dist/mobile/**/*.js`
  also forbids DOM globals).
- **Host UI & Mobile kit injection:** Interactive views accept `HostUiBridge` (`ui`) for
  confirmations, notifications, clipboard copies, and external links, while `./mobile` views use
  injected per-extension `*MobileUiKit` / theme contracts (e.g. `FocusMobileUiKit`,
  `DiaryMobileUiKit`, `CloudVmMobileUiKit`, `BrowserMobileUiKit`, `OpsMobileUiKit`) so host shells
  supply native primitives without leaking React Native or Expo imports into `opensecond/extensions`.

### 3. Platform Host Adapters and Zero-Entry-JS-Bloat Integration

- **Desktop (`apps/desktop`):**
  - `src/plugins/kernelRef.ts` holds a zero-runtime-dependency reactive reference (type-only
    kernel imports) so `PluginSlot.tsx` and `workStripItems.ts` react to kernel updates without
    pulling `@opensecond/client-kernel`, `@opensecond/ext-focus`, or `@opensecond/ext-health`
    into the Entry JS bundle.
  - `src/plugins/kernel.ts` binds `HOST_HTTP_TOKEN` (`src/plugins/hostHttp.ts`),
    `HOST_STORAGE_TOKEN`, `HOST_NAVIGATION_TOKEN`, and `HOST_UI_TOKEN` (`src/plugins/hostUi.ts`
    implementing `HostUiBridge` inside `desktop-kernel-lazy`, forwarding toast notifications
    through the Entry-safe `src/plugins/desktopToastSink.ts` sink outside Entry JS), registers
    all built-in Desktop extensions with lazy slot loaders, syncs `state.plugins`, and forwards new
    `pluginEvents` across ring-buffer slices.
  - `src/plugins/registry.ts` retires all static built-in slot registrations
    (`registerBuiltInPluginSlots()` is a no-op with zero imports of built-in plugin folders),
    keeping `registerPluginSlotComponent` strictly for dynamic external plugins and tests.
  - `src/features/workStrip/workStripItems.ts` reads room Focus state purely through the
    `"work_strip.room_focus"` contribution point and returns `null` when absent.
  - `vite.config.ts` keeps `host.ts`, `hostUi.ts`, extension core modules, and extension summary
    caches inside `desktop-kernel-lazy`, isolates colocated rich Desktop UI into per-extension
    lazy chunks (`ext-*-desktop`) and ops reporting into `ops-report-dialog`, keeps
    `desktopToastSink.ts` free of kernel imports outside Entry JS bloat, and keeps all 19
    extension packages in `devDependencies` (matching Electron bundling policy).
  - Duplicate in-tree feature directories `apps/desktop/src/features/calendar`,
    `apps/desktop/src/features/cloudVm`, `apps/desktop/src/features/diary`,
    `apps/desktop/src/features/browser`, and `apps/desktop/src/features/quickNote` (plus the
    superseded empty `packages/api-client` directory) are deleted after colocating their views
    inside `opensecond/extensions`.
- **Mobile (`apps/mobile`):**
  - `src/plugins/kernel.ts` binds `HOST_HTTP_TOKEN` (over `OpenSecondHttp`), `HOST_STORAGE_TOKEN`,
    `HOST_NAVIGATION_TOKEN`, and `HOST_UI_TOKEN` (`src/plugins/hostUi.ts` wrapping lazy
    `react-native` `Alert`/`Linking` imports plus lazy `expo-clipboard` so Node tests and non-UI
    shells load without React Native globals), and wires `onEventError`.
  - `src/plugins/PluginSlot.tsx` supports `bare` rendering for inline `<Section>` rows, paired
    with `SectionDynamic` and `SectionDivider` (`src/ui/Section.tsx`) so absent extensions leave
    no trailing hairline dividers.
  - `src/plugins/PluginRouteScreen.tsx` resolves extension routes dynamically with
    `PluginErrorBoundary` and a calm unavailable fallback; `RootStack.tsx` routes `Focus`,
    `Browser`, `LiveScreen`, `Diary`, `QuickNote`, and generic `ExtensionRoute` through it with
    zero static imports of those optional feature screens.
  - `SettingsGroupScreen.tsx` mounts `connections` and `devices` rows through `PluginSlot`
    without importing Focus or Health code.
  - `src/plugins/health/HealthDetailsRoute.tsx` provides a live `HealthDetails`
    `<DeclarativeExtensionView>` route backed by `@opensecond/ext-health/view` and
    `HOST_HTTP_TOKEN`, while keeping the native `HealthRow.tsx` summary row intact.
  - Duplicate in-tree feature directories `apps/mobile/src/features/focus` and
    `apps/mobile/src/features/cloudVm` are deleted after colocating their views inside
    `opensecond/extensions`.

### 4. Declarative Extension UI Schema and Lazy `activationEvents`

To support simple settings and sidebar extensions without duplicating React/React Native view trees,
`@opensecond/client-kernel` adds a pure Layer 1 declarative UI contract and VS Code-style lazy
activation:

- **Declarative UI schema (`@opensecond/client-kernel/ui`):** Defines `ExtensionViewDocument`,
  `DeclarativeViewProvider`, `ExtensionViewActionEvent`, `MAX_EXTENSION_VIEW_DEPTH = 16`,
  `validateExtensionViewDocument`, and 8 pure JSON-serializable node kinds (`section`, `kpi_grid`,
  `metric_row`, `toggle_row`, `list_row`, `action_row`, `notice`, `field`).
- **Lazy `activationEvents` (`manifest.ts` + `registry.ts`):** Adds optional `activationEvents`
  (`onBoot`, `onSlot:*`, `onRoute:*`, `onCommand:*`, `onEvent:*`) to `ClientPluginManifest`, plus
  `registerLazyPlugin`, `isPluginActivated`, `activatePlugin` (deduped concurrent loads with
  rollback on error), and fault-isolated `activateForEvent`.
- **Declarative extension `./view` subpaths:** Simple and Tier-1 declarative extensions —
  including `ext-health`, `ext-briefings`, `ext-perceive`, `ext-wake`, `ext-connectors` (formerly
  `ext-jisr`), `ext-dark`, `ext-calendar`, and `ext-memory` — declare default `activationEvents`
  (overridable by host manifests) and export `./view` (`build*SettingsView` / `build*SidebarView`
  and `create<Name>DeclarativeViewProvider`) while remaining strictly pure (zero DOM, React, or
  Node). `@opensecond/ext-calendar/view` and `@opensecond/ext-memory/view` close the final Mobile
  gap for `19/19` Desktop & Mobile parity.
- **Platform renderers & triggers:** Desktop (`apps/desktop/src/plugins/DeclarativeExtensionView.tsx`,
  kept out of Entry JS via type-only imports) and Mobile
  (`apps/mobile/src/plugins/DeclarativeExtensionView.tsx`, importing `@/ui/*` primitives directly)
  render all 8 node kinds and subscribe via `useSyncExternalStore`. `PluginSlot` (Desktop & Mobile)
  and `PluginRouteScreen` (Mobile) trigger `activateForEvent("onSlot:*")` /
  `activateForEvent("onRoute:*")` lazily on mount. Desktop's simple built-in extension panels
  (`health`, `briefings`, `perceive`, `wake`, `connectors`) run on `<DeclarativeExtensionView>` +
  `registerLazyPlugin` with `activationEvents`, while `dark` remains slot-less (registering
  lifecycle/non-UI behavior without UI slots). On Mobile, the Health plugin mounts a live
  `HealthDetails` `<DeclarativeExtensionView>` route
  (`apps/mobile/src/plugins/health/HealthDetailsRoute.tsx`, backed by `@opensecond/ext-health/view`
  and `HOST_HTTP_TOKEN`) while keeping the native `HealthRow.tsx` row intact.
- **Drop-in runtime plug-and-play loader:** Desktop and Mobile auto-sync server-discovered drop-in
  extensions from `~/.opensecond/extensions/` (`GET /api/plugins/runtime`,
  `POST /api/plugins/runtime/reload`, `GET /api/plugins/runtime/{id}/view`, backed by loopback-only
  MCP tool wiring on the server) into `<DeclarativeExtensionView>` slots with `AbortController`
  guards and synchronous cleanup on sign-out or server switch.

### 5. Mechanical Enforcement in CI

`packages/client-kernel/src/boundaries.test.ts` enforces:

1. `@opensecond/client-kernel/host` (including `HOST_UI_TOKEN` and `createNoopHostUi`, re-exported
   from `@opensecond/client-kernel/src/index.ts`), `@opensecond/client-kernel/perf`, and
   `@opensecond/client-kernel/ui` are exported and obey Layer 1 purity (zero Node, React, DOM,
   Electron, or Layer-2 imports).
2. All 22 `@opensecond/client-api/endpoints*` subpath exports (`./endpoints` plus the 21 domain
   facades `agents`, `approvals`, `auth`, `chat`, `connections`, `devices`, `files`, `issues`,
   `notes`, `ops`, `plugins`, `providers` — including agent-provider endpoints —
   `roomNotifications`, `scopes`, `sessions`, `settings`, `spaces`, `state`, `tasks`, `threads`,
   `workspace`) exist in `packages/client-api/package.json` with no unguarded `./endpoints/*`
   exports, resolve to `./src/endpoints/*.ts`, are reachable from `./endpoints`, and obey Layer 1
   purity.
3. Shared headless view-models, Layer 2 coordinator/drafts subpaths, and tokens obey layer purity:
   Layer 0 `@opensecond/content-core/{thumbHash,mentions,composer}` and `@opensecond/design-tokens`
   (`.`, `./colors`, `./spacing`, `./typography`, `./motion`) obey Layer 0 purity; Layer 2
   `@opensecond/client-sync/{deltaCoordinator,draftsStore,needsViewModel,threadViewModel}` contain
   zero `node:*`, bare Node built-in, platform/Electron, React/DOM, `@opensecond/client-sync-node`,
   or DOM global leaks across their transitive local module graphs.
4. Prebuilt build-pipeline contracts across all 11 client workspace packages (including the 3 SDK
   packages `@opensecond/api-types`, `@opensecond/design-tokens`, and `@opensecond/client-kernel`,
   auto-discovered from `packages/*/package.json`): `"files": ["dist", "src"]`, `publishConfig.main`
   (`./dist/index.js`), `publishConfig.types` (`./dist/index.d.ts`), `publishConfig.exports`
   covering every live `exports` subpath with `{ types: "./dist/*.d.ts", import: "./dist/*.js" }`,
   `tsconfig.build.json`, `"build"` and `"check:build"` scripts (invoked by `"check"`),
   `.gitignore` and `.prettierignore` ignoring `dist/`, and extensionless relative imports in
   `src/` (zero `from "./...js"`) for React Native Metro compatibility.
5. Zero in-tree `packages/ext-*` directories remain; all 19 client extensions are pinned in Desktop
   `devDependencies` (zero `@opensecond/ext-*` in Desktop `dependencies`) and in Mobile
   `dependencies` (`19/19` parity, including `@opensecond/ext-calendar/view` and
   `@opensecond/ext-memory/view`) to the same 40-hex commit SHA of
   `github:opensecond/extensions#<sha>&path:extensions/<name>/client`. Every installed package under
   `node_modules/@opensecond/ext-*` resolves `.`, `./manifest`, `./api`, `./model`, `./store`, and
   `./plugin` (plus `./view` for declarative extensions) to existing `dist/*.js` and
   `dist/*.d.ts` files, importing only local `dist/` modules, `@opensecond/client-kernel`, or
   `@opensecond/api-types` (zero `apps/*`, sibling `ext-*`, `client-sync*`, `client-live*`,
   `client-api*`, platform packages, Node built-ins, or DOM globals).
6. Tier 2 colocated UI subpath purity: for the 7 rich extensions (`browser`, `calendar`,
   `cloud-vm`, `diary`, `focus`, `memory`, `ops`) installed in Desktop, `"./desktop"` resolves to
   `./dist/desktop/index.{d.ts,js}` and `dist/desktop/**/*.js` imports only `react`,
   `react/jsx-runtime`, `@opensecond/{api-types,client-kernel,design-tokens}`, and non-escaping
   local relative modules (zero `.css`, `react-native`, `expo*`, `electron`, `react-dom`, or
   `node:*`). For the 5 Mobile UI extensions (`browser`, `cloud-vm`, `diary`, `focus`, `ops`)
   installed in Mobile, `"./mobile"` resolves to `./dist/mobile/index.{d.ts,js}` and
   `dist/mobile/**/*.js` obeys the same allowlist while also banning DOM globals.
7. Core-to-extension inversion and deletion guards: Desktop `src/features/**` never imports
   `@/plugins/focus` or `@/plugins/health`; Desktop `src/plugins/registry.ts` never imports any
   built-in plugin directory; Mobile `SettingsGroupScreen.tsx` never imports `@/features/focus`
   or `./HealthRow`; Mobile `RootStack.tsx` never imports `@/features/focus`, `@/features/diary`,
   `@/features/cloudVm`, or `@/features/browser`; both `apps/desktop/src/plugins/kernel.ts` and
   `apps/mobile/src/plugins/kernel.ts` import `HOST_UI_TOKEN` and call
   `registerService(HOST_UI_TOKEN, ...)`; and the migrated directories
   `apps/desktop/src/features/{calendar,cloudVm,diary,browser,quickNote}`,
   `apps/mobile/src/features/{focus,cloudVm}`, and `packages/api-client` do not exist.
8. Live Mobile declarative view guard: non-test `.ts`/`.tsx` files under
   `apps/mobile/src/plugins/health/` (covering `index.ts` and `HealthDetailsRoute.tsx`) import
   `@opensecond/ext-health/view` and `DeclarativeExtensionView`, keeping Mobile's live
   `HealthDetails` declarative route wired without removing native `HealthRow.tsx`.

### 6. Extraction Status (`opensecond/extensions`)

All 19 built-in client extensions and all 26 Rust server plugins live in standalone
[`https://github.com/opensecond/extensions`](https://github.com/opensecond/extensions) in VS Code's
vertical layout (`extensions/<name>/client/` and `extensions/<name>/server/`), leaving `plugins/`
at `0` in-tree folders:

1. **[Completed]** All 19 built-in client features are migrated off static slot registries and
   static optional `RootStack` imports onto `@opensecond/client-kernel/host`, achieving `19/19`
   Desktop & Mobile parity (`@opensecond/ext-calendar/view` and `@opensecond/ext-memory/view`
   added for Mobile).
2. **[Completed]** `@opensecond/client-kernel/ui` declarative UI schema, VS Code-style
   `activationEvents`, Layer 0 `@opensecond/design-tokens`, `HOST_MESSAGE_BLOCKS_TOKEN`
   (`MessageBlockRegistry`), and pluggable `OutboxHandler` (`registerOutboxHandler` /
   `outboxHandlers` in `@opensecond/client-sync`) are implemented and verified with platform
   `<DeclarativeExtensionView>` renderers and `./view` builders (including `ext-connectors`,
   renamed from `ext-jisr`, `ext-calendar`, and `ext-memory`). Desktop's simple built-in panels
   (`health`, `briefings`, `perceive`, `wake`, `connectors`) run on `<DeclarativeExtensionView>` +
   `registerLazyPlugin` with `activationEvents`, with `dark` remaining slot-less, and Mobile
   mounts live declarative routes (`HealthDetailsRoute.tsx` and the `calendar`/`memory` views)
   while keeping native `HealthRow.tsx` intact.
3. **[Completed]** All 19 client extensions ship prebuilt ESM (`dist/*.js`) and TypeScript
   declarations (`dist/*.d.ts`) from `opensecond/extensions` with hermetic CI checks (`build`,
   `typecheck`, `lint`, `format:check`, `test`, `check:dist`), consumed in `opensecond/opensecond`
   via a single 40-hex commit SHA pin with zero install scripts.
4. **[Completed]** Tier 2 colocated rich custom views ship inside `opensecond/extensions` under
   `./desktop` (`focus`, `memory`, `calendar`, `cloud-vm`, `ops`, `diary`, `browser`) and `./mobile`
   (`focus`, `cloud-vm`, `ops`, `diary`, `browser`) against `@opensecond/design-tokens` +
   `HOST_UI_TOKEN` + injected `*MobileUiKit` contracts, with `HOST_UI_TOKEN` and
   `HOST_MESSAGE_BLOCKS_TOKEN` bound on both Desktop (`desktopToastSink.ts` + `hostUi.ts` +
   `MessageBlocks.tsx`) and Mobile (`hostUi.ts` + `Bubbles.tsx`), Desktop lazy chunking
   (`ext-*-desktop`, `ops-report-dialog`), deletion of
   `apps/desktop/src/features/{calendar,cloudVm,diary,browser,quickNote}` and
   `apps/mobile/src/features/{focus,cloudVm}`, and expanded CI boundary checks in
   `packages/client-kernel/src/boundaries.test.ts`.
5. **[Completed — `plugins/` = `0`, 26 vertical server plugins]** All 26 Rust microkernel plugins
   (`beliefs`, `briefings`, `calendar`, `calls`, `compact`, `connections`, `connectors` at
   `extensions/connectors/server` — renamed from `extensions/jisr/server`, `dark`, `family`,
   `focus`, `hands` at `extensions/browser/server`, `health`, `lab`, `memory`, `messaging`,
   `notes` at `extensions/diary/server`, `onboarding`, `ops`, `perceive`, `provisioning` at
   `extensions/cloud-vm/server`, `routines`, `screen`, `tasks`, `theme`, `voice`, and `wake`) are
   extracted into `opensecond/extensions` (`workspace-transfer` reclassified into Core), consumed
   via a single immutable commit SHA in `Cargo.toml` with
   `[patch."https://github.com/opensecond/opensecond"]` pointing `opensecond-api`,
   `opensecond-core`, and `opensecond-plugin-sdk` back to local `crates/*`, allow-listed in
   `deny.toml`, and mechanically verified in
   `crates/opensecond-plugin-sdk/tests/workspace_boundaries.rs` (including the locked 5-crate
   internal server DAG `crates/opensecond-server/crates/{foundation,security,infra,chat,agents}`,
   `core_is_empty_of_tasks_domain_artifacts`, and zero Core→Plugin SQL FKs/JOINs) plus the CI
   Deletion Test (`crates/opensecond-server/tests/plugin_deletion.rs`).
6. **[Completed — Drop-in runtime loader & loopback MCP wiring]** Server-side
   `RuntimeExtensionLoader` (`~/.opensecond/extensions/`,
   `/api/plugins/runtime{,/reload,/{id}/view}`) validates manifests, Tier-1 `view.json` documents,
   and loopback-only MCP URLs (`validate_loopback_base_url`), with Desktop and Mobile auto-syncing
   discovered `serverManaged: false` extensions into fault-isolated `<DeclarativeExtensionView>`
   slots.
7. **[Completed — Empty Core Tasks/Issues/WorkItems/Projects/Goals Extraction]** Generic
   `ClientKernel` sockets (`roomViewOverrides`, `avatarDecorators`, `messageDecorators`, and
   `resolveRouteByAlias`) allow `@opensecond/ext-tasks/{desktop,mobile}` to own all Tasks, Issues,
   Work Items, Projects, Goals, Areas, Plans, Proposals, Needs You, Working, Work Strip, and
   Weekly Review UI outside Core (`apps/desktop` Entry JS shrunk from ~726.6 KiB raw / ~218.2 KiB
   gzip to ~461.1 KiB raw / ~135.8 KiB gzip via the lazy `ext-tasks-desktop` chunk; `apps/mobile`
   removes all legacy domain screens/chat files while preserving deep links via `ExtensionRoute`),
   permanently enforced by `packages/client-kernel/src/boundaries.test.ts`.

## Consequences

- Optional features can be added, iterated on, disabled by server state, or completely removed
  via `unregisterPlugin` / package removal without modifying core Desktop or Mobile shells.
- Desktop Entry JS gains zero bytes from the Host SDK or migrated extensions; everything stays
  in lazy chunks (`desktop-kernel-lazy` and dynamic slot imports).
- Shared extension logic (`@opensecond/ext-focus`, `@opensecond/ext-health`) eliminates
  duplicated formatting, API paths, and cache state across Desktop and Mobile.
- CI mechanically blocks future `ext-*` leaks and core-to-extension imports.
