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
  // Tightened after Phase 4 Empty Core extracted Bots & Teammates + Hair Bot icons into the lazy `@opensecond/ext-agents/desktop` chunk (`ext-agents-desktop`), reducing Entry JS from 461.1/135.8 KiB to 420.2/123.1 KiB (+~19 KiB raw / ~8 KiB gzip headroom for CI zlib delta).
  entryJsRawBytes: 450_000,
  entryJsGzipBytes: 134_000,
  // Tightened after moving teammates.css + multiAgent.css into the lazy `ext-agents-desktop` CSS chunk (109.4/18.8 KiB).
  entryCssRawBytes: 118_000,
  entryCssGzipBytes: 20_500,
  // All renderer assets including the standalone inline-styled colocated `@opensecond/ext-*/desktop` lazy chunks, lazy Phase 5 drop-in runtime extension loader, unified list / provider glyph, lazy ModelPicker + AddModelsDialog + NewThreadView, lazy chat dialogs, lazy chat motions / Slices, lazy Phase 3 mentions/blocks, lazy Phase 5 send-options/pull-back chunks, and client-kernel extension sockets (+headroom for Ubuntu CI zlib delta; tightened again after tasks UI extraction).
  totalRendererRawBytes: 4_360_000,
  totalRendererGzipBytes: 1_550_000,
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
