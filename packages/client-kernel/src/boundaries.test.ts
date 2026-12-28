import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../../..");

const PURE_PACKAGES = [
  "api-types",
  "bot-icons",
  "connect",
  "content-core",
  "client-api",
  "client-kernel",
  "client-live",
  "client-sync",
  "design-tokens",
  "tool-lines",
] as const;

const LAYER0_PACKAGES = ["api-types", "bot-icons", "content-core", "design-tokens", "tool-lines"] as const;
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

const DOM_GLOBAL_RE =
  /(?<![.\w$])(?:window|document|HTMLElement|HTMLCanvasElement|CanvasRenderingContext2D|ImageData|OffscreenCanvas|DOMParser|localStorage|sessionStorage|navigator)\b/g;

const WAVE_SHARED_SUBPATHS = [
  { pkg: "content-core", subpath: "./thumbHash", expectedTarget: "./src/thumbHash.ts", layer: 0 },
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

const DECLARATIVE_VIEW_EXT_PACKAGES = ["ext-health", "ext-briefings", "ext-perceive", "ext-wake", "ext-jisr", "ext-dark"] as const;

const CLIENT_API_ENDPOINT_SUBPATHS = [
  { subpath: "./endpoints", expectedTarget: "./src/endpoints/index.ts" },
  { subpath: "./endpoints/agents", expectedTarget: "./src/endpoints/agents.ts" },
  { subpath: "./endpoints/approvals", expectedTarget: "./src/endpoints/approvals.ts" },
  { subpath: "./endpoints/chat", expectedTarget: "./src/endpoints/chat.ts" },
  { subpath: "./endpoints/issues", expectedTarget: "./src/endpoints/issues.ts" },
  { subpath: "./endpoints/ops", expectedTarget: "./src/endpoints/ops.ts" },
  { subpath: "./endpoints/providers", expectedTarget: "./src/endpoints/providers.ts" },
  { subpath: "./endpoints/roomNotifications", expectedTarget: "./src/endpoints/roomNotifications.ts" },
  { subpath: "./endpoints/sessions", expectedTarget: "./src/endpoints/sessions.ts" },
  { subpath: "./endpoints/spaces", expectedTarget: "./src/endpoints/spaces.ts" },
  { subpath: "./endpoints/threads", expectedTarget: "./src/endpoints/threads.ts" },
] as const;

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

  it("exposes @opensecond/content-core/thumbHash, @opensecond/connect/failover, and @opensecond/client-kernel/perf in package.json exports and enforces Layer 0/1 purity", () => {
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

  it("exposes all 11 @opensecond/client-api/endpoints* subpaths in package.json exports and enforces Layer 1 purity", () => {
    expect((LAYER1_PACKAGES as readonly string[]).includes("client-api")).toBe(true);

    const pkgDir = path.join(REPO_ROOT, "packages", "client-api");
    const srcRoot = path.join(pkgDir, "src");
    const pkgJson = JSON.parse(readFileSync(path.join(pkgDir, "package.json"), "utf8")) as { exports?: unknown };
    const exportsField = pkgJson.exports;
    expect(typeof exportsField === "object" && exportsField !== null && !Array.isArray(exportsField)).toBe(true);
    const exportsObj = exportsField as Record<string, unknown>;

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

  it("keeps Desktop wired to @opensecond/client-kernel via apps/desktop/src/plugins/kernel.ts", () => {
    const kernelFile = path.join(REPO_ROOT, "apps", "desktop", "src", "plugins", "kernel.ts");
    expect(existsSync(kernelFile)).toBe(true);
    const content = readFileSync(kernelFile, "utf8");
    const specs = extractImportSpecifiers(content);
    expect(specs).toContain("@opensecond/client-kernel");
    expect(stripComments(content)).toMatch(/\bcreateClientKernel\b/);
  });
});

describe("Client Extension Host SDK and Delete-One-Extension boundaries (ADR 0051)", () => {
  it("consumes all 12 built-in extensions from SHA-pinned opensecond/extensions with zero in-tree packages/ext-* dirs", () => {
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

    const expectedDesktop = ["briefings", "dark", "focus", "health", "jisr", "memory", "perceive", "wake"] as const;
    const expectedMobile = ["browser", "cloud-vm", "diary", "focus", "health", "ops"] as const;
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
      const requiredExports = (DECLARATIVE_VIEW_EXT_PACKAGES as readonly string[]).includes(`ext-${name}`)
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

    expect(violations).toEqual([]);
  });
});
