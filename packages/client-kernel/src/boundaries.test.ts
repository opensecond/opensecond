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

const LAYER0_PACKAGES = ["api-types", "bot-icons", "content-core", "tool-lines"] as const;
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

function extractImportSpecifiers(source: string): string[] {
  const withoutComments = source.replace(/\/\*[\s\S]*?\*\//g, "").replace(/^\s*\/\/.*$/gm, "");
  const specs: string[] = [];
  for (const match of withoutComments.matchAll(IMPORT_RE)) {
    const spec = match[1] ?? match[2];
    if (spec) specs.push(spec);
  }
  return specs;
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
});
