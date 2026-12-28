import { readdirSync, readFileSync, statSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { gzipSync } from "node:zlib";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const DIST_DIR = path.join(ROOT, "dist");
const RENDERER_DIR = path.join(DIST_DIR, "renderer");
const MAIN_BUNDLE = path.join(DIST_DIR, "main", "index.cjs");
const PRELOAD_BUNDLE = path.join(DIST_DIR, "preload", "index.cjs");

const BUDGETS = {
  // Always-on sidebar teammate rings, # issues GroupAvatar ring & header [Board | Chat] switch, work-items API client wiring, Report to Ops v2, message menu wiring, inline one-line mention tags, 4-state failover, shared ring story text cleaning, parent-chat timeline ask-dedup & attachment fold detection, Wave 2B mirror hydration / shared @opensecond/client-live wiring, Wave 2A shared failover/perf/placeholder wiring, Wave 3B multiplexed Home SSE focus switching, 0ms optimistic send/dedup reconciliation, and reconnect auto-retry (`home-live-lazy` and `desktop-kernel-lazy` stay lazy), and PR 2 Wave 2B Core 5 shared REST clients, media-cache renderer wiring, per-room scroll/unread divider memory, and lazy `onSlot:*` activation (+4.3 KiB gzip headroom for Ubuntu CI zlib delta).
  entryJsRawBytes: 855_000,
  entryJsGzipBytes: 259_000,
  // Tailwind utilities for Report to Ops v2 chips/cards and ring/popover styles.
  entryCssRawBytes: 124_000,
  entryCssGzipBytes: 21_500,
  // W3–W8 pages, lazy Cloud VM Live Screen viewer chunk, composer image preview lightbox, calm waiting/Thinking sheet motion, inline decision cards, Hair Bot thinking animation, lazy Report to Ops v2 dialog, cards, shared digest, and offline outbox/review, lazy Rings & Issues popover/blocks/dialogs, lazy Issues PR 5 Board/Detail/Older/Report views, inline one-line mention tags, Report to Ops design parity, live-truth Paused ring/issue states, 4-state slow-connection failover handling, shared ring story text cleaning, lazy parent-chat thread updates, 1:1 direct-chat live token streaming, lazy Wave 2B SQLite mirror projection + room preloader chunk (`mirror-sync-lazy`), Wave 1D bulk top-N hydration, bounded RAM LRU, legacy migration, and FTS5 Spotlight search, Wave 2A shared failover machine, passive client perf spans, and lazy `thumbhash-lazy` chunk (4.6 KiB), Wave 3B lazy `desktop-kernel-lazy` and `home-live-lazy` (9.7 KiB raw / 3.3 KiB gzip) chunks, Wave 3A extension host SDK + migrated `ext-focus` / `ext-health` inside lazy `desktop-kernel-lazy`, Wave 2A migration of remaining built-in extensions (`briefings`, `memory`, `perceive`, `wake`, `jisr`, `dark`) inside lazy `desktop-kernel-lazy` (59.7 kB raw / 15.4 kB gzip), PR 2 Wave 2B Core 5 shared REST clients, media-cache renderer wiring, per-room scroll/unread divider memory, and lazy `onSlot:*` activation, plus Desktop convergence (lazy `<DeclarativeExtensionView>` panels with `registerLazyPlugin`, `desktopPerf` Diagnostics card, durable SQLite outbox wiring, and remaining shared REST/view-model delegation; +4.9 KiB gzip headroom for Ubuntu CI zlib delta).
  totalRendererRawBytes: 4_105_000,
  totalRendererGzipBytes: 1_456_000,
  mainRawBytes: 140_000,
  preloadRawBytes: 16_000,
};

function walkFiles(dir) {
  const results = [];
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      results.push(...walkFiles(full));
    } else if (entry.isFile()) {
      results.push(full);
    }
  }
  return results;
}

function formatKiB(bytes) {
  return `${(bytes / 1024).toFixed(1)} KiB`;
}

function assertBudget(label, actual, limit) {
  const status = actual <= limit ? "OK" : "OVER";
  console.log(`[size-budget] ${status.padEnd(4)} ${label.padEnd(28)} ${formatKiB(actual).padStart(10)} / ${formatKiB(limit)}`);
  return actual <= limit;
}

const allDistFiles = walkFiles(DIST_DIR);
const sourceMaps = allDistFiles.filter((file) => file.endsWith(".map"));
if (sourceMaps.length > 0) {
  console.error(`[size-budget] FAIL source maps must not be emitted in dist/: ${sourceMaps.join(", ")}`);
  process.exit(1);
}

const rendererFiles = walkFiles(RENDERER_DIR);
let totalRendererRawBytes = 0;
let totalRendererGzipBytes = 0;
let entryJsRawBytes = 0;
let entryJsGzipBytes = 0;
let entryCssRawBytes = 0;
let entryCssGzipBytes = 0;

for (const file of rendererFiles) {
  const bytes = readFileSync(file);
  const gzipBytes = gzipSync(bytes).length;
  totalRendererRawBytes += bytes.length;
  totalRendererGzipBytes += gzipBytes;
  const rel = path.relative(RENDERER_DIR, file).replace(/\\/g, "/");
  if (rel.startsWith("assets/index-") && rel.endsWith(".js")) {
    entryJsRawBytes += bytes.length;
    entryJsGzipBytes += gzipBytes;
  }
  if (rel.startsWith("assets/index-") && rel.endsWith(".css")) {
    entryCssRawBytes += bytes.length;
    entryCssGzipBytes += gzipBytes;
  }
}

if (entryJsRawBytes === 0 || entryCssRawBytes === 0) {
  console.error("[size-budget] FAIL missing entry JS/CSS in dist/renderer/assets/");
  process.exit(1);
}

const mainRawBytes = statSync(MAIN_BUNDLE).size;
const preloadRawBytes = statSync(PRELOAD_BUNDLE).size;

const checks = [
  assertBudget("Entry JS (raw)", entryJsRawBytes, BUDGETS.entryJsRawBytes),
  assertBudget("Entry JS (gzip)", entryJsGzipBytes, BUDGETS.entryJsGzipBytes),
  assertBudget("Entry CSS (raw)", entryCssRawBytes, BUDGETS.entryCssRawBytes),
  assertBudget("Entry CSS (gzip)", entryCssGzipBytes, BUDGETS.entryCssGzipBytes),
  assertBudget("Total renderer (raw)", totalRendererRawBytes, BUDGETS.totalRendererRawBytes),
  assertBudget("Total renderer (gzip)", totalRendererGzipBytes, BUDGETS.totalRendererGzipBytes),
  assertBudget("Main bundle (.cjs)", mainRawBytes, BUDGETS.mainRawBytes),
  assertBudget("Preload bundle (.cjs)", preloadRawBytes, BUDGETS.preloadRawBytes),
];

if (checks.some((ok) => !ok)) {
  console.error("[size-budget] FAIL bundle exceeded size budget");
  process.exit(1);
}

console.log(`[size-budget] PASS (${rendererFiles.length} renderer assets, 0 source maps)`);
