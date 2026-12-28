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
  `createNamespacedStorage` isolating keys under `ext:<pluginId>:`), and `HOST_NAVIGATION_TOKEN`
  (`HostNavigation`).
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

### 2. Self-Contained Vertical-Slice Extension Packages (`packages/ext-*`)

Model each optional client feature as a standalone workspace package under `packages/ext-*`
exposing `.`, `./manifest`, `./api`, `./model`, `./store`, and `./plugin`, depending **only** on
`@opensecond/client-kernel` and `@opensecond/api-types`.

All 12 built-in optional client features are migrated as isolated vertical-slice packages:

- **Shared / Desktop + Mobile:** `@opensecond/ext-focus` (Focus API client, shared helpers,
  generation-guarded room store, live-event refresh, `"work_strip.room_focus"` contribution
  point) and `@opensecond/ext-health` (Health API client, formatting helpers, summary store,
  live-event refresh, optional Apple Health lifecycle callbacks).
- **Desktop built-ins:** `@opensecond/ext-briefings`, `@opensecond/ext-memory`,
  `@opensecond/ext-perceive`, `@opensecond/ext-wake`, `@opensecond/ext-jisr`, and
  `@opensecond/ext-dark`.
- **Mobile optional features:** `@opensecond/ext-diary`, `@opensecond/ext-ops`,
  `@opensecond/ext-cloud-vm`, and `@opensecond/ext-browser`.

### 3. Platform Host Adapters and Zero-Entry-JS-Bloat Integration

- **Desktop (`apps/desktop`):**
  - `src/plugins/kernelRef.ts` holds a zero-runtime-dependency reactive reference (type-only
    kernel imports) so `PluginSlot.tsx` and `workStripItems.ts` react to kernel updates without
    pulling `@opensecond/client-kernel`, `@opensecond/ext-focus`, or `@opensecond/ext-health`
    into the Entry JS bundle.
  - `src/plugins/kernel.ts` binds `HOST_HTTP_TOKEN` (`src/plugins/hostHttp.ts`),
    `HOST_STORAGE_TOKEN`, and `HOST_NAVIGATION_TOKEN`, registers all 8 built-in Desktop
    extensions (`focus`, `health`, `briefings`, `memory`, `perceive`, `wake`, `jisr`, `dark`)
    with lazy slot loaders, syncs `state.plugins`, and forwards new `pluginEvents` across
    ring-buffer slices.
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

### 4. Mechanical Enforcement in CI

`packages/client-kernel/src/boundaries.test.ts` enforces:

1. `@opensecond/client-kernel/host` is exported and obeys Layer 1 purity (zero Node, React, DOM,
   Electron, or Layer-2 imports).
2. All 12 `packages/ext-*` directories (`ext-briefings`, `ext-browser`, `ext-cloud-vm`, `ext-dark`,
   `ext-diary`, `ext-focus`, `ext-health`, `ext-jisr`, `ext-memory`, `ext-ops`, `ext-perceive`,
   `ext-wake`) export `.`, `./manifest`, `./api`, `./model`, `./store`, and `./plugin`, and
   import only local modules within `src/`, `@opensecond/client-kernel`, or `@opensecond/api-types`
   (no `apps/*`, sibling `ext-*`, `client-sync*`, `client-live*`, `client-api*`, platform
   packages, Node built-ins, or DOM globals).
3. Core-to-extension inversion guards: Desktop `src/features/**` never imports
   `@/plugins/focus` or `@/plugins/health`; Desktop `src/plugins/registry.ts` never imports any
   built-in plugin directory; Mobile `SettingsGroupScreen.tsx` never imports `@/features/focus`
   or `./HealthRow`; Mobile `RootStack.tsx` never imports `@/features/focus`, `@/features/diary`,
   `@/features/cloudVm`, or `@/features/browser`.

### 5. Extraction Readiness (`opensecond/extensions`)

Moving extensions into a standalone full-stack vertical `opensecond/extensions` repository
(`<name>/client/` now, optional `<name>/server/` later, mirroring VS Code and
`opensecond/connectors`) is ready once:

1. **[Completed]** All 12 built-in optional client features are migrated off static slot
   registries and static optional `RootStack` imports onto `@opensecond/client-kernel/host`.
2. `@opensecond/client-kernel` (including `./host` and planned `./ui` declarative schema plus
   `activationEvents`), `@opensecond/design-tokens`, and `@opensecond/api-types` expose stable
   versioned `.d.ts` + ESM artifacts.
3. Simple settings/sidebar extensions (`health`, `briefings`, `perceive`, `wake`, `jisr`, `dark`)
   adopt the declarative UI schema rendered once per shell, while rich custom extensions (`focus`,
   `diary`, `cloud-vm`, `browser`, `ops`, `memory` cognition) colocate their platform views
   inside their extension package so deleting one folder removes 100% of logic and UI.
4. Each extension package executes its unit and contract tests hermetically outside the
   monorepo.

## Consequences

- Optional features can be added, iterated on, disabled by server state, or completely removed
  via `unregisterPlugin` / package removal without modifying core Desktop or Mobile shells.
- Desktop Entry JS gains zero bytes from the Host SDK or migrated extensions; everything stays
  in lazy chunks (`desktop-kernel-lazy` and dynamic slot imports).
- Shared extension logic (`@opensecond/ext-focus`, `@opensecond/ext-health`) eliminates
  duplicated formatting, API paths, and cache state across Desktop and Mobile.
- CI mechanically blocks future `ext-*` leaks and core-to-extension imports.
