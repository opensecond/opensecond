# 0049. Client Microkernel and Modular TypeScript Packages

- Status: Accepted
- Date: 2026-12-25
- Builds on: [ADR 0040](0040-electron-desktop-and-design-system.md) (Electron desktop and design
  system), [ADR 0042](0042-microkernel-plugin-architecture.md) (Rust microkernel and built-in
  plugin boundaries), [ADR 0048](0048-local-first-mirror-and-5g-transport.md) (local-first SQLite
  mirror, cursor delta sync, and low-bandwidth cellular transport)

## Context

The Rust backend strictly separates zero-I/O domain logic (`opensecond-core`), a thin kernel host
(`opensecond-server`), and isolated vertical plugins (`plugins/*`), enforced in CI by
`workspace_boundaries`.

By contrast, the TypeScript client apps have grown into large monolithic trees:

- `apps/mobile/src` spans ~96,000 non-test LOC across `features/` (~65k), `ui/` (~7.4k),
  `state/` (~6.6k), `api/` (~3.4k), `mirror/` (~3.3k), and `sync/` (~2.6k), with single files
  exceeding 1,200–1,880 lines (`state/queries.ts`, `mirror/mirrorDb.ts`,
  `features/chat/ChatScreen.tsx`, `sync/syncEngine.ts`).
- `apps/desktop/src` spans ~124,000 non-test LOC (`features/` ~98k, `design-system/` ~7.5k,
  `state/` ~7.1k, `plugins/` ~4.0k, `api/` ~3.8k).
- Pure content parsing (`markdownParse`, `streamingMarkdownParse`, `latexAst`, `mathLayout`,
  `mathDelimiters`) lived inside `apps/mobile/src/ui/` instead of a reusable shared package.
- Desktop already had a minimal lazy slot registry (`apps/desktop/src/plugins/registry.ts`), while
  Mobile had no plugin registry, no formal service-token boundary, and no automated CI check
  preventing cross-layer imports.
- Shipping low-bandwidth 4G/5G improvements (`Noise_IK` 0-RTT resumption, 2-phase `/api/sync`
  bootstrap, single multiplexed SSE, async bulk SQLite writes, resumable chunked uploads, FTS5
  search, and native QUIC/WebTransport) cleanly on top of the current layout would further tangle
  the monoliths.

## Decision

Mirror the Rust microkernel topology across the pnpm TypeScript workspace using three strict layers:

### Layer 0 — Pure Zero-I/O Packages

Pure TypeScript modules compatible with React Native Hermes, browsers, Electron renderers, and
Node (no React, React Native, Expo, Electron, or Node I/O imports):

- `@opensecond/api-types` — generated wire contract from OpenAPI.
- `@opensecond/connect` — transport racing, sealed Noise protocol, Yamux multiplexing, route state
  machine, and compression hooks.
- `@opensecond/design-tokens` — semantic design tokens.
- `@opensecond/bot-icons` — bot icon designs, cast definitions, and motion primitives.
- `@opensecond/tool-lines` — structured tool-line formatting.
- `@opensecond/content-core` — pure markdown parser + bounded LRU AST cache, streaming tail
  balancer, math delimiter scanner, LaTeX AST parser, and SVG math layout engine.

### Layer 1 — Domain-Neutral Client Kernel (Shared by Mobile and Desktop)

Framework-neutral runtime orchestration shared across clients:

- `@opensecond/client-kernel` — manifest schema validation, typed service DI tokens,
  dependency-ordered plugin registration, enable/disable toggles, slot resolution by priority,
  fault-isolated lifecycle dispatch (`boot`, `foreground`, `background`, `network_change`,
  `server_change`, `sign_out`), and `subscribe`/`getVersion` reactivity compatible with
  `useSyncExternalStore`.
- `@opensecond/client-sync` — modular SQLite mirror stores (one file per table group instead of a
  monolithic store), 2-phase bootstrap, single multiplexed SSE stream with `focusRoom` updates,
  durable FIFO outbox, network-aware prefetch, and FTS5 message search.
- `@opensecond/client-api` — shared HTTP, SSE, resumable upload, and optional request-body
  compression client implementing the server contract once for Mobile and Desktop.

### Layer 2 — Thin Platform Shells and Isolated Feature Plugins

- `apps/mobile` and `apps/desktop` supply only native platform adapters (Expo SQLite, Nitro
  crypto/compression/QUIC, push extensions, camera/media, Electron IPC) and shell chrome.
- Vertical domain features (`chat`, `rooms`, `threads`, `needs-you`, `diary`, `health`, `focus`,
  `ops`, `cloud-vm`, `browser`, etc.) register through `@opensecond/client-kernel` manifests and UI
  slots without importing sibling plugins directly.

## Enforced Boundary Rules

`packages/client-kernel/src/boundaries.test.ts` runs as part of `pnpm -r --if-present run check` in
CI and fails on any violation across non-test source files:

1. Pure packages (`api-types`, `bot-icons`, `connect`, `content-core`, `client-api`,
   `client-kernel`, `client-sync`, `design-tokens`, `tool-lines`) must never import `react-native`,
   `expo`, `expo-*`, `electron`, `apps/*`, or Node I/O modules (`node:fs`, `node:path`, `node:net`,
   `node:http`, `node:https`, `node:child_process`, `node:sqlite`).
2. `@opensecond/content-core` must never import `@opensecond/client-kernel` or
   `@opensecond/connect`.
3. `@opensecond/client-kernel`, `@opensecond/client-sync`, and `@opensecond/client-api` must never
   import `react`, `react-dom`, `react-native`, `expo`, `expo-*`, `electron`, Node built-ins, or
   any app code.
4. Desktop plugins under `apps/desktop/src/plugins/<plugin>/` and Mobile plugins under
   `apps/mobile/src/plugins/<plugin>/` must never import directly from a sibling plugin in the same
   app.

## Incremental Rollout

Rather than a risky flag-day rewrite, extraction proceeds in focused strangler-fig slices paired
with low-bandwidth 4G/5G performance upgrades:

- **Slice 0 (this ADR):** Add `@opensecond/client-kernel` with CI boundary tests, extract
  `@opensecond/content-core` from `apps/mobile/src/ui/`, and leave thin compatibility shims in
  `apps/mobile/src/ui/`.
- **Slice 1:** Server low-bandwidth foundation — lossy WebP thumbnails, `immutable` upload cache
  headers, image dimensions and ThumbHash metadata, 2-phase `/api/sync` bootstrap with folded
  agent/group summaries, multiplexed SSE `focusRoom` coalescing, large-frame SSE zstd compression,
  and request decompression.
- **Slice 2:** Extract `@opensecond/client-sync` — split `mirrorDb.ts` into single-responsibility
  store modules, add async bulk writes + FTS5 + SQLite tuning pragmas, adopt 2-phase bootstrap,
  single multiplexed SSE, network-aware prefetch, and retire `/api/state` on delta-capable servers.
- **Slice 3:** Wire `Noise_IK` 0-RTT persistence/early data, RTT-adaptive liveness/probe timeouts,
  on-device photo resize/compression, and chunked resumable relay uploads.
- **Slice 4:** Migrate remaining mobile `FlatList`/`SectionList` screens to `FlashList`, move
  animated bot frames to Reanimated UI-thread worklets, and expand optimistic outbox actions.
- **Slice 5:** Migrate Mobile features onto `@opensecond/client-kernel` plugins, extract shared
  `@opensecond/client-api`, and wire native HTTP/3 QUIC/WebTransport and push pre-hydration bridges.

## Implementation Status

All rollout slices (0–5C) and Server/Client Wave 2 wiring are implemented and active on `main`:

- **Slice 0:** `@opensecond/client-kernel`, `@opensecond/content-core`, and CI boundary tests.
- **Slice 1:** Server low-bandwidth foundation (lossy WebP thumbnails, `immutable` upload caching,
  image dimensions/ThumbHash, 2-phase `/api/sync`, multiplexed SSE `focusRoom`, and compression).
- **Slice 2:** `@opensecond/client-sync` modular SQLite mirror stores, async bulk writes, FTS5
  search, 2-phase bootstrap, single multiplexed Home SSE, and network-aware prefetch.
- **Slice 3:** `Noise_IK` 0-RTT resumption, RTT-adaptive liveness/probe timeouts, on-device photo
  resize/compression, and chunked resumable relay uploads.
- **Slice 4:** Mobile `FlashList` migrations, Reanimated UI-thread bot animations, and expanded
  optimistic outbox actions.
- **Slice 5A:** Mobile microkernel plugin host and 12 isolated feature plugins with sibling import
  boundary enforcement.
- **Slice 5B:** Shared `@opensecond/client-api` wire client adopted by Mobile and Desktop.
- **Slice 5C:** Native HTTP/3 QUIC/WebTransport bridge and iOS Notification Service Extension push
  pre-hydration staging.
- **Wave 2 Wiring:** Folded `/api/sync?includeSummaries=true` summaries with `idlePrefetch` N+1
  skip, per-frame `?sseCompress=zstd` SSE decompression, static Zstd dictionary `v1` negotiation
  (`X-OpenSecond-Zstd-Dict: v1`), cold-start and foreground push pre-hydration drain, and full Layer
  0/1 boundary checks including `@opensecond/client-api`.

## Consequences

- Shared logic (`content-core`, `client-kernel`, and upcoming `client-sync` / `client-api`) compiles
  and tests in isolation under pure Node without React Native or Electron overhead.
- Plugin errors are contained to the failing plugin during lifecycle dispatch rather than breaking
  sibling features or app startup.
- Thin re-export shims keep migrations incremental with zero big-bang import churn across feature
  screens.
- Boundary regressions fail fast in CI instead of accumulating silently.
