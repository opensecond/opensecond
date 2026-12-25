import { readdirSync, readFileSync, statSync } from "node:fs";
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
  "client-sync",
  "design-tokens",
  "tool-lines",
] as const;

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

  it("keeps @opensecond/client-kernel, @opensecond/client-sync, and @opensecond/client-api framework-neutral (no React, RN, Expo, Electron, or Node I/O)", () => {
    const violations: string[] = [];
    for (const pkg of ["client-kernel", "client-sync", "client-api"] as const) {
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
});
