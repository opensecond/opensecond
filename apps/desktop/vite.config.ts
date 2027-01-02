import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig, type Plugin } from "vite";

const VIRTUAL_PHOSPHOR_HELPER = "virtual:phosphor-path";
const RESOLVED_PHOSPHOR_HELPER = "\0virtual:phosphor-path";
const PHOSPHOR_DEF_RE = /@phosphor-icons[\\/]react[\\/]dist[\\/]defs[\\/][^\\/]+\.es\.js$/;
const PHOSPHOR_CSR_RE = /@phosphor-icons[\\/]react[\\/]dist[\\/]csr[\\/](?!index\.es\.js$)[^\\/]+\.es\.js$/;
const KEPT_WEIGHTS = ["regular", "duotone", "fill", "bold"] as const;
const ICON_SOURCE = fileURLToPath(new URL("./src/design-system/primitives/Icon.tsx", import.meta.url));

/**
 * Reads which Phosphor defs keep their fill and bold paths from FILL_WEIGHT_ICONS / BOLD_WEIGHT_ICONS in Icon.tsx,
 * mapped through ICON_MAP and its imports to def names. Fails the build rather than guess.
 */
function readSparseWeightDefs(): { fill: Set<string>; bold: Set<string> } {
  const source = readFileSync(ICON_SOURCE, "utf8");
  const defByComponent = new Map(
    [...source.matchAll(/import \{ (\w+) \} from "@phosphor-icons\/react\/dist\/csr\/(\w+)";/g)].map((m) => [m[1], m[2]]),
  );
  const componentByName = new Map(
    [...source.matchAll(/^ {2}(?:"([\w-]+)"|([\w]+)): \{ component: (\w+)/gm)].map((m) => [m[1] ?? m[2], m[3]]),
  );
  const defsFor = (listName: string) => {
    const list = new RegExp(`export const ${listName} = \\[([^\\]]*)\\]`).exec(source)?.[1];
    if (list === undefined) throw new Error(`[phosphor] ${listName} not found in Icon.tsx`);
    return new Set(
      [...list.matchAll(/"([\w-]+)"/g)].map(([, name]) => {
        const def = defByComponent.get(componentByName.get(name) ?? "");
        if (!def) throw new Error(`[phosphor] ${listName}: no Phosphor def for "${name}"`);
        return def;
      }),
    );
  };
  return { fill: defsFor("FILL_WEIGHT_ICONS"), bold: defsFor("BOLD_WEIGHT_ICONS") };
}

interface ParsedPath {
  d: string;
  opacity?: string;
}

function parseWeightPaths(body: string): ParsedPath[] | null {
  const elements = [...body.matchAll(/createElement\(\s*"([^"]+)"\s*,\s*\{([^}]*)\}\s*\)/g)];
  if (elements.length === 0) return null;

  const paths: ParsedPath[] = [];
  for (const el of elements) {
    const tag = el[1];
    const props = el[2];
    if (tag !== "path" || props === undefined) return null;

    const dMatch = /\bd:\s*"([^"]+)"/.exec(props);
    if (!dMatch?.[1]) return null;

    const opacityMatch = /\bopacity:\s*"([^"]+)"/.exec(props);
    const leftover = props.replace(/\b(?:d|opacity):\s*"[^"]*"\s*,?\s*/g, "").trim();
    if (leftover !== "") return null;

    paths.push(opacityMatch?.[1] ? { d: dMatch[1], opacity: opacityMatch[1] } : { d: dMatch[1] });
  }
  return paths;
}

function pathCall(p: ParsedPath): string {
  return p.opacity ? `/* @__PURE__ */ P(${JSON.stringify(p.d)},${JSON.stringify(p.opacity)})` : `/* @__PURE__ */ P(${JSON.stringify(p.d)})`;
}

function formatWeightExpr(paths: ParsedPath[], sharedRegD?: string): string {
  const calls = paths.map((p) => (sharedRegD && !p.opacity && p.d === sharedRegD ? "r" : pathCall(p)));
  const first = calls[0];
  if (calls.length === 1 && first !== undefined) return first;
  return `/* @__PURE__ */ M(${calls.join(",")})`;
}

/**
 * Strips unused thin/light weights, keeps fill/bold paths only for icons Icon.tsx lists for them (others fall back
 * to regular), and deduplicates shared regular/duotone paths in Phosphor icon definitions.
 */
function phosphorCompactDefsPlugin(): Plugin {
  let sparse: ReturnType<typeof readSparseWeightDefs> | undefined;
  return {
    name: "opensecond-phosphor-compact-defs",
    buildStart() {
      sparse = readSparseWeightDefs();
      this.addWatchFile(ICON_SOURCE);
    },
    resolveId(id) {
      if (id === VIRTUAL_PHOSPHOR_HELPER) return RESOLVED_PHOSPHOR_HELPER;
      return null;
    },
    load(id) {
      if (id !== RESOLVED_PHOSPHOR_HELPER) return null;
      return [
        'import { createElement, forwardRef, Fragment } from "react";',
        'export const P = (d, opacity) => createElement("path", opacity ? { d, opacity } : { d });',
        "export const M = (...els) => createElement(Fragment, null, ...els);",
        'export const D = (r, d, f, b) => ({ get: (w) => (w === "duotone" ? d : w === "fill" ? (f ?? r) : w === "bold" ? (b ?? r) : w === "regular" ? r : undefined) });',
        "export const I = (B, weights) => forwardRef((props, ref) => createElement(B, { ref, ...props, weights }));",
      ].join("\n");
    },
    transform(code, id) {
      if (PHOSPHOR_CSR_RE.test(id)) {
        const defMatch = /import\s+\w+\s+from\s+"(\.\.\/defs\/[^"]+\.es\.js)"/.exec(code);
        const expMatch = /export\s*\{([\s\S]*?)\}\s*;/.exec(code);
        const aliases = expMatch?.[1] ? [...expMatch[1].matchAll(/\w+\s+as\s+(\w+)/g)].map((m) => m[1]) : [];
        if (defMatch?.[1] && aliases.length > 0 && code.includes("../lib/IconBase.es.js")) {
          return {
            code: [
              'import B from "../lib/IconBase.es.js";',
              `import w from ${JSON.stringify(defMatch[1])};`,
              `import { I } from "${VIRTUAL_PHOSPHOR_HELPER}";`,
              "const c = /* @__PURE__ */ I(B, w);",
              `export { ${aliases.map((a) => `c as ${a}`).join(", ")} };`,
            ].join("\n"),
            map: null,
          };
        }
        return null;
      }

      if (!PHOSPHOR_DEF_RE.test(id)) return null;

      const weightMap = new Map<string, ParsedPath[]>();
      const entryRe = /\[\s*"(bold|duotone|fill|light|regular|thin)"\s*,([\s\S]*?)\n\s*\]/g;
      for (const match of code.matchAll(entryRe)) {
        const weight = match[1];
        const body = match[2];
        if (!weight || body === undefined) continue;
        if (!KEPT_WEIGHTS.includes(weight as (typeof KEPT_WEIGHTS)[number])) continue;
        const parsed = parseWeightPaths(body);
        if (!parsed) return null;
        weightMap.set(weight, parsed);
      }

      if (weightMap.size !== KEPT_WEIGHTS.length) return null;

      const regPaths = weightMap.get("regular");
      const duoPaths = weightMap.get("duotone");
      if (!regPaths || !duoPaths) return null;

      const firstReg = regPaths[0];
      const canHoistReg =
        regPaths.length === 1 &&
        firstReg !== undefined &&
        firstReg.opacity === undefined &&
        duoPaths.some((p) => p.opacity === undefined && p.d === firstReg.d);

      const sharedRegD = canHoistReg ? firstReg.d : undefined;
      const defName = /([^\\/]+)\.es\.js$/.exec(id)?.[1] ?? "";
      sparse ??= readSparseWeightDefs();
      const args = KEPT_WEIGHTS.map((w) => {
        if ((w === "fill" && !sparse!.fill.has(defName)) || (w === "bold" && !sparse!.bold.has(defName))) return "void 0";
        const paths = weightMap.get(w)!;
        return w === "regular" && canHoistReg ? "r" : formatWeightExpr(paths, w === "duotone" ? sharedRegD : undefined);
      }).join(",");

      const lines = [`import { D, P, M } from "${VIRTUAL_PHOSPHOR_HELPER}";`];
      if (canHoistReg && firstReg !== undefined) {
        lines.push(`const r = ${pathCall(firstReg)};`);
      }
      lines.push(`export default /* @__PURE__ */ D(${args});`);

      return { code: lines.join("\n"), map: null };
    },
  };
}

/** Strips legacy `.woff` and `.ttf` sources from KaTeX CSS so Electron bundles only compact `.woff2` fonts locally. */
function katexWoff2OnlyPlugin(): Plugin {
  const katexCssRe = /katex[\\/]dist[\\/]katex(?:\.min)?\.css$/;
  const legacyFontSrcRe = /,?\s*url\([^)]+\.(?:woff|ttf)\)\s*format\(["'](?:woff|truetype)["']\)/g;
  return {
    name: "opensecond-katex-woff2-only",
    enforce: "pre",
    transform(code, id) {
      if (!katexCssRe.test(id)) return null;
      return { code: code.replace(legacyFontSrcRe, ""), map: null };
    },
  };
}

export default defineConfig({
  base: "./",
  esbuild: { target: "es2022", legalComments: "none" },
  plugins: [react(), tailwindcss(), phosphorCompactDefsPlugin(), katexWoff2OnlyPlugin()],
  resolve: {
    alias: {
      "@": fileURLToPath(new URL("./src", import.meta.url)),
    },
  },
  build: {
    outDir: "dist/renderer",
    target: "es2022",
    emptyOutDir: true,
    sourcemap: false,
    // Terser shrinks the renderer about 1% more than esbuild's minifier after gzip, which keeps it inside its size budget.
    minify: "terser",
    terserOptions: { compress: { passes: 2 }, format: { comments: false } },
    // The app loads its chunks from disk: preloading a lazy chunk's imports ahead buys nothing, and the
    // preload lists and polyfill cost bundle size.
    modulePreload: false,
    assetsInlineLimit: (filePath) => (filePath.endsWith(".woff2") ? false : undefined),
    rollupOptions: {
      output: {
        // Fold tiny chunks for gzip efficiency without folding lazy dialogs and secondary views back into the entry
        // chunk, and skip hoisting a lazy chunk's transitive imports into the entry.
        experimentalMinChunkSize: 22_000,
        hoistTransitiveImports: false,
        onlyExplicitManualChunks: true,
        manualChunks(id) {
          if (id.includes("node_modules/@phosphor-icons/") || id.includes("virtual:phosphor-path")) return "vendor-icons";
          if (id.includes("node_modules/katex/")) return "vendor-katex";
          if (id.includes("node_modules/marked/")) return "vendor-markdown";
          if (
            id.includes("commonjsHelpers") ||
            id.includes("node_modules/react/") ||
            id.includes("node_modules/react-dom/") ||
            id.includes("node_modules/scheduler/") ||
            id.includes("node_modules/zustand/")
          ) {
            return "vendor-react";
          }
          if (
            /[\\/]src[\\/]features[\\/]chat[\\/](?:ReportToOpsDialog\.tsx|OpsReportReceiptPill\.tsx|opsTelemetry\.ts|opsFormatting\.ts|opsOutboxDrain\.ts)$/.test(
              id,
            ) ||
            /[\\/]packages[\\/]connect[\\/]src[\\/]opsDigest\.ts$/.test(id) ||
            /[\\/]@opensecond[\\/]ext-ops[\\/]dist[\\/](?:desktop[\\/]|api\.js$)/.test(id)
          ) {
            return "ops-report-dialog";
          }
          if (
            /[\\/]@opensecond[\\/]ext-agents[\\/]dist[\\/](?:desktop|icons)[\\/]/.test(id) ||
            /[\\/]src[\\/]plugins[\\/]agents[\\/]desktopHostBridge\.tsx$/.test(id)
          ) {
            return "ext-agents-desktop";
          }
          if (/[\\/]@opensecond[\\/]ext-focus[\\/]dist[\\/]desktop[\\/]/.test(id)) return "ext-focus-desktop";
          if (/[\\/]@opensecond[\\/]ext-memory[\\/]dist[\\/]desktop[\\/]/.test(id)) return "ext-memory-desktop";
          if (/[\\/]@opensecond[\\/]ext-calendar[\\/]dist[\\/]desktop[\\/]/.test(id)) return "ext-calendar-desktop";
          if (/[\\/]@opensecond[\\/]ext-cloud-vm[\\/]dist[\\/]desktop[\\/]/.test(id)) return "ext-cloud-vm-desktop";
          if (/[\\/]@opensecond[\\/]ext-diary[\\/]dist[\\/]desktop[\\/]/.test(id)) return "ext-diary-desktop";
          if (/[\\/]@opensecond[\\/]ext-browser[\\/]dist[\\/]desktop[\\/]/.test(id)) return "ext-browser-desktop";
          if (/[\\/]@opensecond[\\/]ext-lab[\\/]dist[\\/]desktop[\\/]/.test(id)) return "ext-lab-desktop";
          if (/[\\/]@opensecond[\\/]ext-jobq[\\/]dist[\\/]desktop[\\/]/.test(id)) return "ext-jobq-desktop";
          if (
            /[\\/]@opensecond[\\/]ext-tasks[\\/]dist[\\/]desktop[\\/]/.test(id) ||
            /[\\/]src[\\/]plugins[\\/]tasks[\\/]desktopHostBridge\.tsx$/.test(id)
          ) {
            return "ext-tasks-desktop";
          }
          if (
            /[\\/]src[\\/]features[\\/]providers[\\/](?:ModelPicker\.tsx|AddModelsDialog\.tsx)$/.test(id) ||
            /[\\/]src[\\/]features[\\/]chat[\\/](?:NewThreadView\.tsx|agent[\\/]AskHomeTargetPills\.tsx)$/.test(id) ||
            /[\\/]packages[\\/]client-sync[\\/]src[\\/]modelPicker\.ts$/.test(id)
          ) {
            return "model-picker-lazy";
          }
          if (/[\\/]src[\\/]features[\\/]chat[\\/]ComposerImageLightbox\.tsx$/.test(id)) {
            return "chat-dialogs-lazy";
          }
          if (
            /[\\/]src[\\/]features[\\/]chat[\\/](?:MoveDeviceDialog\.tsx|Phase3InlineBlocks\.tsx)$/.test(id) ||
            /[\\/]packages[\\/]client-sync[\\/]src[\\/]mentionsAndActions\.ts$/.test(id)
          ) {
            return "phase3-chat-lazy";
          }
          if (/[\\/]src[\\/]features[\\/]chat[\\/](?:PhotoSlicesStrip\.tsx|AnswerPeekBanner\.tsx)$/.test(id)) {
            return "chat-motions-lazy";
          }
          if (
            /[\\/]src[\\/]features[\\/]chat[\\/](?:SendOptionsPopover\.tsx|ScheduledMessagesTray\.tsx|phase5Actions\.ts)$/.test(id) ||
            /[\\/]packages[\\/]client-sync[\\/]src[\\/]scheduledAndGestures\.ts$/.test(id)
          ) {
            return "phase5-chat-lazy";
          }
          if (
            /[\\/]src[\\/]state[\\/](?:mirrorHydration\.ts|workspaceStore[\\/](?:mirrorPreload|deltaSyncLazy)\.ts)$/.test(id) ||
            /[\\/]packages[\\/]client-sync[\\/]src[\\/](?:prefetchPolicy|mappers|deltaCoordinator|syncEndpoint|sseGapTracker|bootstrap)\.ts$/.test(
              id,
            )
          ) {
            return "mirror-sync-lazy";
          }
          if (/[\\/]packages[\\/]content-core[\\/]src[\\/]thumbHash\.ts$/.test(id)) {
            return "thumbhash-lazy";
          }
          if (
            /[\\/]src[\\/]api[\\/]client[\\/]homeLiveLazy\.ts$/.test(id) ||
            /[\\/]packages[\\/]client-live[\\/]src[\\/]homeLive\.ts$/.test(id) ||
            /[\\/]packages[\\/]client-api[\\/]src[\\/](?:liveFocus|http)\.ts$/.test(id)
          ) {
            return "home-live-lazy";
          }
          if (
            /[\\/]src[\\/]plugins[\\/](?:kernel|hostHttp|hostUi|useExtensionSummaryStore)\.ts$/.test(id) ||
            /[\\/]src[\\/]plugins[\\/]PluginRouteView\.tsx$/.test(id) ||
            /[\\/]src[\\/]plugins[\\/]focus[\\/]roomFocusState\.ts$/.test(id) ||
            /[\\/]src[\\/]plugins[\\/](?:health|briefings|memory|perceive|jisr|dark)[\\/](?:healthSummaryCache|briefingsSummaryCache|memorySummaryCache|perceiveSummaryCache|jisrSummaryCache|darkSummaryCache)\.ts$/.test(
              id,
            ) ||
            /[\\/]packages[\\/]client-kernel[\\/]src[\\/](?:registry|manifest|lifecycle|host|ui|runtimeExtensions|messageBlocks|contributions)\.ts$/.test(
              id,
            ) ||
            /[\\/]src[\\/]plugins[\\/]agents[\\/]index\.ts$/.test(id) ||
            /[\\/]src[\\/]api[\\/]client[\\/]agentsApiRuntime\.ts$/.test(id) ||
            /[\\/]@opensecond[\\/]ext-agents[\\/]dist[\\/](?:api|manifest|store|plugin)\.js$/.test(id) ||
            /[\\/]src[\\/]plugins[\\/](?:browser|calendar|cloudVm|diary|jobq|lab|memory|onboarding)[\\/]index\.ts$/.test(id) ||
            /[\\/]src[\\/]plugins[\\/]tasks[\\/](?:index|bindTasksState)\.ts$/.test(id) ||
            /[\\/]src[\\/]api[\\/]client[\\/]tasksApiRuntime\.ts$/.test(id) ||
            /[\\/]@opensecond[\\/]ext-tasks[\\/]dist[\\/]api(?:[\\/][^\\/]+)?\.js$/.test(id) ||
            /[\\/]@opensecond[\\/]ext-(?!tasks[\\/]dist[\\/](?:work-items|needs|model|mirror))[^\\/]+[\\/]dist[\\/][^\\/]+\.js$/.test(id) ||
            /[\\/]packages[\\/]ext-[^\\/]+[\\/]src[\\/][^\\/]+\.ts$/.test(id)
          ) {
            return "desktop-kernel-lazy";
          }
          return undefined;
        },
      },
    },
  },
  server: {
    port: 5173,
    strictPort: true,
  },
});
