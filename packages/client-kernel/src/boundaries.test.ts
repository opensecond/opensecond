import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import { builtinModules } from "node:module";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { HOST_UI_TOKEN as HOST_UI_TOKEN_FROM_HOST, createNoopHostUi as createNoopHostUiFromHost } from "./host";
import {
  HOST_UI_TOKEN as HOST_UI_TOKEN_FROM_INDEX,
  createClientKernel,
  createNoopHostUi as createNoopHostUiFromIndex,
  type ClientLifecycleEvent,
} from "./index";

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../../..");

const PURE_PACKAGES = [
  "api-types",
  "connect",
  "content-core",
  "client-api",
  "client-kernel",
  "client-live",
  "client-sync",
  "design-tokens",
  "tool-lines",
] as const;

const LAYER0_PACKAGES = ["api-types", "content-core", "design-tokens", "tool-lines"] as const;
const LAYER1_PACKAGES = ["client-api", "connect", "client-kernel"] as const;
const LAYER2_PACKAGES = ["client-live", "client-sync"] as const;
const ADAPTER_PACKAGES = ["client-sync-node"] as const;

const LAYER1_IMPORTS = LAYER1_PACKAGES.map((pkg) => `@opensecond/${pkg}`);
const LAYER2_IMPORTS = LAYER2_PACKAGES.map((pkg) => `@opensecond/${pkg}`);
const ADAPTER_IMPORTS = ADAPTER_PACKAGES.map((pkg) => `@opensecond/${pkg}`);

function matchesPackage(spec: string, pkgName: string): boolean {
  return spec === pkgName || spec.startsWith(`${pkgName}/`);
}

const FORBIDDEN_PURE_NODE_IMPORTS = new Set([
  "node:fs",
  "fs",
  "node:path",
  "path",
  "node:net",
  "net",
  "node:http",
  "http",
  "node:https",
  "https",
  "node:child_process",
  "child_process",
  "node:sqlite",
]);

const FORBIDDEN_EXTRA_NODE_IMPORTS = new Set(["buffer", "crypto", "os", "stream", "tls", "url", "util", "zlib"]);

const BARE_NODE_BUILTINS = new Set(builtinModules.map((mod) => (mod.startsWith("node:") ? mod.slice(5) : mod)));

function isBareNodeBuiltinImport(spec: string): boolean {
  if (spec.startsWith(".") || spec.startsWith("@")) return false;
  const root = spec.split("/")[0] ?? spec;
  return (
    FORBIDDEN_PURE_NODE_IMPORTS.has(spec) ||
    FORBIDDEN_EXTRA_NODE_IMPORTS.has(spec) ||
    BARE_NODE_BUILTINS.has(spec) ||
    BARE_NODE_BUILTINS.has(root)
  );
}

const DOM_GLOBAL_RE =
  /(?<![.\w$])(?:window|document|HTMLElement|HTMLCanvasElement|CanvasRenderingContext2D|ImageData|OffscreenCanvas|DOMParser|localStorage|sessionStorage|navigator)\b/g;

const WAVE_SHARED_SUBPATHS = [
  { pkg: "content-core", subpath: "./thumbHash", expectedTarget: "./src/thumbHash.ts", layer: 0 },
  { pkg: "content-core", subpath: "./mentions", expectedTarget: "./src/mentions.ts", layer: 0 },
  { pkg: "content-core", subpath: "./composer", expectedTarget: "./src/composer.ts", layer: 0 },
  { pkg: "design-tokens", subpath: ".", expectedTarget: "./src/index.ts", layer: 0 },
  { pkg: "design-tokens", subpath: "./colors", expectedTarget: "./src/colors.ts", layer: 0 },
  { pkg: "design-tokens", subpath: "./spacing", expectedTarget: "./src/spacing.ts", layer: 0 },
  { pkg: "design-tokens", subpath: "./typography", expectedTarget: "./src/typography.ts", layer: 0 },
  { pkg: "design-tokens", subpath: "./motion", expectedTarget: "./src/motion.ts", layer: 0 },
  { pkg: "connect", subpath: "./failover", expectedTarget: "./src/failoverMachine.ts", layer: 1 },
  { pkg: "client-kernel", subpath: "./perf", expectedTarget: "./src/perf.ts", layer: 1 },
  { pkg: "client-kernel", subpath: "./host", expectedTarget: "./src/host.ts", layer: 1 },
  { pkg: "client-kernel", subpath: "./ui", expectedTarget: "./src/ui.ts", layer: 1 },
] as const;

const REQUIRED_EXT_EXPORTS = [".", "./manifest", "./api", "./model", "./store", "./plugin"] as const;

const API_ONLY_EXT_PACKAGES = ["ext-screen"] as const;
const API_ONLY_EXT_EXPORTS = [".", "./manifest", "./api"] as const;

const NO_STORE_EXT_PACKAGES = ["ext-proactive"] as const;
const NO_STORE_EXT_EXPORTS = [".", "./manifest", "./api", "./model", "./plugin"] as const;

const DECLARATIVE_VIEW_EXT_PACKAGES = [
  "ext-calendar",
  "ext-compact",
  "ext-connectors",
  "ext-health",
  "ext-memory",
  "ext-onboarding",
  "ext-tasks",
  "ext-theme",
] as const;

const RICH_EXT_PACKAGES = ["browser", "calendar", "cloud-vm", "diary", "memory", "ops", "proactive", "tasks"] as const;

const MOBILE_UI_EXT_PACKAGES = ["browser", "cloud-vm", "diary", "ops", "proactive", "tasks"] as const;

const CLIENT_API_ENDPOINT_SUBPATHS = [
  { subpath: "./endpoints", expectedTarget: "./src/endpoints/index.ts" },
  { subpath: "./endpoints/agents", expectedTarget: "./src/endpoints/agents.ts" },
  { subpath: "./endpoints/approvals", expectedTarget: "./src/endpoints/approvals.ts" },
  { subpath: "./endpoints/auth", expectedTarget: "./src/endpoints/auth.ts" },
  { subpath: "./endpoints/chat", expectedTarget: "./src/endpoints/chat.ts" },
  { subpath: "./endpoints/connections", expectedTarget: "./src/endpoints/connections.ts" },
  { subpath: "./endpoints/devices", expectedTarget: "./src/endpoints/devices.ts" },
  { subpath: "./endpoints/files", expectedTarget: "./src/endpoints/files.ts" },
  { subpath: "./endpoints/notes", expectedTarget: "./src/endpoints/notes.ts" },
  { subpath: "./endpoints/ops", expectedTarget: "./src/endpoints/ops.ts" },
  { subpath: "./endpoints/plugins", expectedTarget: "./src/endpoints/plugins.ts" },
  { subpath: "./endpoints/providers", expectedTarget: "./src/endpoints/providers.ts" },
  { subpath: "./endpoints/roomNotifications", expectedTarget: "./src/endpoints/roomNotifications.ts" },
  { subpath: "./endpoints/scheduled", expectedTarget: "./src/endpoints/scheduled.ts" },
  { subpath: "./endpoints/scopes", expectedTarget: "./src/endpoints/scopes.ts" },
  { subpath: "./endpoints/sessions", expectedTarget: "./src/endpoints/sessions.ts" },
  { subpath: "./endpoints/settings", expectedTarget: "./src/endpoints/settings.ts" },
  { subpath: "./endpoints/spaces", expectedTarget: "./src/endpoints/spaces.ts" },
  { subpath: "./endpoints/state", expectedTarget: "./src/endpoints/state.ts" },
  { subpath: "./endpoints/threads", expectedTarget: "./src/endpoints/threads.ts" },
  { subpath: "./endpoints/workspace", expectedTarget: "./src/endpoints/workspace.ts" },
] as const;

const CLIENT_SYNC_VIEW_MODEL_SUBPATHS = [
  { subpath: "./deltaCoordinator", expectedTarget: "./src/deltaCoordinator.ts" },
  { subpath: "./draftsStore", expectedTarget: "./src/draftsStore.ts" },
  { subpath: "./threadViewModel", expectedTarget: "./src/threadViewModel.ts" },
] as const;

const CORE_MIRROR_TABLES = [
  "sync_meta",
  "spaces",
  "rooms",
  "agents",
  "room_members",
  "messages",
  "threads",
  "entities_cache",
  "drafts",
  "outbox",
  "media_cache",
] as const;

const ALL_WORKSPACE_PREBUILT_PACKAGES = [...PURE_PACKAGES, ...ADAPTER_PACKAGES] as const;

const SSE_V5_ENTITY_EVENT_LITERALS = [
  { name: "AGENT_UPDATED_EVENT", literal: "agent_updated" },
  { name: "ROOM_UPDATED_EVENT", literal: "room_updated" },
  { name: "GROUP_INFO_UPDATED_EVENT", literal: "group_info_updated" },
  { name: "THREAD_UPDATED_EVENT", literal: "thread_updated" },
  { name: "APPROVAL_UPDATED_EVENT", literal: "approval_updated" },
  { name: "SPACE_UPDATED_EVENT", literal: "space_updated" },
] as const;

const SSE_V5_ENTITY_EVENT_NAMES = [...SSE_V5_ENTITY_EVENT_LITERALS.map((c) => c.name), "HOME_ENTITY_SSE_EVENTS"] as const;

const SOURCE_EXTS = new Set([".ts", ".tsx", ".mts", ".cts", ".js", ".jsx", ".mjs", ".cjs"]);

function walkSourceFiles(dir: string): string[] {
  let entries: string[];
  try {
    entries = readdirSync(dir);
  } catch {
    return [];
  }
  const files: string[] = [];
  for (const name of entries) {
    if (name === "node_modules" || name === "dist" || name.startsWith(".")) continue;
    const full = path.join(dir, name);
    const info = statSync(full);
    if (info.isDirectory()) {
      files.push(...walkSourceFiles(full));
    } else if (SOURCE_EXTS.has(path.extname(name)) && !/\.(?:test|spec)\.[cm]?[jt]sx?$/.test(name)) {
      files.push(full);
    }
  }
  return files;
}

function walkJsFiles(dir: string): string[] {
  let entries: string[];
  try {
    entries = readdirSync(dir);
  } catch {
    return [];
  }
  const files: string[] = [];
  for (const name of entries) {
    const full = path.join(dir, name);
    const info = statSync(full);
    if (info.isDirectory()) {
      files.push(...walkJsFiles(full));
    } else if (name.endsWith(".js")) {
      files.push(full);
    }
  }
  return files;
}

const IMPORT_RE =
  /(?:^|[\s;])(?:import|export)\s+(?:type\s+)?(?:[\s\S]*?\s+from\s+)?["']([^"']+)["']|\bimport\s*\(\s*["']([^"']+)["']\s*\)/g;

function stripComments(source: string): string {
  return source.replace(/\/\*[\s\S]*?\*\//g, "").replace(/^\s*\/\/.*$/gm, "");
}

function extractImportSpecifiers(source: string): string[] {
  const withoutComments = stripComments(source);
  const specs: string[] = [];
  for (const match of withoutComments.matchAll(IMPORT_RE)) {
    const spec = match[1] ?? match[2];
    if (spec) specs.push(spec);
  }
  return specs;
}

function isDomOrReactImport(spec: string): boolean {
  return (
    spec === "react" ||
    spec.startsWith("react/") ||
    spec === "react-dom" ||
    spec.startsWith("react-dom/") ||
    spec === "jsdom" ||
    spec.startsWith("jsdom/") ||
    spec === "happy-dom" ||
    spec.startsWith("happy-dom/") ||
    spec === "linkedom" ||
    spec.startsWith("linkedom/")
  );
}

function resolveLocalModule(fromFile: string, spec: string): string | null {
  const base = path.resolve(path.dirname(fromFile), spec);
  const candidates: string[] = [base, `${base}.ts`, `${base}.tsx`, `${base}.mts`, path.join(base, "index.ts")];
  if (base.endsWith(".js")) {
    const stem = base.slice(0, -3);
    candidates.push(`${stem}.ts`, `${stem}.tsx`, `${stem}.mts`);
  } else if (base.endsWith(".mjs")) {
    const stem = base.slice(0, -4);
    candidates.push(`${stem}.mts`, `${stem}.ts`);
  } else if (base.endsWith(".jsx")) {
    const stem = base.slice(0, -4);
    candidates.push(`${stem}.tsx`, `${stem}.ts`);
  }
  for (const candidate of candidates) {
    try {
      if (existsSync(candidate) && statSync(candidate).isFile()) {
        return candidate;
      }
    } catch {
      // Ignore unreadable candidate paths
    }
  }
  return null;
}

function collectLocalModuleGraph(entryFile: string, srcRoot: string): { files: string[]; escapingImports: string[] } {
  const visited = new Set<string>();
  const stack = [entryFile];
  const escapingImports: string[] = [];

  while (stack.length > 0) {
    const current = stack.pop();
    if (!current || visited.has(current)) continue;
    visited.add(current);
    const content = readFileSync(current, "utf8");
    const rel = path.relative(REPO_ROOT, current);
    for (const spec of extractImportSpecifiers(content)) {
      if (!spec.startsWith("./") && !spec.startsWith("../")) continue;
      const resolved = resolveLocalModule(current, spec);
      const target = resolved ?? path.resolve(path.dirname(current), spec);
      const relToSrc = path.relative(srcRoot, target);
      if (relToSrc.startsWith("..") || path.isAbsolute(relToSrc)) {
        escapingImports.push(`${rel} -> ${spec}`);
        continue;
      }
      if (resolved && !visited.has(resolved)) {
        stack.push(resolved);
      }
    }
  }

  return { files: [...visited], escapingImports };
}

function resolveExportEntryTarget(entry: unknown): string | null {
  if (typeof entry === "string") return entry;
  if (typeof entry === "object" && entry !== null && !Array.isArray(entry)) {
    const record = entry as Record<string, unknown>;
    const candidate = record.import ?? record.default ?? record.types;
    return typeof candidate === "string" ? candidate : null;
  }
  return null;
}

function isPlatformImport(spec: string): boolean {
  return (
    spec === "react-native" ||
    spec.startsWith("react-native/") ||
    spec === "expo" ||
    spec.startsWith("expo-") ||
    spec.startsWith("expo/") ||
    spec === "electron" ||
    spec.startsWith("electron/") ||
    spec.includes("/apps/") ||
    spec.startsWith("apps/")
  );
}

describe("client workspace microkernel boundaries (ADR 0049)", () => {
  it("keeps Layer 0 and Layer 1 packages free of platform, app, and Node I/O imports", () => {
    const violations: string[] = [];
    for (const pkg of PURE_PACKAGES) {
      const srcDir = path.join(REPO_ROOT, "packages", pkg, "src");
      for (const file of walkSourceFiles(srcDir)) {
        const rel = path.relative(REPO_ROOT, file);
        const content = readFileSync(file, "utf8");
        for (const spec of extractImportSpecifiers(content)) {
          if (isPlatformImport(spec) || FORBIDDEN_PURE_NODE_IMPORTS.has(spec)) {
            violations.push(`${rel} -> ${spec}`);
          }
        }
      }
    }
    expect(violations).toEqual([]);
  });

  it("prevents @opensecond/content-core from importing client-kernel or connect", () => {
    const violations: string[] = [];
    const srcDir = path.join(REPO_ROOT, "packages", "content-core", "src");
    for (const file of walkSourceFiles(srcDir)) {
      const rel = path.relative(REPO_ROOT, file);
      const content = readFileSync(file, "utf8");
      for (const spec of extractImportSpecifiers(content)) {
        if (spec.startsWith("@opensecond/client-kernel") || spec.startsWith("@opensecond/connect")) {
          violations.push(`${rel} -> ${spec}`);
        }
      }
    }
    expect(violations).toEqual([]);
  });

  it("keeps @opensecond/client-kernel, @opensecond/client-sync, @opensecond/client-api, and @opensecond/client-live framework-neutral (no React, RN, Expo, Electron, or Node I/O)", () => {
    const violations: string[] = [];
    for (const pkg of ["client-kernel", "client-sync", "client-api", "client-live"] as const) {
      const srcDir = path.join(REPO_ROOT, "packages", pkg, "src");
      for (const file of walkSourceFiles(srcDir)) {
        const rel = path.relative(REPO_ROOT, file);
        const content = readFileSync(file, "utf8");
        for (const spec of extractImportSpecifiers(content)) {
          if (
            isPlatformImport(spec) ||
            FORBIDDEN_PURE_NODE_IMPORTS.has(spec) ||
            spec.startsWith("node:") ||
            spec === "react" ||
            spec.startsWith("react/") ||
            spec === "react-dom" ||
            spec.startsWith("react-dom/")
          ) {
            violations.push(`${rel} -> ${spec}`);
          }
        }
      }
    }
    expect(violations).toEqual([]);
  });

  it("prevents desktop plugins from importing sibling plugins directly", () => {
    const pluginsRoot = path.join(REPO_ROOT, "apps", "desktop", "src", "plugins");
    const pluginDirs = readdirSync(pluginsRoot).filter((name) => statSync(path.join(pluginsRoot, name)).isDirectory());
    const pluginSet = new Set(pluginDirs);
    const violations: string[] = [];

    for (const pluginName of pluginDirs) {
      for (const file of walkSourceFiles(path.join(pluginsRoot, pluginName))) {
        const rel = path.relative(REPO_ROOT, file);
        const content = readFileSync(file, "utf8");
        for (const spec of extractImportSpecifiers(content)) {
          if (!spec.startsWith(".")) continue;
          const target = path.resolve(path.dirname(file), spec);
          const relToPlugins = path.relative(pluginsRoot, target);
          if (relToPlugins.startsWith("..")) continue;
          const targetTop = relToPlugins.split(path.sep)[0];
          if (targetTop && targetTop !== pluginName && pluginSet.has(targetTop)) {
            violations.push(`${rel} -> ${spec} (sibling plugin "${targetTop}")`);
          }
        }
      }
    }
    expect(violations).toEqual([]);
  });

  it("prevents mobile plugins from importing sibling plugins directly", () => {
    const pluginsRoot = path.join(REPO_ROOT, "apps", "mobile", "src", "plugins");
    const pluginDirs = readdirSync(pluginsRoot).filter((name) => statSync(path.join(pluginsRoot, name)).isDirectory());
    expect(pluginDirs.length).toBeGreaterThan(0);
    const pluginSet = new Set(pluginDirs);
    const violations: string[] = [];

    for (const pluginName of pluginDirs) {
      for (const file of walkSourceFiles(path.join(pluginsRoot, pluginName))) {
        const rel = path.relative(REPO_ROOT, file);
        const content = readFileSync(file, "utf8");
        for (const spec of extractImportSpecifiers(content)) {
          if (spec.startsWith("@/plugins/")) {
            const aliasTop = spec.slice("@/plugins/".length).split("/")[0];
            if (aliasTop && aliasTop !== pluginName && pluginSet.has(aliasTop)) {
              violations.push(`${rel} -> ${spec} (sibling plugin "${aliasTop}")`);
            }
            continue;
          }
          if (!spec.startsWith(".")) continue;
          const target = path.resolve(path.dirname(file), spec);
          const relToPlugins = path.relative(pluginsRoot, target);
          if (relToPlugins.startsWith("..")) continue;
          const targetTop = relToPlugins.split(path.sep)[0];
          if (targetTop && targetTop !== pluginName && pluginSet.has(targetTop)) {
            violations.push(`${rel} -> ${spec} (sibling plugin "${targetTop}")`);
          }
        }
      }
    }
    expect(violations).toEqual([]);
  });

  it("restricts @opensecond/client-sync-node imports strictly to node:sqlite, @opensecond/client-sync, and local relative modules", () => {
    const srcDir = path.join(REPO_ROOT, "packages", "client-sync-node", "src");
    const files = walkSourceFiles(srcDir);
    expect(files.length).toBeGreaterThan(0);
    const violations: string[] = [];
    for (const file of files) {
      const rel = path.relative(REPO_ROOT, file);
      const content = readFileSync(file, "utf8");
      for (const spec of extractImportSpecifiers(content)) {
        if (spec === "node:sqlite" || spec === "@opensecond/client-sync" || spec.startsWith("@opensecond/client-sync/")) {
          continue;
        }
        if (spec.startsWith("./") || spec.startsWith("../")) {
          const target = path.resolve(path.dirname(file), spec);
          const relToSrc = path.relative(srcDir, target);
          if (!relToSrc.startsWith("..") && !path.isAbsolute(relToSrc)) {
            continue;
          }
        }
        violations.push(`${rel} -> ${spec}`);
      }
    }
    expect(violations).toEqual([]);
  });

  it("requires every non-stub pure package to declare an explicit exports map in package.json", () => {
    const missing: string[] = [];
    let checkedCount = 0;
    for (const pkg of PURE_PACKAGES) {
      const pkgJsonPath = path.join(REPO_ROOT, "packages", pkg, "package.json");
      if (!existsSync(pkgJsonPath)) continue;
      checkedCount += 1;
      const pkgJson = JSON.parse(readFileSync(pkgJsonPath, "utf8")) as { exports?: unknown };
      const exportsField = pkgJson.exports;
      const hasValidExports =
        (typeof exportsField === "string" && exportsField.trim().length > 0) ||
        (typeof exportsField === "object" && exportsField !== null && !Array.isArray(exportsField) && Object.keys(exportsField).length > 0);
      if (!hasValidExports) {
        missing.push(`packages/${pkg}/package.json`);
      }
    }
    expect(checkedCount).toBeGreaterThan(0);
    expect(missing).toEqual([]);
  });
});

describe("4-layer client package DAG boundaries (ADR 0050)", () => {
  it("prevents Layer 0 packages from importing Layer 1, Layer 2, or adapter packages", () => {
    const forbidden = [...LAYER1_IMPORTS, ...LAYER2_IMPORTS, ...ADAPTER_IMPORTS];
    const violations: string[] = [];
    for (const pkg of LAYER0_PACKAGES) {
      const files = walkSourceFiles(path.join(REPO_ROOT, "packages", pkg, "src"));
      expect(files.length).toBeGreaterThan(0);
      for (const file of files) {
        const rel = path.relative(REPO_ROOT, file);
        const content = readFileSync(file, "utf8");
        for (const spec of extractImportSpecifiers(content)) {
          if (forbidden.some((target) => matchesPackage(spec, target))) {
            violations.push(`${rel} -> ${spec}`);
          }
        }
      }
    }
    expect(violations).toEqual([]);
  });

  it("prevents Layer 1 packages from importing Layer 2 or adapter packages", () => {
    const forbidden = [...LAYER2_IMPORTS, ...ADAPTER_IMPORTS];
    const violations: string[] = [];
    for (const pkg of LAYER1_PACKAGES) {
      const files = walkSourceFiles(path.join(REPO_ROOT, "packages", pkg, "src"));
      expect(files.length).toBeGreaterThan(0);
      for (const file of files) {
        const rel = path.relative(REPO_ROOT, file);
        const content = readFileSync(file, "utf8");
        for (const spec of extractImportSpecifiers(content)) {
          if (forbidden.some((target) => matchesPackage(spec, target))) {
            violations.push(`${rel} -> ${spec}`);
          }
        }
      }
    }
    expect(violations).toEqual([]);
  });

  it("keeps Layer 2 acyclic: @opensecond/client-live never imports @opensecond/client-sync or @opensecond/client-sync-node", () => {
    const forbidden = ["@opensecond/client-sync", "@opensecond/client-sync-node"];
    const files = walkSourceFiles(path.join(REPO_ROOT, "packages", "client-live", "src"));
    expect(files.length).toBeGreaterThan(0);
    const violations: string[] = [];
    for (const file of files) {
      const rel = path.relative(REPO_ROOT, file);
      const content = readFileSync(file, "utf8");
      for (const spec of extractImportSpecifiers(content)) {
        if (forbidden.some((target) => matchesPackage(spec, target))) {
          violations.push(`${rel} -> ${spec}`);
        }
      }
    }
    expect(violations).toEqual([]);
  });

  it("prevents pure packages and Mobile production sources from importing @opensecond/client-sync-node", () => {
    const violations: string[] = [];
    for (const pkg of PURE_PACKAGES) {
      for (const file of walkSourceFiles(path.join(REPO_ROOT, "packages", pkg, "src"))) {
        const rel = path.relative(REPO_ROOT, file);
        const content = readFileSync(file, "utf8");
        for (const spec of extractImportSpecifiers(content)) {
          if (matchesPackage(spec, "@opensecond/client-sync-node")) {
            violations.push(`${rel} -> ${spec}`);
          }
        }
      }
    }

    const mobileFiles = walkSourceFiles(path.join(REPO_ROOT, "apps", "mobile", "src"));
    expect(mobileFiles.length).toBeGreaterThan(0);
    const devShimPath = "apps/mobile/src/mirror/nodeSqliteAdapter.ts";
    const devShimImportRe = /(?:^|\/)nodeSqliteAdapter(?:\.[cm]?[jt]sx?)?$/;
    for (const file of mobileFiles) {
      const rel = path.relative(REPO_ROOT, file);
      const relPosix = rel.split(path.sep).join("/");
      if (relPosix === devShimPath) continue;
      const content = readFileSync(file, "utf8");
      for (const spec of extractImportSpecifiers(content)) {
        if (matchesPackage(spec, "@opensecond/client-sync-node") || devShimImportRe.test(spec)) {
          violations.push(`${rel} -> ${spec}`);
        }
      }
    }
    expect(violations).toEqual([]);
  });

  it("exposes content-core/{thumbHash,mentions,composer}, design-tokens, connect/failover, and client-kernel/{perf,host,ui} in package.json exports and enforces Layer 0/1 purity", () => {
    const violations: string[] = [];
    for (const entry of WAVE_SHARED_SUBPATHS) {
      if (entry.layer === 0) {
        expect((LAYER0_PACKAGES as readonly string[]).includes(entry.pkg)).toBe(true);
      } else {
        expect((LAYER1_PACKAGES as readonly string[]).includes(entry.pkg)).toBe(true);
      }

      const pkgDir = path.join(REPO_ROOT, "packages", entry.pkg);
      const pkgJson = JSON.parse(readFileSync(path.join(pkgDir, "package.json"), "utf8")) as { exports?: unknown };
      const exportsField = pkgJson.exports;
      expect(typeof exportsField === "object" && exportsField !== null && !Array.isArray(exportsField)).toBe(true);
      const exportsObj = exportsField as Record<string, unknown>;
      expect(entry.subpath in exportsObj).toBe(true);
      const target = resolveExportEntryTarget(exportsObj[entry.subpath]);
      expect(target).toBe(entry.expectedTarget);

      const entryPath = path.resolve(pkgDir, target!);
      expect(existsSync(entryPath)).toBe(true);

      const { files, escapingImports } = collectLocalModuleGraph(entryPath, path.join(pkgDir, "src"));
      violations.push(...escapingImports);

      const forbiddenLayerImports =
        entry.layer === 0 ? [...LAYER1_IMPORTS, ...LAYER2_IMPORTS, ...ADAPTER_IMPORTS] : [...LAYER2_IMPORTS, ...ADAPTER_IMPORTS];

      for (const file of files) {
        const rel = path.relative(REPO_ROOT, file);
        const content = readFileSync(file, "utf8");
        for (const spec of extractImportSpecifiers(content)) {
          if (
            spec.startsWith("node:") ||
            FORBIDDEN_PURE_NODE_IMPORTS.has(spec) ||
            FORBIDDEN_EXTRA_NODE_IMPORTS.has(spec) ||
            isPlatformImport(spec) ||
            isDomOrReactImport(spec) ||
            forbiddenLayerImports.some((forbidden) => matchesPackage(spec, forbidden))
          ) {
            violations.push(`${rel} -> ${spec}`);
          }
        }
        const stripped = stripComments(content);
        for (const match of stripped.matchAll(DOM_GLOBAL_RE)) {
          violations.push(`${rel} -> DOM global "${match[0]}"`);
        }
      }
    }
    expect(violations).toEqual([]);
  });

  it("defines SSE v=5 entity event constants in packages/client-api/src/wire.ts and forbids literal re-declarations in homeLive.ts or syncTypes.ts", () => {
    const clientApiPkg = JSON.parse(readFileSync(path.join(REPO_ROOT, "packages", "client-api", "package.json"), "utf8")) as {
      exports?: unknown;
    };
    const clientApiExports = clientApiPkg.exports as Record<string, unknown> | undefined;
    expect(resolveExportEntryTarget(clientApiExports?.["./wire"])).toBe("./src/wire.ts");

    const wireStripped = stripComments(readFileSync(path.join(REPO_ROOT, "packages", "client-api", "src", "wire.ts"), "utf8"));
    for (const { name, literal } of SSE_V5_ENTITY_EVENT_LITERALS) {
      expect(wireStripped).toMatch(new RegExp(`\\bexport\\s+const\\s+${name}\\s*=\\s*["']${literal}["']\\s*;`));
    }
    expect(wireStripped).toMatch(/\bexport\s+const\s+HOME_ENTITY_SSE_EVENTS\s*=\s*\{[\s\S]*?\}\s*as\s+const\s*;/);

    const consumers = ["packages/client-live/src/homeLive.ts", "packages/client-sync/src/syncTypes.ts"] as const;
    const violations: string[] = [];

    for (const relPath of consumers) {
      const content = readFileSync(path.join(REPO_ROOT, relPath), "utf8");
      const stripped = stripComments(content);
      expect(extractImportSpecifiers(content).some((spec) => matchesPackage(spec, "@opensecond/client-api"))).toBe(true);

      for (const constName of SSE_V5_ENTITY_EVENT_NAMES) {
        if (new RegExp(`\\b(?:export\\s+)?(?:const|let|var)\\s+${constName}\\b`).test(stripped)) {
          violations.push(`${relPath} re-declares ${constName}`);
        }
      }
      for (const { literal } of SSE_V5_ENTITY_EVENT_LITERALS) {
        if (new RegExp(`\\b(?:export\\s+)?(?:const|let|var)\\s+\\w+\\s*(?::[^=]+)?=\\s*["']${literal}["']`).test(stripped)) {
          violations.push(`${relPath} re-declares literal "${literal}"`);
        }
      }

      const exportedNames = [...stripped.matchAll(/\bexport\s*\{([\s\S]*?)\}/g)].map((m) => m[1] ?? "").join("\n");
      for (const constName of SSE_V5_ENTITY_EVENT_NAMES) {
        if (!new RegExp(`\\b${constName}\\b`).test(exportedNames)) {
          violations.push(`${relPath} does not re-export ${constName}`);
        }
      }
    }
    expect(violations).toEqual([]);
  });

  it("exposes all 21 @opensecond/client-api/endpoints* subpaths in package.json exports and enforces Layer 1 purity", () => {
    expect((LAYER1_PACKAGES as readonly string[]).includes("client-api")).toBe(true);
    expect(CLIENT_API_ENDPOINT_SUBPATHS).toHaveLength(21);

    const pkgDir = path.join(REPO_ROOT, "packages", "client-api");
    const srcRoot = path.join(pkgDir, "src");
    const pkgJson = JSON.parse(readFileSync(path.join(pkgDir, "package.json"), "utf8")) as { exports?: unknown };
    const exportsField = pkgJson.exports;
    expect(typeof exportsField === "object" && exportsField !== null && !Array.isArray(exportsField)).toBe(true);
    const exportsObj = exportsField as Record<string, unknown>;
    const exportedEndpointKeys = Object.keys(exportsObj)
      .filter((key) => key === "./endpoints" || key.startsWith("./endpoints/"))
      .sort();
    expect(exportedEndpointKeys).toEqual(CLIENT_API_ENDPOINT_SUBPATHS.map((entry) => entry.subpath).sort());

    const forbiddenLayerImports = [...LAYER2_IMPORTS, ...ADAPTER_IMPORTS];
    const checkedFiles = new Set<string>();
    const violations: string[] = [];

    for (const entry of CLIENT_API_ENDPOINT_SUBPATHS) {
      expect(entry.subpath in exportsObj).toBe(true);
      const target = resolveExportEntryTarget(exportsObj[entry.subpath]);
      expect(target).toBe(entry.expectedTarget);

      const entryPath = path.resolve(pkgDir, entry.expectedTarget);
      expect(existsSync(entryPath)).toBe(true);

      const { files, escapingImports } = collectLocalModuleGraph(entryPath, srcRoot);
      expect(files.length).toBeGreaterThan(0);
      violations.push(...escapingImports);

      if (entry.subpath === "./endpoints") {
        const fileSet = new Set(files);
        for (const domainEntry of CLIENT_API_ENDPOINT_SUBPATHS) {
          if (domainEntry.subpath === "./endpoints") continue;
          const domainPath = path.resolve(pkgDir, domainEntry.expectedTarget);
          expect(fileSet.has(domainPath)).toBe(true);
        }
      }

      for (const file of files) {
        if (checkedFiles.has(file)) continue;
        checkedFiles.add(file);
        const rel = path.relative(REPO_ROOT, file);
        const content = readFileSync(file, "utf8");
        for (const spec of extractImportSpecifiers(content)) {
          if (
            spec.startsWith("node:") ||
            FORBIDDEN_PURE_NODE_IMPORTS.has(spec) ||
            FORBIDDEN_EXTRA_NODE_IMPORTS.has(spec) ||
            isPlatformImport(spec) ||
            isDomOrReactImport(spec) ||
            forbiddenLayerImports.some((forbidden) => matchesPackage(spec, forbidden))
          ) {
            violations.push(`${rel} -> ${spec}`);
          }
        }
        const stripped = stripComments(content);
        for (const match of stripped.matchAll(DOM_GLOBAL_RE)) {
          violations.push(`${rel} -> DOM global "${match[0]}"`);
        }
      }
    }
    expect(violations).toEqual([]);
  });

  it("exposes Layer 2 headless view-model subpaths in @opensecond/client-sync and enforces platform/DOM/Node purity", () => {
    expect((LAYER2_PACKAGES as readonly string[]).includes("client-sync")).toBe(true);

    const pkgDir = path.join(REPO_ROOT, "packages", "client-sync");
    const srcRoot = path.join(pkgDir, "src");
    const pkgJson = JSON.parse(readFileSync(path.join(pkgDir, "package.json"), "utf8")) as { exports?: unknown };
    const exportsField = pkgJson.exports;
    expect(typeof exportsField === "object" && exportsField !== null && !Array.isArray(exportsField)).toBe(true);
    const exportsObj = exportsField as Record<string, unknown>;

    const checkedFiles = new Set<string>();
    const violations: string[] = [];

    for (const entry of CLIENT_SYNC_VIEW_MODEL_SUBPATHS) {
      expect(entry.subpath in exportsObj).toBe(true);
      const target = resolveExportEntryTarget(exportsObj[entry.subpath]);
      expect(target).toBe(entry.expectedTarget);

      const entryPath = path.resolve(pkgDir, entry.expectedTarget);
      expect(existsSync(entryPath)).toBe(true);

      const { files, escapingImports } = collectLocalModuleGraph(entryPath, srcRoot);
      expect(files.length).toBeGreaterThan(0);
      violations.push(...escapingImports);

      for (const file of files) {
        if (checkedFiles.has(file)) continue;
        checkedFiles.add(file);
        const rel = path.relative(REPO_ROOT, file);
        const content = readFileSync(file, "utf8");
        for (const spec of extractImportSpecifiers(content)) {
          if (
            spec.startsWith("node:") ||
            isBareNodeBuiltinImport(spec) ||
            isPlatformImport(spec) ||
            isDomOrReactImport(spec) ||
            ADAPTER_IMPORTS.some((forbidden) => matchesPackage(spec, forbidden))
          ) {
            violations.push(`${rel} -> ${spec}`);
          }
        }
        const stripped = stripComments(content);
        for (const match of stripped.matchAll(DOM_GLOBAL_RE)) {
          violations.push(`${rel} -> DOM global "${match[0]}"`);
        }
      }
    }
    expect(violations).toEqual([]);
  });

  it("keeps Desktop wired to @opensecond/client-kernel via apps/desktop/src/plugins/kernel.ts", () => {
    const kernelFile = path.join(REPO_ROOT, "apps", "desktop", "src", "plugins", "kernel.ts");
    expect(existsSync(kernelFile)).toBe(true);
    const content = readFileSync(kernelFile, "utf8");
    const specs = extractImportSpecifiers(content);
    expect(specs).toContain("@opensecond/client-kernel");
    expect(stripComments(content)).toMatch(/\bcreateClientKernel\b/);
  });

  it("wires Desktop lazy delta sync and Mobile drafts store to @opensecond/client-sync subpaths", () => {
    const guards = [
      { relPath: "apps/desktop/src/state/workspaceStore/deltaSyncLazy.ts", subpath: "@opensecond/client-sync/deltaCoordinator" },
      { relPath: "apps/desktop/src/state/workspaceStore/composerSlice.ts", subpath: "@opensecond/client-sync/draftsStore" },
      { relPath: "apps/mobile/src/state/drafts.ts", subpath: "@opensecond/client-sync/draftsStore" },
    ] as const;

    const violations: string[] = [];
    for (const guard of guards) {
      const fullPath = path.join(REPO_ROOT, guard.relPath);
      if (!existsSync(fullPath)) {
        violations.push(`${guard.relPath} missing`);
        continue;
      }
      const specs = extractImportSpecifiers(readFileSync(fullPath, "utf8"));
      if (!specs.includes(guard.subpath)) {
        violations.push(`${guard.relPath} must import ${guard.subpath}`);
      }
    }
    expect(violations).toEqual([]);
  });

  it("keeps apps/desktop Core empty of extracted Bots & Teammates and bot-icons files (Empty Core Agents Phase 4)", () => {
    const violations: string[] = [];
    if (existsSync(path.join(REPO_ROOT, "packages", "bot-icons"))) {
      violations.push("packages/bot-icons must not exist (moved into @opensecond/ext-agents/icons)");
    }

    const desktopSrc = path.join(REPO_ROOT, "apps", "desktop", "src");
    const forbiddenDirs = ["features/teammates", "features/chat/multiAgent"] as const;
    const forbiddenFiles = [
      "design-system/theme/cast.ts",
      "design-system/primitives/TeammateAvatar.tsx",
      "design-system/primitives/AgentMentionChip.tsx",
      "features/chat/LivingHairBot.tsx",
      "features/chat/HatchBotDialog.tsx",
      "features/chat/AgentRosterPopover.tsx",
      "features/chat/AddTeammateAsk.tsx",
      "features/chat/DelegationGroupCard.tsx",
      "features/chat/DelegationChildSlideOver.tsx",
      "features/chat/sidebar/AgentInfoInspector.tsx",
      "features/settings/AgentBrainEditor.tsx",
      "features/settings/w6/W6TeammatesPrivacy.tsx",
      "features/shell/LiveAgentPill.tsx",
      "features/onboarding/starterTeammates.ts",
    ] as const;

    for (const relDir of forbiddenDirs) {
      if (existsSync(path.join(desktopSrc, relDir))) {
        violations.push(`apps/desktop/src/${relDir} must not exist (owned by @opensecond/ext-agents/desktop)`);
      }
    }
    for (const relFile of forbiddenFiles) {
      if (existsSync(path.join(desktopSrc, relFile))) {
        violations.push(`apps/desktop/src/${relFile} must not exist (owned by @opensecond/ext-agents/desktop)`);
      }
    }

    const desktopPkg = JSON.parse(readFileSync(path.join(REPO_ROOT, "apps", "desktop", "package.json"), "utf8")) as {
      dependencies?: Record<string, string>;
      devDependencies?: Record<string, string>;
    };
    if ("@opensecond/bot-icons" in (desktopPkg.dependencies ?? {}) || "@opensecond/bot-icons" in (desktopPkg.devDependencies ?? {})) {
      violations.push("apps/desktop/package.json must not depend on @opensecond/bot-icons");
    }

    const desktopRoutes = stripComments(readFileSync(path.join(desktopSrc, "app", "routes.ts"), "utf8"));
    if (/\bkind\s*:\s*["']teammates["']/.test(desktopRoutes)) {
      violations.push('apps/desktop/src/app/routes.ts must not declare static kind: "teammates"');
    }

    expect(violations).toEqual([]);
  });
});

describe("Client Extension Host SDK and Delete-One-Extension boundaries (ADR 0051)", () => {
  it("consumes all 19 built-in extensions from SHA-pinned opensecond/extensions with zero in-tree packages/ext-* dirs", () => {
    const packagesRoot = path.join(REPO_ROOT, "packages");
    const inTreeExtDirs = readdirSync(packagesRoot).filter(
      (name) => name.startsWith("ext-") && statSync(path.join(packagesRoot, name)).isDirectory(),
    );
    expect(inTreeExtDirs).toEqual([]);

    const desktopPkg = JSON.parse(readFileSync(path.join(REPO_ROOT, "apps", "desktop", "package.json"), "utf8")) as {
      dependencies?: Record<string, string>;
      devDependencies?: Record<string, string>;
    };
    const mobilePkg = JSON.parse(readFileSync(path.join(REPO_ROOT, "apps", "mobile", "package.json"), "utf8")) as {
      dependencies?: Record<string, string>;
    };

    const desktopRuntimeExt = Object.keys(desktopPkg.dependencies ?? {}).filter((k) => k.startsWith("@opensecond/ext-"));
    expect(desktopRuntimeExt).toEqual([]);

    const expectedDesktop = [
      "browser",
      "calendar",
      "cloud-vm",
      "compact",
      "connectors",
      "diary",
      "health",
      "memory",
      "onboarding",
      "ops",
      "proactive",
      "screen",
      "tasks",
      "theme",
    ] as const;
    const expectedMobile = [
      "browser",
      "calendar",
      "cloud-vm",
      "compact",
      "connectors",
      "diary",
      "health",
      "memory",
      "onboarding",
      "ops",
      "proactive",
      "screen",
      "tasks",
      "theme",
    ] as const;
    const pinRe = /^github:opensecond\/extensions#([0-9a-f]{40})&path:extensions\/([a-z0-9-]+)\/client$/;
    const seenShas = new Set<string>();
    const violations: string[] = [];

    const checkAppExt = (appName: "desktop" | "mobile", name: string, deps: Record<string, string> | undefined) => {
      const pkgName = `@opensecond/ext-${name}`;
      const spec = deps?.[pkgName];
      const match = spec ? pinRe.exec(spec) : null;
      if (!match || match[2] !== name) {
        violations.push(
          `apps/${appName}/package.json: ${pkgName} must be pinned to github:opensecond/extensions#<sha>&path:extensions/${name}/client (got ${String(spec)})`,
        );
        return;
      }
      seenShas.add(match[1]!);

      const installedDir = path.join(REPO_ROOT, "apps", appName, "node_modules", "@opensecond", `ext-${name}`);
      const installedPkgPath = path.join(installedDir, "package.json");
      if (!existsSync(installedPkgPath)) {
        violations.push(`${installedPkgPath} missing`);
        return;
      }
      const installedPkg = JSON.parse(readFileSync(installedPkgPath, "utf8")) as {
        exports?: Record<string, { types?: string; import?: string }>;
      };
      const requiredExports = (API_ONLY_EXT_PACKAGES as readonly string[]).includes(`ext-${name}`)
        ? [...API_ONLY_EXT_EXPORTS]
        : (NO_STORE_EXT_PACKAGES as readonly string[]).includes(`ext-${name}`)
          ? [...NO_STORE_EXT_EXPORTS]
          : (DECLARATIVE_VIEW_EXT_PACKAGES as readonly string[]).includes(`ext-${name}`)
            ? [...REQUIRED_EXT_EXPORTS, "./view"]
            : [...REQUIRED_EXT_EXPORTS];

      for (const subpath of requiredExports) {
        const entry = installedPkg.exports?.[subpath];
        if (!entry?.types || !entry?.import) {
          violations.push(`${pkgName} (${appName}) missing { types, import } export for "${subpath}"`);
          continue;
        }
        if (!existsSync(path.resolve(installedDir, entry.types))) {
          violations.push(`${pkgName} (${appName}) missing types target ${entry.types}`);
        }
        if (!existsSync(path.resolve(installedDir, entry.import))) {
          violations.push(`${pkgName} (${appName}) missing import target ${entry.import}`);
        }
      }

      const distDir = path.join(installedDir, "dist");
      if (!existsSync(distDir)) {
        violations.push(`${pkgName} (${appName}) missing dist/`);
        return;
      }
      for (const file of readdirSync(distDir)) {
        if (!file.endsWith(".js")) continue;
        const full = path.join(distDir, file);
        const content = readFileSync(full, "utf8");
        const rel = `apps/${appName}/node_modules/@opensecond/ext-${name}/dist/${file}`;
        for (const imp of extractImportSpecifiers(content)) {
          if (imp.startsWith("./") || imp.startsWith("../")) {
            const resolved = path.resolve(path.dirname(full), imp);
            if (!resolved.startsWith(`${distDir}${path.sep}`)) {
              violations.push(`${rel} -> escaping relative import ${imp}`);
            }
            continue;
          }
          const allowed = matchesPackage(imp, "@opensecond/client-kernel") || matchesPackage(imp, "@opensecond/api-types");
          if (!allowed) {
            violations.push(`${rel} -> forbidden import ${imp}`);
          }
        }
        const stripped = stripComments(content);
        for (const m of stripped.matchAll(DOM_GLOBAL_RE)) {
          violations.push(`${rel} -> DOM global "${m[0]}"`);
        }
      }

      const checkPlatformSubpath = (platform: "desktop" | "mobile"): void => {
        const subpath = `./${platform}`;
        const expectedTypes = `./dist/${platform}/index.d.ts`;
        const expectedImport = `./dist/${platform}/index.js`;
        const entry = installedPkg.exports?.[subpath];
        if (!entry?.types || !entry?.import) {
          violations.push(`${pkgName} (${appName}) missing { types, import } export for "${subpath}"`);
        } else {
          if (entry.types !== expectedTypes || entry.import !== expectedImport) {
            violations.push(
              `${pkgName} (${appName}) "${subpath}" export must target { types: "${expectedTypes}", import: "${expectedImport}" } (got { types: "${entry.types}", import: "${entry.import}" })`,
            );
          }
          if (!existsSync(path.resolve(installedDir, entry.types))) {
            violations.push(`${pkgName} (${appName}) missing types target ${entry.types}`);
          }
          if (!existsSync(path.resolve(installedDir, entry.import))) {
            violations.push(`${pkgName} (${appName}) missing import target ${entry.import}`);
          }
        }

        const subDir = path.join(distDir, platform);
        const subJsFiles = existsSync(subDir) ? walkJsFiles(subDir) : [];
        if (subJsFiles.length === 0) {
          violations.push(`${pkgName} (${appName}) missing dist/${platform}/**/*.js files`);
          return;
        }
        for (const full of subJsFiles) {
          const content = readFileSync(full, "utf8");
          const rel = path.relative(REPO_ROOT, full).split(path.sep).join("/");
          for (const imp of extractImportSpecifiers(content)) {
            if (/\.css(?:[?#]|$)/.test(imp)) {
              violations.push(`${rel} -> forbidden CSS import ${imp}`);
              continue;
            }
            if (imp.startsWith("./") || imp.startsWith("../")) {
              const resolved = path.resolve(path.dirname(full), imp);
              if (!resolved.startsWith(`${distDir}${path.sep}`)) {
                violations.push(`${rel} -> escaping relative import ${imp}`);
              }
              continue;
            }
            const allowed =
              imp === "react" ||
              imp === "react/jsx-runtime" ||
              matchesPackage(imp, "@opensecond/api-types") ||
              matchesPackage(imp, "@opensecond/client-kernel") ||
              matchesPackage(imp, "@opensecond/design-tokens");
            if (!allowed) {
              violations.push(`${rel} -> forbidden ${platform} import ${imp}`);
            }
          }
          if (platform === "mobile") {
            const stripped = stripComments(content);
            for (const m of stripped.matchAll(DOM_GLOBAL_RE)) {
              violations.push(`${rel} -> DOM global "${m[0]}"`);
            }
          }
        }
      };

      if (appName === "desktop" && (RICH_EXT_PACKAGES as readonly string[]).includes(name)) {
        checkPlatformSubpath("desktop");
      }
      if (appName === "mobile" && (MOBILE_UI_EXT_PACKAGES as readonly string[]).includes(name)) {
        checkPlatformSubpath("mobile");
      }
    };

    for (const name of expectedDesktop) checkAppExt("desktop", name, desktopPkg.devDependencies);
    for (const name of expectedMobile) checkAppExt("mobile", name, mobilePkg.dependencies);

    expect(violations).toEqual([]);
    expect(seenShas.size).toBe(1);
  });

  it("enforces Delete-One-Extension core-to-extension inversion guards on Desktop and Mobile", () => {
    const violations: string[] = [];

    const desktopFeatures = walkSourceFiles(path.join(REPO_ROOT, "apps", "desktop", "src", "features"));
    expect(desktopFeatures.length).toBeGreaterThan(0);
    const desktopForbiddenRe = /^(?:@\/|\.\.?\/(?:.*\/)?)plugins\/(?:focus|health)(?:\/|$)/;
    for (const file of desktopFeatures) {
      const rel = path.relative(REPO_ROOT, file);
      const content = readFileSync(file, "utf8");
      for (const spec of extractImportSpecifiers(content)) {
        if (desktopForbiddenRe.test(spec)) {
          violations.push(`${rel} -> ${spec}`);
        }
      }
    }

    const mobileSettingsPath = path.join(REPO_ROOT, "apps", "mobile", "src", "features", "settings", "SettingsGroupScreen.tsx");
    const mobileSettings = readFileSync(mobileSettingsPath, "utf8");
    for (const spec of extractImportSpecifiers(mobileSettings)) {
      if (spec.startsWith("@/features/focus") || spec === "./HealthRow" || spec.startsWith("./HealthRow.")) {
        violations.push(`apps/mobile/src/features/settings/SettingsGroupScreen.tsx -> ${spec}`);
      }
    }

    const desktopRegistryPath = path.join(REPO_ROOT, "apps", "desktop", "src", "plugins", "registry.ts");
    const desktopRegistry = readFileSync(desktopRegistryPath, "utf8");
    const registryForbiddenRe = /^\.\/(?:briefings|dark|focus|health|jisr|memory|perceive|wake)(?:\/|$)/;
    for (const spec of extractImportSpecifiers(desktopRegistry)) {
      if (registryForbiddenRe.test(spec)) {
        violations.push(`apps/desktop/src/plugins/registry.ts -> ${spec}`);
      }
    }

    const mobileRootStackPath = path.join(REPO_ROOT, "apps", "mobile", "src", "navigation", "RootStack.tsx");
    const mobileRootStack = readFileSync(mobileRootStackPath, "utf8");
    for (const spec of extractImportSpecifiers(mobileRootStack)) {
      if (
        spec.startsWith("@/features/focus") ||
        spec.startsWith("@/features/diary") ||
        spec.startsWith("@/features/cloudVm") ||
        spec.startsWith("@/features/browser")
      ) {
        violations.push(`apps/mobile/src/navigation/RootStack.tsx -> ${spec}`);
      }
    }

    for (const kernelRelPath of ["apps/desktop/src/plugins/kernel.ts", "apps/mobile/src/plugins/kernel.ts"] as const) {
      const strippedKernel = stripComments(readFileSync(path.join(REPO_ROOT, kernelRelPath), "utf8"));
      const importsHostUiToken = /\bimport\s*\{[^}]*\bHOST_UI_TOKEN\b[^}]*\}\s*from\s*["']@opensecond\/client-kernel(?:\/host)?["']/.test(
        strippedKernel,
      );
      if (!importsHostUiToken) {
        violations.push(`${kernelRelPath} must import HOST_UI_TOKEN from @opensecond/client-kernel`);
      }
      if (!/\bregisterService\(\s*HOST_UI_TOKEN\b/.test(strippedKernel)) {
        violations.push(`${kernelRelPath} must call registerService(HOST_UI_TOKEN, ...)`);
      }
    }

    const deletedFeatureDirs = [
      "apps/desktop/src/features/calendar",
      "apps/desktop/src/features/cloudVm",
      "apps/desktop/src/features/diary",
      "apps/desktop/src/features/browser",
      "apps/desktop/src/features/quickNote",
      "apps/desktop/src/features/lab",
      "apps/desktop/src/features/memory",
      "apps/desktop/src/features/teammates",
      "apps/mobile/src/features/focus",
      "apps/mobile/src/features/cloudVm",
      "apps/mobile/src/features/diary",
      "apps/mobile/src/features/browser",
      "packages/api-client",
      "packages/bot-icons",
    ] as const;
    for (const relDir of deletedFeatureDirs) {
      if (existsSync(path.join(REPO_ROOT, relDir))) {
        violations.push(`${relDir} must be deleted (superseded or migrated to opensecond/extensions)`);
      }
    }

    const desktopRoutesPath = path.join(REPO_ROOT, "apps", "desktop", "src", "app", "routes.ts");
    const desktopRoutesStripped = stripComments(readFileSync(desktopRoutesPath, "utf8"));
    const desktopRouteTypeMatch = /\bexport\s+type\s+DesktopRoute\s*=([\s\S]*?);/.exec(desktopRoutesStripped);
    expect(desktopRouteTypeMatch).not.toBeNull();
    const desktopRouteBody = desktopRouteTypeMatch?.[1] ?? "";
    const forbiddenStaticDesktopRoutes = [
      "calendar",
      "diary",
      "note",
      "browser",
      "lab",
      "memory",
      "onboarding",
      "tasks",
      "task",
      "projects",
      "goals",
      "areas",
      "plans",
      "work",
      "teammates",
    ] as const;
    for (const kind of forbiddenStaticDesktopRoutes) {
      if (new RegExp(`\\bkind\\s*:\\s*["']${kind}["']`).test(desktopRouteBody)) {
        violations.push(`apps/desktop/src/app/routes.ts DesktopRoute must not declare static vertical route kind "${kind}"`);
      }
    }

    expect(violations).toEqual([]);
  });

  it("enforces HOST_UI_TOKEN exports and prebuilt ESM/d.ts publishConfig build pipelines across all client workspace packages", () => {
    expect(HOST_UI_TOKEN_FROM_HOST.id).toBe("host.ui");
    expect(typeof createNoopHostUiFromHost).toBe("function");
    expect(HOST_UI_TOKEN_FROM_INDEX).toBe(HOST_UI_TOKEN_FROM_HOST);
    expect(createNoopHostUiFromIndex).toBe(createNoopHostUiFromHost);

    const hostStripped = stripComments(readFileSync(path.join(REPO_ROOT, "packages", "client-kernel", "src", "host.ts"), "utf8"));
    expect(hostStripped).toMatch(/\bexport\s+const\s+HOST_UI_TOKEN\b/);
    expect(hostStripped).toMatch(/\bexport\s+function\s+createNoopHostUi\b/);

    const indexStripped = stripComments(readFileSync(path.join(REPO_ROOT, "packages", "client-kernel", "src", "index.ts"), "utf8"));
    const hostReexportMatch = /\bexport\s*\{([\s\S]*?)\}\s*from\s*["']\.\/host["']/.exec(indexStripped);
    expect(hostReexportMatch).not.toBeNull();
    const hostReexports = hostReexportMatch?.[1] ?? "";
    expect(hostReexports).toMatch(/\bHOST_UI_TOKEN\b/);
    expect(hostReexports).toMatch(/\bcreateNoopHostUi\b/);

    interface SdkPackageJson {
      files?: unknown;
      exports?: unknown;
      publishConfig?: {
        main?: unknown;
        types?: unknown;
        exports?: unknown;
      };
      scripts?: Record<string, unknown>;
    }

    const discoveredWorkspacePackages = readdirSync(path.join(REPO_ROOT, "packages"))
      .filter((name) => {
        const dir = path.join(REPO_ROOT, "packages", name);
        return statSync(dir).isDirectory() && existsSync(path.join(dir, "package.json"));
      })
      .sort();
    expect(discoveredWorkspacePackages).toEqual([...ALL_WORKSPACE_PREBUILT_PACKAGES].sort());

    const violations: string[] = [];

    for (const pkg of ALL_WORKSPACE_PREBUILT_PACKAGES) {
      const pkgDir = path.join(REPO_ROOT, "packages", pkg);
      const pkgJson = JSON.parse(readFileSync(path.join(pkgDir, "package.json"), "utf8")) as SdkPackageJson;

      if (!Array.isArray(pkgJson.files) || !pkgJson.files.includes("dist") || !pkgJson.files.includes("src")) {
        violations.push(`packages/${pkg}/package.json: files must include both "dist" and "src"`);
      }

      const pc = pkgJson.publishConfig;
      if (pc?.main !== "./dist/index.js") {
        violations.push(`packages/${pkg}/package.json: publishConfig.main must be "./dist/index.js"`);
      }
      if (pc?.types !== "./dist/index.d.ts") {
        violations.push(`packages/${pkg}/package.json: publishConfig.types must be "./dist/index.d.ts"`);
      }

      if (typeof pkgJson.exports !== "object" || pkgJson.exports === null || Array.isArray(pkgJson.exports)) {
        violations.push(`packages/${pkg}/package.json: exports must be an object`);
        continue;
      }
      if (typeof pc?.exports !== "object" || pc.exports === null || Array.isArray(pc.exports)) {
        violations.push(`packages/${pkg}/package.json: publishConfig.exports must be an object`);
        continue;
      }

      const liveExports = pkgJson.exports as Record<string, unknown>;
      const publishExports = pc.exports as Record<string, unknown>;
      const liveKeys = Object.keys(liveExports).sort();
      const publishKeys = Object.keys(publishExports).sort();
      if (liveKeys.join("\0") !== publishKeys.join("\0")) {
        violations.push(
          `packages/${pkg}/package.json: publishConfig.exports keys [${publishKeys.join(", ")}] must match exports [${liveKeys.join(", ")}]`,
        );
      }

      for (const [subpath, liveEntry] of Object.entries(liveExports)) {
        const liveTarget = resolveExportEntryTarget(liveEntry);
        if (!liveTarget || !liveTarget.startsWith("./src/") || !liveTarget.endsWith(".ts")) {
          violations.push(`packages/${pkg}/package.json: export "${subpath}" must target ./src/*.ts (got ${String(liveTarget)})`);
          continue;
        }
        const stem = liveTarget.slice("./src/".length, -".ts".length);
        const expectedTypes = `./dist/${stem}.d.ts`;
        const expectedImport = `./dist/${stem}.js`;
        const pcEntry = publishExports[subpath];
        if (typeof pcEntry !== "object" || pcEntry === null || Array.isArray(pcEntry)) {
          violations.push(`packages/${pkg}/package.json: publishConfig.exports["${subpath}"] must be an object`);
          continue;
        }
        const pcRecord = pcEntry as Record<string, unknown>;
        if (pcRecord.types !== expectedTypes || pcRecord.import !== expectedImport) {
          violations.push(
            `packages/${pkg}/package.json: publishConfig.exports["${subpath}"] must equal { types: "${expectedTypes}", import: "${expectedImport}" }`,
          );
        }
      }

      if (typeof pkgJson.scripts?.build !== "string" || pkgJson.scripts.build.trim().length === 0) {
        violations.push(`packages/${pkg}/package.json: missing non-empty "build" script`);
      }
      if (typeof pkgJson.scripts?.["check:build"] !== "string" || pkgJson.scripts["check:build"].trim().length === 0) {
        violations.push(`packages/${pkg}/package.json: missing non-empty "check:build" script`);
      }
      if (typeof pkgJson.scripts?.check !== "string" || !pkgJson.scripts.check.includes("check:build")) {
        violations.push(`packages/${pkg}/package.json: "check" script must invoke "check:build"`);
      }

      const gitignorePath = path.join(pkgDir, ".gitignore");
      if (!existsSync(gitignorePath)) {
        violations.push(`packages/${pkg}/.gitignore missing`);
      } else {
        const ignoresDist = readFileSync(gitignorePath, "utf8")
          .split(/\r?\n/)
          .some((line) => {
            const trimmed = line.trim();
            return trimmed === "dist/" || trimmed === "/dist/" || trimmed === "dist";
          });
        if (!ignoresDist) {
          violations.push(`packages/${pkg}/.gitignore must ignore dist/`);
        }
      }

      const tsconfigBuildPath = path.join(pkgDir, "tsconfig.build.json");
      if (!existsSync(tsconfigBuildPath)) {
        violations.push(`packages/${pkg}/tsconfig.build.json missing`);
      }

      const prettierignorePath = path.join(pkgDir, ".prettierignore");
      if (!existsSync(prettierignorePath)) {
        violations.push(`packages/${pkg}/.prettierignore missing`);
      } else {
        const ignoresDist = readFileSync(prettierignorePath, "utf8")
          .split(/\r?\n/)
          .some((line) => {
            const trimmed = line.trim();
            return trimmed === "dist/" || trimmed === "/dist/" || trimmed === "dist";
          });
        if (!ignoresDist) {
          violations.push(`packages/${pkg}/.prettierignore must ignore dist/`);
        }
      }

      const srcFiles = walkSourceFiles(path.join(pkgDir, "src"));
      expect(srcFiles.length).toBeGreaterThan(0);
      for (const file of srcFiles) {
        const rel = path.relative(REPO_ROOT, file);
        const content = readFileSync(file, "utf8");
        for (const spec of extractImportSpecifiers(content)) {
          if ((spec.startsWith("./") || spec.startsWith("../")) && /\.[cm]?js$/.test(spec)) {
            violations.push(`${rel} -> ${spec} (use extensionless relative import for Metro compatibility)`);
          }
        }
      }
    }

    expect(violations).toEqual([]);
  });

  it("wires Mobile Health plugin to @opensecond/ext-health/view and DeclarativeExtensionView", () => {
    const healthDir = path.join(REPO_ROOT, "apps", "mobile", "src", "plugins", "health");
    const files = walkSourceFiles(healthDir).filter((file) => {
      const ext = path.extname(file);
      return ext === ".ts" || ext === ".tsx";
    });
    expect(files.length).toBeGreaterThan(0);

    let importsHealthView = false;
    let importsDeclarativeView = false;

    for (const file of files) {
      const content = readFileSync(file, "utf8");
      const stripped = stripComments(content);
      const specs = extractImportSpecifiers(content);
      if (specs.includes("@opensecond/ext-health/view")) {
        importsHealthView = true;
      }
      const hasDeclarativeImportClause =
        /\bimport\s+(?!type\s)(?:DeclarativeExtensionView\b|\{[^}]*\bDeclarativeExtensionView\b[^}]*\})/.test(stripped);
      const importsDeclarativeModule = specs.some((spec) => /(?:^|\/)DeclarativeExtensionView(?:\.[cm]?[jt]sx?)?$/.test(spec));
      if (hasDeclarativeImportClause || importsDeclarativeModule) {
        importsDeclarativeView = true;
      }
    }

    expect(importsHealthView).toBe(true);
    expect(importsDeclarativeView).toBe(true);
  });

  it("allows running a ClientKernel without tasks or after unregistering tasks with zero missing-dependency errors", async () => {
    const lifecycleEvents: readonly ClientLifecycleEvent[] = [
      { type: "boot", serverId: "srv-1" },
      { type: "foreground" },
      { type: "background" },
      { type: "network_change", online: true, link: "wifi" },
      { type: "server_change", previousServerId: "srv-1", serverId: "srv-2" },
      { type: "sign_out", previousServerId: "srv-2" },
    ];

    const makeStub = (id: string, capabilities: readonly ("lifecycle" | "ui_slots" | "events")[] = ["lifecycle"]) => ({
      manifest: {
        id,
        name: id,
        version: "0.1.0",
        description: `${id} test stub`,
        capabilities,
      },
      hooks: {
        onBoot: () => undefined,
        onForeground: () => undefined,
        onBackground: () => undefined,
        onNetworkChange: () => undefined,
        onServerChange: () => undefined,
        onSignOut: () => undefined,
      },
    });

    const withoutTasks = createClientKernel({ platform: "desktop" });
    withoutTasks.registerPlugin(makeStub("settings"));
    withoutTasks.registerPlugin(makeStub("chat"));
    withoutTasks.registerPlugin(makeStub("focus"));
    withoutTasks.registerPlugin(makeStub("ops"));

    for (const event of lifecycleEvents) {
      const result = await withoutTasks.dispatchLifecycle(event);
      expect(result.failed).toEqual([]);
      expect(result.ok).toEqual(["settings", "chat", "focus", "ops"]);
    }

    const withTasks = createClientKernel({ platform: "mobile" });
    withTasks.registerPlugin(makeStub("settings"));
    withTasks.registerPlugin(makeStub("chat"));
    withTasks.registerPlugin({
      manifest: {
        id: "tasks",
        name: "Tasks",
        version: "0.1.0",
        description: "Tasks test stub",
        capabilities: ["ui_slots", "lifecycle", "events"],
        uiSlots: [{ slot: "sidebar_section", slotId: "tasks-sidebar", title: "Tasks", priority: 50 }],
      },
      setup(ctx) {
        ctx.registerSlot("tasks-sidebar", () => Promise.resolve({ default: () => null }));
        ctx.addDisposable(ctx.onEvent({ pluginId: "tasks" }, () => undefined));
      },
    });
    withTasks.registerPlugin(makeStub("ops"));

    expect(withTasks.unregisterPlugin("tasks")).toBe(true);
    expect(withTasks.unregisterPlugin("tasks")).toBe(false);
    expect(withTasks.resolveSlots("sidebar_section").filter((s) => s.pluginId === "tasks")).toEqual([]);
    expect(withTasks.emitEvent({ topic: "tasks_changed", pluginId: "tasks" })).toBe(0);

    for (const event of lifecycleEvents) {
      const result = await withTasks.dispatchLifecycle(event);
      expect(result.failed).toEqual([]);
      expect(result.ok).toEqual(["settings", "chat", "ops"]);
    }

    const hardDepViolations: string[] = [];
    for (const pluginsRoot of [
      path.join(REPO_ROOT, "apps", "desktop", "src", "plugins"),
      path.join(REPO_ROOT, "apps", "mobile", "src", "plugins"),
    ]) {
      for (const file of walkSourceFiles(pluginsRoot)) {
        const content = stripComments(readFileSync(file, "utf8"));
        if (/dependsOn\s*:\s*\[[^\]]*["']tasks["'][^\]]*\]/.test(content)) {
          hardDepViolations.push(path.relative(REPO_ROOT, file));
        }
      }
    }
    expect(hardDepViolations).toEqual([]);
  });

  it("keeps @opensecond/client-api free of removed work-item, task, issue, and goal routes (Empty Core Phase 4)", () => {
    const pkgDir = path.join(REPO_ROOT, "packages", "client-api");
    const forbiddenFiles = ["src/workItems.ts", "src/workItems.test.ts", "src/endpoints/tasks.ts", "src/endpoints/issues.ts"] as const;
    const violations: string[] = [];

    for (const relFile of forbiddenFiles) {
      if (existsSync(path.join(pkgDir, relFile))) {
        violations.push(`packages/client-api/${relFile} must not exist`);
      }
    }

    const pkgJson = JSON.parse(readFileSync(path.join(pkgDir, "package.json"), "utf8")) as {
      exports?: Record<string, unknown>;
      publishConfig?: { exports?: Record<string, unknown> };
    };
    const forbiddenSubpaths = ["./workItems", "./endpoints/tasks", "./endpoints/issues"] as const;
    for (const subpath of forbiddenSubpaths) {
      if (pkgJson.exports && subpath in pkgJson.exports) {
        violations.push(`packages/client-api/package.json exports must not expose "${subpath}"`);
      }
      if (pkgJson.publishConfig?.exports && subpath in pkgJson.publishConfig.exports) {
        violations.push(`packages/client-api/package.json publishConfig.exports must not expose "${subpath}"`);
      }
    }

    const indexSpecs = extractImportSpecifiers(readFileSync(path.join(pkgDir, "src", "index.ts"), "utf8"));
    for (const forbidden of ["./workItems", "./endpoints/tasks", "./endpoints/issues"] as const) {
      if (indexSpecs.includes(forbidden)) {
        violations.push(`packages/client-api/src/index.ts must not reference "${forbidden}"`);
      }
    }

    const endpointsIndexSpecs = extractImportSpecifiers(readFileSync(path.join(pkgDir, "src", "endpoints", "index.ts"), "utf8"));
    for (const forbidden of ["./tasks", "./issues", "../workItems"] as const) {
      if (endpointsIndexSpecs.includes(forbidden)) {
        violations.push(`packages/client-api/src/endpoints/index.ts must not reference "${forbidden}"`);
      }
    }

    const scopesContent = readFileSync(path.join(pkgDir, "src", "endpoints", "scopes.ts"), "utf8");
    if (/\/api\/goals(?:\/|["'`]|$)/.test(scopesContent)) {
      violations.push("packages/client-api/src/endpoints/scopes.ts must not contain /api/goals/ paths");
    }

    expect(violations).toEqual([]);
  });

  it("keeps @opensecond/client-sync free of extension-owned work-item stores/selectors/view-models and limits MIRROR_TABLES to the 11 Core tables (Empty Core Phase 4)", () => {
    const pkgDir = path.join(REPO_ROOT, "packages", "client-sync");
    const forbiddenFiles = [
      "src/stores/tasks.ts",
      "src/stores/workItems.ts",
      "src/workItemPresentation.ts",
      "src/workItemPresentation.test.ts",
      "src/workItemSelectors.ts",
      "src/workItemSelectors.test.ts",
      "src/workItemsMirror.test.ts",
      "src/needsViewModel.ts",
      "src/needsViewModel.test.ts",
    ] as const;
    const violations: string[] = [];

    for (const relFile of forbiddenFiles) {
      if (existsSync(path.join(pkgDir, relFile))) {
        violations.push(`packages/client-sync/${relFile} must not exist`);
      }
    }

    const pkgJson = JSON.parse(readFileSync(path.join(pkgDir, "package.json"), "utf8")) as {
      exports?: Record<string, unknown>;
      publishConfig?: { exports?: Record<string, unknown> };
    };
    const forbiddenSubpaths = [
      "./stores/tasks",
      "./stores/workItems",
      "./workItemPresentation",
      "./workItemSelectors",
      "./needsViewModel",
    ] as const;
    for (const subpath of forbiddenSubpaths) {
      if (pkgJson.exports && subpath in pkgJson.exports) {
        violations.push(`packages/client-sync/package.json exports must not expose "${subpath}"`);
      }
      if (pkgJson.publishConfig?.exports && subpath in pkgJson.publishConfig.exports) {
        violations.push(`packages/client-sync/package.json publishConfig.exports must not expose "${subpath}"`);
      }
    }

    const indexSpecs = extractImportSpecifiers(readFileSync(path.join(pkgDir, "src", "index.ts"), "utf8"));
    for (const forbidden of forbiddenSubpaths) {
      if (indexSpecs.includes(forbidden)) {
        violations.push(`packages/client-sync/src/index.ts must not reference "${forbidden}"`);
      }
    }

    const schemaStripped = stripComments(readFileSync(path.join(pkgDir, "src", "schema.ts"), "utf8"));
    const mirrorTablesMatch = /\bexport\s+const\s+MIRROR_TABLES\s*=\s*\[([\s\S]*?)\]\s*as\s+const\s*;/.exec(schemaStripped);
    expect(mirrorTablesMatch).not.toBeNull();
    const mirrorTables = [...(mirrorTablesMatch?.[1] ?? "").matchAll(/["']([^"']+)["']/g)].map((m) => m[1] ?? "");
    expect(mirrorTables).toHaveLength(11);
    expect(mirrorTables).toEqual([...CORE_MIRROR_TABLES]);
    expect(mirrorTables.filter((t) => t.startsWith("work_item_"))).toEqual([]);

    const createdWorkItemTables = [...schemaStripped.matchAll(/\bCREATE\s+TABLE\s+(?:IF\s+NOT\s+EXISTS\s+)?(work_item_\w+)/gi)].map(
      (m) => m[1] ?? "",
    );
    expect(createdWorkItemTables).toEqual([]);

    expect(violations).toEqual([]);
  });

  it("keeps apps/desktop Core empty of extracted tasks/issues/projects/goals/needs/working/workStrip/weekly directories and chat task files (Empty Core Phase 5)", () => {
    const desktopSrc = path.join(REPO_ROOT, "apps", "desktop", "src");
    const forbiddenDirs = [
      "features/tasks",
      "features/issues",
      "features/projects",
      "features/goals",
      "features/needsYou",
      "features/working",
      "features/workStrip",
      "features/weekly",
    ] as const;
    const forbiddenFiles = [
      "features/chat/ThreadUpdateRow.tsx",
      "features/chat/threadUpdates.ts",
      "features/chat/threadUpdateDetect.ts",
      "features/chat/BranchTaskDialog.tsx",
      "features/chat/ProposalCards.tsx",
      "features/chat/LivePlanDock.tsx",
    ] as const;
    const violations: string[] = [];

    for (const relDir of forbiddenDirs) {
      if (existsSync(path.join(desktopSrc, relDir))) {
        violations.push(`apps/desktop/src/${relDir} must not exist (owned by @opensecond/ext-tasks/desktop)`);
      }
    }
    for (const relFile of forbiddenFiles) {
      if (existsSync(path.join(desktopSrc, relFile))) {
        violations.push(`apps/desktop/src/${relFile} must not exist (owned by @opensecond/ext-tasks/desktop)`);
      }
    }

    expect(violations).toEqual([]);
  });

  it("keeps apps/mobile Core empty of extracted tasks/issues/needsYou/liveWork directories, chat task files, and task API endpoints (Empty Core Phase 6)", () => {
    const mobileSrc = path.join(REPO_ROOT, "apps", "mobile", "src");
    const forbiddenDirs = ["features/tasks", "features/issues", "features/needsYou", "features/liveWork", "plugins/needs-you"] as const;
    const forbiddenFiles = [
      "features/chat/ThreadUpdateRow.tsx",
      "features/chat/threadUpdates.ts",
      "features/chat/IssueBlocks.tsx",
      "features/chat/issuesChannel.ts",
      "features/chat/TrackIssueSheet.tsx",
      "features/chat/ProposalCards.tsx",
      "features/chat/LivePlanDock.tsx",
      "features/chat/BranchSheet.tsx",
      "features/chat/IssueQuickChips.tsx",
      "features/chat/proposals.ts",
      "api/endpoints/tasks.ts",
      "api/endpoints/taskViews.ts",
      "api/endpoints/issues.ts",
    ] as const;
    const violations: string[] = [];

    for (const relDir of forbiddenDirs) {
      if (existsSync(path.join(mobileSrc, relDir))) {
        violations.push(`apps/mobile/src/${relDir} must not exist (owned by @opensecond/ext-tasks/mobile)`);
      }
    }
    for (const relFile of forbiddenFiles) {
      if (existsSync(path.join(mobileSrc, relFile))) {
        violations.push(`apps/mobile/src/${relFile} must not exist (owned by @opensecond/ext-tasks/mobile)`);
      }
    }

    expect(violations).toEqual([]);
  });

  it("keeps apps/desktop Core empty of extracted Bots & Teammates and bot-icons files (Empty Core Agents Phase 4)", () => {
    const violations: string[] = [];
    if (existsSync(path.join(REPO_ROOT, "packages", "bot-icons"))) {
      violations.push("packages/bot-icons must not exist (moved into @opensecond/ext-agents/icons)");
    }

    const desktopSrc = path.join(REPO_ROOT, "apps", "desktop", "src");
    const forbiddenDirs = ["features/teammates", "features/chat/multiAgent"] as const;
    const forbiddenFiles = [
      "design-system/theme/cast.ts",
      "design-system/primitives/TeammateAvatar.tsx",
      "design-system/primitives/AgentMentionChip.tsx",
      "features/chat/LivingHairBot.tsx",
      "features/chat/HatchBotDialog.tsx",
      "features/chat/AgentRosterPopover.tsx",
      "features/chat/AddTeammateAsk.tsx",
      "features/chat/DelegationGroupCard.tsx",
      "features/chat/DelegationChildSlideOver.tsx",
      "features/chat/sidebar/AgentInfoInspector.tsx",
      "features/settings/AgentBrainEditor.tsx",
      "features/settings/w6/W6TeammatesPrivacy.tsx",
      "features/shell/LiveAgentPill.tsx",
      "features/onboarding/starterTeammates.ts",
    ] as const;

    for (const relDir of forbiddenDirs) {
      if (existsSync(path.join(desktopSrc, relDir))) {
        violations.push(`apps/desktop/src/${relDir} must not exist (owned by @opensecond/ext-agents/desktop)`);
      }
    }
    for (const relFile of forbiddenFiles) {
      if (existsSync(path.join(desktopSrc, relFile))) {
        violations.push(`apps/desktop/src/${relFile} must not exist (owned by @opensecond/ext-agents/desktop)`);
      }
    }

    const desktopPkg = JSON.parse(readFileSync(path.join(REPO_ROOT, "apps", "desktop", "package.json"), "utf8")) as {
      dependencies?: Record<string, string>;
      devDependencies?: Record<string, string>;
    };
    if ("@opensecond/bot-icons" in (desktopPkg.dependencies ?? {}) || "@opensecond/bot-icons" in (desktopPkg.devDependencies ?? {})) {
      violations.push("apps/desktop/package.json must not depend on @opensecond/bot-icons");
    }

    const desktopRoutes = stripComments(readFileSync(path.join(desktopSrc, "app", "routes.ts"), "utf8"));
    if (/\bkind\s*:\s*["']teammates["']/.test(desktopRoutes)) {
      violations.push('apps/desktop/src/app/routes.ts must not declare static kind: "teammates"');
    }

    expect(violations).toEqual([]);
  });
});
