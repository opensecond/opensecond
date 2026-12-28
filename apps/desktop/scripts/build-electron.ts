import { build } from "esbuild";
import { existsSync, mkdirSync, rmSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { accountBuildEnv } from "./accountBuildEnv.ts";

const root = fileURLToPath(new URL("..", import.meta.url));
const outMain = `${root}dist/main`;
const outPreload = `${root}dist/preload`;

rmSync(outMain, { recursive: true, force: true });
rmSync(outPreload, { recursive: true, force: true });
mkdirSync(outMain, { recursive: true });
mkdirSync(outPreload, { recursive: true });

// The hosted account's settings, from this build's environment, baked into the main bundle (see accountBuildEnv.ts).
// The app's own environment still wins when it names a whole provider.
const account = accountBuildEnv(process.env);
if (account.missing.length > 0) {
  process.stderr.write(
    `[build-electron] the account settings are incomplete, so this build has no default provider: ${account.missing.join(", ")} unset\n`,
  );
}

await build({
  absWorkingDir: root,
  entryPoints: { index: "electron/main.ts" },
  outdir: "dist/main",
  define: { __OPENSECOND_BUILD_ACCOUNT_ENV__: JSON.stringify(account.values) },
  bundle: true,
  platform: "node",
  target: "node22",
  format: "cjs",
  outExtension: { ".js": ".cjs" },
  external: ["electron"],
  charset: "utf8",
  legalComments: "none",
  minify: true,
  keepNames: true,
  logLevel: "warning",
});

// Joining a Home as a Device (finding or fetching the worker program, and its join): loaded by the main process
// only when someone joins, so it stays out of the main bundle.
await build({
  absWorkingDir: root,
  entryPoints: { "worker-join": "electron/workerJoin.ts" },
  outdir: "dist/main",
  bundle: true,
  platform: "node",
  target: "node22",
  format: "cjs",
  outExtension: { ".js": ".cjs" },
  external: ["electron"],
  charset: "utf8",
  legalComments: "none",
  minify: true,
  keepNames: true,
  logLevel: "warning",
});

// A Home reached over its sealed relay (the encrypted session, pairing, route racing): loaded by the main process only
// when the app first opens such a Home, so it stays out of the main bundle.
await build({
  absWorkingDir: root,
  entryPoints: { "sealed-homes": "electron/sealedHomes.ts" },
  outdir: "dist/main",
  bundle: true,
  platform: "node",
  target: "node22",
  format: "cjs",
  outExtension: { ".js": ".cjs" },
  external: ["electron"],
  charset: "utf8",
  legalComments: "none",
  minify: true,
  keepNames: true,
  logLevel: "warning",
});

// The local SQLite mirror cache (node:sqlite + @opensecond/client-sync-node): loaded by the main process only on the
// first mirror IPC call, so it stays out of the main bundle.
await build({
  absWorkingDir: root,
  entryPoints: { "mirror-cache": "electron/mirrorCache.ts" },
  outdir: "dist/main",
  bundle: true,
  platform: "node",
  target: "node22",
  format: "cjs",
  outExtension: { ".js": ".cjs" },
  external: ["electron"],
  charset: "utf8",
  legalComments: "none",
  minify: true,
  keepNames: true,
  logLevel: "warning",
});

// Persistent SHA-256 keyed media disk cache: loaded lazily on first media-cache IPC call.
await build({
  absWorkingDir: root,
  entryPoints: { "media-cache": "electron/mediaCache.ts" },
  outdir: "dist/main",
  bundle: true,
  platform: "node",
  target: "node22",
  format: "cjs",
  outExtension: { ".js": ".cjs" },
  external: ["electron"],
  charset: "utf8",
  legalComments: "none",
  minify: true,
  keepNames: true,
  logLevel: "warning",
});

await build({
  absWorkingDir: root,
  entryPoints: { index: "electron/preload.ts" },
  outdir: "dist/preload",
  bundle: true,
  platform: "node",
  target: "node22",
  format: "cjs",
  outExtension: { ".js": ".cjs" },
  external: ["electron"],
  charset: "utf8",
  legalComments: "none",
  minify: true,
  keepNames: true,
  logLevel: "warning",
});

const expected = [
  `${outMain}/index.cjs`,
  `${outMain}/worker-join.cjs`,
  `${outMain}/sealed-homes.cjs`,
  `${outMain}/mirror-cache.cjs`,
  `${outMain}/media-cache.cjs`,
  `${outPreload}/index.cjs`,
];
for (const file of expected) {
  if (!existsSync(file)) {
    throw new Error(`Expected Electron bundle missing: ${file}`);
  }
}
