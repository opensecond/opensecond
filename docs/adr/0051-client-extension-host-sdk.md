# 0051. Client Extension Host SDK and Vertical-Slice Extensions

- Status: Accepted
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
  (`HostNavigation`), and `HOST_UI_TOKEN` (`HostUiBridge` providing shell-agnostic `confirm`,
  `notify`, `copyText`, and `openExternal`, plus `HostUiTone`, `HostUiConfirmOptions`,
  `HostUiNotifyOptions`, and the safe headless/test `createNoopHostUi()` factory, exported from
  `@opensecond/client-kernel/host` and re-exported from `@opensecond/client-kernel`).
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

All 12 built-in optional client features are extracted and consumed via a single 40-hex commit SHA
pin (`github:opensecond/extensions#<sha>&path:extensions/<name>/client`):

- **Shared / Desktop + Mobile:** `@opensecond/ext-focus` (Focus API client, shared helpers,
  generation-guarded room store, live-event refresh, `"work_strip.room_focus"` contribution
  point) and `@opensecond/ext-health` (Health API client, formatting helpers, summary store,
  live-event refresh, optional Apple Health lifecycle callbacks).
- **Desktop built-ins (`devDependencies`, Vite-bundled into `desktop-kernel-lazy`):**
  `@opensecond/ext-briefings`, `@opensecond/ext-memory`, `@opensecond/ext-perceive`,
  `@opensecond/ext-wake`, `@opensecond/ext-jisr`, and `@opensecond/ext-dark`.
- **Mobile optional features (`dependencies`):** `@opensecond/ext-diary`, `@opensecond/ext-ops`,
  `@opensecond/ext-cloud-vm`, and `@opensecond/ext-browser`.

### 3. Platform Host Adapters and Zero-Entry-JS-Bloat Integration

- **Desktop (`apps/desktop`):**
  - `src/plugins/kernelRef.ts` holds a zero-runtime-dependency reactive reference (type-only
    kernel imports) so `PluginSlot.tsx` and `workStripItems.ts` react to kernel updates without
    pulling `@opensecond/client-kernel`, `@opensecond/ext-focus`, or `@opensecond/ext-health`
    into the Entry JS bundle.
  - `src/plugins/kernel.ts` binds `HOST_HTTP_TOKEN` (`src/plugins/hostHttp.ts`),
    `HOST_STORAGE_TOKEN`, `HOST_NAVIGATION_TOKEN`, and `HOST_UI_TOKEN` (`HostUiBridge`), registers
    all 8 built-in Desktop extensions (`focus`, `health`, `briefings`, `memory`, `perceive`, `wake`,
    `jisr`, `dark`) with lazy slot loaders, syncs `state.plugins`, and forwards new `pluginEvents`
    across ring-buffer slices.
  - `src/plugins/registry.ts` retires all static built-in slot registrations
    (`registerBuiltInPluginSlots()` is a no-op with zero imports of built-in plugin folders),
    keeping `registerPluginSlotComponent` strictly for dynamic external plugins and tests.
  - `src/features/workStrip/workStripItems.ts` reads room Focus state purely through the
    `"work_strip.room_focus"` contribution point and returns `null` when absent.
  - `vite.config.ts` keeps `host.ts`, all `packages/ext-*/src/` modules, and extension summary
    caches inside `desktop-kernel-lazy` and keeps all extension packages in `devDependencies`
    (matching Electron bundling policy).
- **Mobile (`apps/mobile`):**
  - `src/plugins/kernel.ts` binds `HOST_HTTP_TOKEN` (over `OpenSecondHttp`), `HOST_STORAGE_TOKEN`,
    and `HOST_NAVIGATION_TOKEN`, and wires `onEventError`.
  - `src/plugins/PluginSlot.tsx` supports `bare` rendering for inline `<Section>` rows, paired
    with `SectionDynamic` and `SectionDivider` (`src/ui/Section.tsx`) so absent extensions leave
    no trailing hairline dividers.
  - `src/plugins/PluginRouteScreen.tsx` resolves extension routes dynamically with
    `PluginErrorBoundary` and a calm unavailable fallback; `RootStack.tsx` routes `Focus`,
    `Browser`, `LiveScreen`, `Diary`, `QuickNote`, and generic `ExtensionRoute` through it with
    zero static imports of those optional feature screens.
  - `SettingsGroupScreen.tsx` mounts `connections` and `devices` rows through `PluginSlot`
    without importing Focus or Health code.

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
- **Six declarative extension `./view` subpaths:** `ext-health`, `ext-briefings`, `ext-perceive`,
  `ext-wake`, `ext-jisr`, and `ext-dark` declare default `activationEvents` (overridable by host
  manifests) and export `./view` (`build*SettingsView` / `build*SidebarView` and
  `create<Name>DeclarativeViewProvider`) while remaining strictly pure (zero DOM, React, or Node).
- **Platform renderers & triggers:** Desktop (`apps/desktop/src/plugins/DeclarativeExtensionView.tsx`,
  kept out of Entry JS via type-only imports) and Mobile
  (`apps/mobile/src/plugins/DeclarativeExtensionView.tsx`, importing `@/ui/*` primitives directly)
  render all 8 node kinds and subscribe via `useSyncExternalStore`. `PluginSlot` (Desktop & Mobile)
  and `PluginRouteScreen` (Mobile) trigger `activateForEvent("onSlot:*")` /
  `activateForEvent("onRoute:*")` lazily on mount. Desktop's 5 simple built-in extension panels
  (`health`, `briefings`, `perceive`, `wake`, `jisr`) switch onto `<DeclarativeExtensionView>` +
  `registerLazyPlugin` with `activationEvents`, while `dark` remains slot-less (registering
  lifecycle/non-UI behavior without UI slots).

### 5. Mechanical Enforcement in CI

`packages/client-kernel/src/boundaries.test.ts` enforces:

1. `@opensecond/client-kernel/host` (including `HOST_UI_TOKEN` and `createNoopHostUi`, re-exported
   from `@opensecond/client-kernel/src/index.ts`), `@opensecond/client-kernel/perf`, and
   `@opensecond/client-kernel/ui` are exported and obey Layer 1 purity (zero Node, React, DOM,
   Electron, or Layer-2 imports).
2. All 20 `@opensecond/client-api/endpoints*` subpath exports (`./endpoints` plus the 19 domain
   facades `agents`, `approvals`, `auth`, `chat`, `devices`, `files`, `issues`, `notes`, `ops`,
   `plugins`, `providers`, `roomNotifications`, `scopes`, `sessions`, `settings`, `spaces`, `state`,
   `tasks`, `threads`) exist in `packages/client-api/package.json` with no unguarded
   `./endpoints/*` exports, resolve to `./src/endpoints/*.ts`, are reachable from `./endpoints`,
   and obey Layer 1 purity.
3. Shared headless view-models and tokens obey layer purity: Layer 0
   `@opensecond/content-core/{thumbHash,mentions,composer}` and `@opensecond/design-tokens` (`.`,
   `./colors`, `./spacing`, `./typography`, `./motion`) obey Layer 0 purity; Layer 2
   `@opensecond/client-sync/{needsViewModel,threadViewModel}` contain zero `node:*`, bare Node
   built-in, platform/Electron, React/DOM, `@opensecond/client-sync-node`, or DOM global leaks
   across their transitive local module graphs.
4. SDK prebuilt build-pipeline contracts across `@opensecond/api-types`, `@opensecond/design-tokens`,
   and `@opensecond/client-kernel`: `"files": ["dist"]`, `publishConfig.main` (`./dist/index.js`),
   `publishConfig.types` (`./dist/index.d.ts`), `publishConfig.exports` covering every live
   `exports` subpath with `{ types: "./dist/*.d.ts", import: "./dist/*.js" }`, `"build"` and
   `"check:build"` scripts (invoked by `"check"`), a `.gitignore` ignoring `dist/`, and
   extensionless relative imports in `src/` (zero `from "./...js"`) for React Native Metro
   compatibility.
5. Zero in-tree `packages/ext-*` directories remain; all 12 extensions in Desktop (`devDependencies`,
   never `dependencies`) and Mobile (`dependencies`) are pinned to the same 40-hex commit SHA of
   `github:opensecond/extensions#<sha>&path:extensions/<name>/client`. Every installed package under
   `node_modules/@opensecond/ext-*` resolves `.`, `./manifest`, `./api`, `./model`, `./store`, and
   `./plugin` (plus `./view` for the 6 declarative extensions) to existing `dist/*.js` and
   `dist/*.d.ts` files, importing only local `dist/` modules, `@opensecond/client-kernel`, or
   `@opensecond/api-types` (zero `apps/*`, sibling `ext-*`, `client-sync*`, `client-live*`,
   `client-api*`, platform packages, Node built-ins, or DOM globals).
6. Core-to-extension inversion guards: Desktop `src/features/**` never imports
   `@/plugins/focus` or `@/plugins/health`; Desktop `src/plugins/registry.ts` never imports any
   built-in plugin directory; Mobile `SettingsGroupScreen.tsx` never imports `@/features/focus`
   or `./HealthRow`; Mobile `RootStack.tsx` never imports `@/features/focus`, `@/features/diary`,
   `@/features/cloudVm`, or `@/features/browser`.

### 6. Extraction Status (`opensecond/extensions`)

All 12 built-in client extensions are extracted to standalone
[`https://github.com/opensecond/extensions`](https://github.com/opensecond/extensions) in VS Code's
vertical layout (`extensions/<name>/client/`, reserving `extensions/<name>/server/` for future
server plugins):

1. **[Completed]** All 12 built-in optional client features are migrated off static slot
   registries and static optional `RootStack` imports onto `@opensecond/client-kernel/host`.
2. **[Completed]** `@opensecond/client-kernel/ui` declarative UI schema, VS Code-style
   `activationEvents`, and Layer 0 `@opensecond/design-tokens` are implemented and verified with
   platform `<DeclarativeExtensionView>` renderers and `./view` builders across the 6 simple
   extensions (`ext-health`, `ext-briefings`, `ext-perceive`, `ext-wake`, `ext-jisr`, `ext-dark`);
   Desktop's 5 simple built-in panels (`health`, `briefings`, `perceive`, `wake`, `jisr`) run on
   `<DeclarativeExtensionView>` + `registerLazyPlugin` with `activationEvents`, with `dark`
   remaining slot-less.
3. **[Completed]** All 12 client extensions ship prebuilt ESM (`dist/*.js`) and TypeScript
   declarations (`dist/*.d.ts`) from `opensecond/extensions` with hermetic CI checks (`build`,
   `typecheck`, `lint`, `format:check`, `test`, `check:dist`), consumed in `opensecond/opensecond`
   via a single 40-hex commit SHA pin with zero install scripts.
4. **Next:** With `HOST_UI_TOKEN` (`HostUiBridge` + `createNoopHostUi()`) and the SDK
   `publishConfig`/`check:build` pipelines in place across `@opensecond/api-types`,
   `@opensecond/design-tokens`, and `@opensecond/client-kernel`, colocate rich custom UI (`focus`,
   `diary`, `cloud-vm`, `browser`, `ops`, `memory` cognition) inside `opensecond/extensions` so
   removing one extension folder removes 100% of its logic and UI.

## Consequences

- Optional features can be added, iterated on, disabled by server state, or completely removed
  via `unregisterPlugin` / package removal without modifying core Desktop or Mobile shells.
- Desktop Entry JS gains zero bytes from the Host SDK or migrated extensions; everything stays
  in lazy chunks (`desktop-kernel-lazy` and dynamic slot imports).
- Shared extension logic (`@opensecond/ext-focus`, `@opensecond/ext-health`) eliminates
  duplicated formatting, API paths, and cache state across Desktop and Mobile.
- CI mechanically blocks future `ext-*` leaks and core-to-extension imports.
