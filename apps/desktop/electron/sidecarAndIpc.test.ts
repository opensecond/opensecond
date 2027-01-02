// @vitest-environment node
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { describe, expect, it } from "vitest";
import { CredentialStore, normalizeServerKey } from "./credentials.ts";
import {
  buildLaunchAgentPlist,
  buildSidecarPathEnv,
  buildSystemdUnit,
  databaseUrlFromPath,
  findServerBinary,
  RunnerSidecar,
  parsePairOutput,
  resolveRunnerPaths,
  shouldAutoStartLocalServer,
  type LoopbackProber,
  type ProcessRunner,
  type SidecarFs,
} from "./runnerSidecar.ts";
import { accountPairFailure, isSafeExternalUrl, PickedFileRegistry } from "./ipc.ts";

describe("RunnerSidecar paths, discovery, and lifecycle", () => {
  it("resolves ADR 0030 paths across macOS, Windows, and Linux", () => {
    const mac = resolveRunnerPaths("darwin", "/home/example", {});
    expect(mac.dataDir).toBe("/home/example/Library/Application Support/OpenSecond/Hut");
    expect(mac.logPath).toBe("/home/example/Library/Logs/OpenSecond/hut.log");

    const win = resolveRunnerPaths("win32", "C:\\Users\\example", { LOCALAPPDATA: "C:\\Users\\example\\AppData\\Local" });
    expect(win.dataDir).toContain("OpenSecond");
    expect(win.dataDir).toContain("Hut");

    const linux = resolveRunnerPaths("linux", "/home/example", {
      XDG_DATA_HOME: "/home/example/custom-data",
      XDG_STATE_HOME: "/home/example/custom-state",
    });
    expect(linux.dataDir).toBe("/home/example/custom-data/opensecond/hut");
    expect(linux.logPath).toBe("/home/example/custom-state/opensecond/hut.log");
  });

  it("percent-encodes spaces and special characters in sqlite URLs", () => {
    expect(databaseUrlFromPath("/home/example/Application Support/OpenSecond/opensecond.db")).toBe(
      "sqlite:///home/example/Application%20Support/OpenSecond/opensecond.db",
    );
    expect(databaseUrlFromPath("/home/example/a?b#c/opensecond.db")).toBe("sqlite:///home/example/a%3Fb%23c/opensecond.db");
  });

  it("matches the Rust database URL encoder for Windows drive paths", () => {
    expect(databaseUrlFromPath("C:\\Users\\Ada\\opensecond.db")).toBe("sqlite://C%3A%5CUsers%5CAda%5Copensecond.db");
    expect(databaseUrlFromPath("d:\\René #1\\100%.db")).toBe("sqlite://d%3A%5CRen%C3%A9%20%231%5C100%25.db");
    expect(databaseUrlFromPath("D:/folder/File.db")).toBe("sqlite://D%3A/folder/File.db");
  });

  it("searches macOS bundle, beside exe, then OPENSECOND_SERVER_BIN", () => {
    const execs = new Set(["/opt/bin/opensecond-server"]);
    const found = findServerBinary({
      platform: "linux",
      exePath: "/app/opensecond-desktop",
      env: { OPENSECOND_SERVER_BIN: "/opt/bin/opensecond-server" },
      isExecutableFile: (p) => execs.has(p),
    });
    expect(found).toBe("/opt/bin/opensecond-server");

    const macFound = findServerBinary({
      platform: "darwin",
      exePath: "/Applications/OpenSecond.app/Contents/MacOS/OpenSecond",
      env: {},
      isExecutableFile: (p) => p === "/Applications/OpenSecond.app/Contents/MacOS/opensecond-server",
    });
    expect(macFound).toBe("/Applications/OpenSecond.app/Contents/MacOS/opensecond-server");
  });

  it("parses pair --json output and legacy text pairing codes", () => {
    expect(parsePairOutput('{"code":"WXYZ-2345","expiresAt":"2026-12-03T10:00:00Z"}')).toEqual({
      code: "WXYZ-2345",
      expiresAt: "2026-12-03T10:00:00Z",
    });
    expect(parsePairOutput("Pairing code: ABCD-EFGH\n")).toEqual({ code: "ABCD-EFGH" });
    expect(parsePairOutput("no code here")).toBeNull();
  });

  it("skips ports used by strangers, spawns on next free port, pairs, and drains cleanly on quit", async () => {
    const files = new Map<string, string>();
    const fakeFs: SidecarFs = {
      exists: (target) => files.has(target),
      isExecutableFile: (target) => target === "/usr/local/bin/opensecond-server",
      ensureDirPrivate: () => undefined,
      ensureFilePrivate: (target) => {
        if (!files.has(target)) files.set(target, "");
      },
      readText: (target) => files.get(target) ?? null,
      writeTextPrivate: (target, content) => {
        files.set(target, content);
      },
    };

    let alive = false;
    const spawnedCalls: string[][] = [];
    const spawnedEnvs: Array<Record<string, string>> = [];
    const syncCalls: string[][] = [];
    const terminatedPids: number[] = [];

    const runner: ProcessRunner = {
      spawnDetachedLog: (_prog, args, _cwd, env) => {
        spawnedCalls.push(args);
        spawnedEnvs.push(env);
        alive = true;
        return {
          pid: 4242,
          hasExited: () => !alive,
          kill: () => {
            alive = false;
          },
        };
      },
      runSync: (_prog, args) => {
        syncCalls.push(args);
        if (args[0] === "pair") {
          return { ok: true, stdout: '{"code":"MINT-9876"}\n', stderr: "" };
        }
        return { ok: true, stdout: "machine-abc\n", stderr: "" };
      },
      terminatePid: (pid) => {
        terminatedPids.push(pid);
        alive = false;
      },
      isPidAlive: () => alive,
    };

    const prober: LoopbackProber = {
      checkHealth: (port) => {
        if (port === 18990) return Promise.resolve(true); // Occupied by another server
        if (port === 18991 && alive) return Promise.resolve(true);
        return Promise.resolve(false);
      },
      probeMachineId: (port) => Promise.resolve(port === 18990 ? "stranger-machine" : "machine-abc"),
    };

    const paths = resolveRunnerPaths("linux", "/home/example", {});
    // Exercise the Windows database argument independently of the host running Vitest.
    paths.databasePath = "C:\\Users\\Ada\\opensecond.db";
    const dbUrl = "sqlite://C%3A%5CUsers%5CAda%5Copensecond.db";
    files.set(paths.machineKeyPath, "key");

    const sidecar = new RunnerSidecar({
      platform: "linux",
      paths,
      binaryPath: "/usr/local/bin/opensecond-server",
      runner,
      prober,
      fs: fakeFs,
      pollIntervalMs: 5,
      startTimeoutMs: 500,
      stopTimeoutMs: 500,
      resolveShellPath: () => "/custom/shell/bin",
      resolveAgentCommand: () => "/custom/shell/bin/claude",
    });

    const started = await sidecar.start();
    expect(started.running).toBe(true);
    expect(started.port).toBe(18991);
    expect(spawnedCalls[0]).toContain("127.0.0.1:18991");
    expect(spawnedCalls[0]).toContain("--agent-command");
    expect(spawnedCalls[0]).toContain("/custom/shell/bin/claude");
    expect(spawnedEnvs[0]?.PATH).toContain(".cargo");
    expect(spawnedEnvs[0]?.PATH).toContain("/custom/shell/bin");
    expect(syncCalls.some((c) => c[0] === "id" && c[1] === "--machine-key")).toBe(true);

    const paired = await sidecar.pairCode();
    expect(paired.code).toBe("MINT-9876");
    const serve = spawnedCalls.find((args) => args[0] === "serve") ?? [];
    expect(serve).toContain("--database-url");
    expect(serve[serve.indexOf("--database-url") + 1]).toBe(dbUrl);
    expect(syncCalls).toContainEqual(["pair", "--json", "--database-url", dbUrl]);

    sidecar.letGoOnQuit();
    expect(terminatedPids).toEqual([4242]);
  });

  it("writes systemd unit and launchd plist on Keep Lit toggle and cleans them up when disabled", async () => {
    const files = new Map<string, string>();
    const syncCommands: Array<{ prog: string; args: string[] }> = [];
    const linuxPaths = resolveRunnerPaths("linux", "/home/example", {});
    files.set(linuxPaths.machineKeyPath, "k");

    const fakeFs: SidecarFs = {
      exists: (t) => files.has(t),
      isExecutableFile: () => true,
      ensureDirPrivate: () => undefined,
      ensureFilePrivate: () => undefined,
      readText: (t) => files.get(t) ?? null,
      writeTextPrivate: (t, c) => {
        files.set(t, c);
      },
      removeFile: (t) => {
        files.delete(t);
      },
    };

    const linuxSidecar = new RunnerSidecar({
      platform: "linux",
      paths: linuxPaths,
      binaryPath: "/usr/local/bin/opensecond-server",
      runner: {
        spawnDetachedLog: () => ({ pid: 99, hasExited: () => false, kill: () => undefined }),
        runSync: (prog, args) => {
          syncCommands.push({ prog, args });
          return { ok: true, stdout: "", stderr: "" };
        },
        terminatePid: () => undefined,
        isPidAlive: () => true,
      },
      prober: {
        checkHealth: () => Promise.resolve(true),
        probeMachineId: () => Promise.resolve("m"),
      },
      fs: fakeFs,
      resolveShellPath: () => "/custom/linuxbrew/bin",
      resolveAgentCommand: () => "/home/example/.local/bin/claude",
    });

    await linuxSidecar.setKeepLit({ whenClosed: true, atLogin: true });
    expect(files.has(linuxPaths.systemdUnitPath!)).toBe(true);
    expect(files.get(linuxPaths.systemdUnitPath!)).toContain("UMask=0077");
    expect(files.get(linuxPaths.systemdUnitPath!)).toContain('"--agent-command" "/home/example/.local/bin/claude"');
    expect(files.get(linuxPaths.systemdUnitPath!)).toContain("/custom/linuxbrew/bin");
    expect(syncCommands.some((c) => c.prog === "systemctl" && c.args.includes("enable"))).toBe(true);

    await linuxSidecar.setKeepLit({ whenClosed: false, atLogin: false });
    expect(files.has(linuxPaths.systemdUnitPath!)).toBe(false);
    expect(syncCommands.some((c) => c.prog === "systemctl" && c.args.includes("disable"))).toBe(true);

    const plist = buildLaunchAgentPlist({
      binary: "/Applications/OpenSecond.app/Contents/MacOS/opensecond-server",
      args: ["serve", "--listen", "127.0.0.1:18990"],
      dataDir: "/Users/example/Library/Application Support/OpenSecond/Hut",
      logPath: "/Users/example/Library/Logs/OpenSecond/hut.log",
      pathEnv: buildSidecarPathEnv("darwin", "/Users/example", "/usr/bin"),
      atLogin: true,
    });
    expect(plist).toContain("ai.opensecond.hut");
    expect(plist).toContain("<key>RunAtLoad</key><true/>");
    const unit = buildSystemdUnit({
      binary: "/usr/bin/opensecond-server",
      args: ["serve"],
      dataDir: "/var/lib/opensecond",
      logPath: "/var/log/hut.log",
      pathEnv: "/usr/bin:/bin",
    });
    expect(unit).toContain("ExecStart=");
  });

  it("reads log tail lines and preserves process when Keep Lit is enabled", async () => {
    const files = new Map<string, string>();
    const paths = resolveRunnerPaths("linux", "/home/example", {});
    files.set(paths.machineKeyPath, "key");
    files.set(paths.logPath, ["line-1", "line-2", "line-3", "line-4"].join("\n"));
    files.set(paths.statePath, JSON.stringify({ pid: 9001, keep: { whenClosed: false, atLogin: false } }));

    const terminated: number[] = [];
    const sidecar = new RunnerSidecar({
      platform: "linux",
      paths,
      binaryPath: "/usr/local/bin/opensecond-server",
      runner: {
        spawnDetachedLog: () => ({ pid: 9001, hasExited: () => false, kill: () => undefined }),
        runSync: () => ({ ok: true, stdout: "", stderr: "" }),
        terminatePid: (pid) => terminated.push(pid),
        isPidAlive: () => true,
      },
      prober: {
        checkHealth: () => Promise.resolve(true),
        probeMachineId: () => Promise.resolve("machine-abc"),
      },
      fs: {
        exists: (t) => files.has(t),
        isExecutableFile: () => true,
        ensureDirPrivate: () => undefined,
        ensureFilePrivate: () => undefined,
        readText: (t) => files.get(t) ?? null,
        writeTextPrivate: (t, c) => {
          files.set(t, c);
        },
      },
    });

    expect(sidecar.readLogs(2)).toBe("line-3\nline-4");

    const updated = await sidecar.setKeepLit({ whenClosed: true, atLogin: false });
    expect(updated.keep).toEqual({ whenClosed: true, atLogin: false });

    sidecar.letGoOnQuit();
    expect(terminated).toEqual([]);
  });
});

describe("CredentialStore and external URL security", () => {
  it("encrypts, reads, normalizes keys, and clears sessions via safeStorage backend", () => {
    const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "eh-vault-"));
    const vaultPath = path.join(tmpDir, "vault.json");
    const store = new CredentialStore(vaultPath, {
      isAvailable: () => true,
      encrypt: (plain) => Buffer.from(`enc:${plain}`, "utf8"),
      decrypt: (buf) => buf.toString("utf8").replace(/^enc:/, ""),
    });

    expect(normalizeServerKey("http://127.0.0.1:18990///")).toBe("http://127.0.0.1:18990");

    store.setSession({
      serverUrl: "http://127.0.0.1:18990/",
      accessToken: "secret-access-token",
      refreshToken: "secret-refresh-token",
      deviceId: 7,
    });
    expect(store.listServers()).toEqual(["http://127.0.0.1:18990"]);

    const loaded = store.getSession("http://127.0.0.1:18990");
    expect(loaded?.accessToken).toBe("secret-access-token");
    expect(loaded?.deviceId).toBe(7);

    const diskContent = fs.readFileSync(vaultPath, "utf8");
    expect(diskContent).not.toContain("secret-access-token");

    store.clearSession("http://127.0.0.1:18990");
    expect(store.getSession("http://127.0.0.1:18990")).toBeNull();
    fs.rmSync(tmpDir, { recursive: true, force: true });
  });

  it("keeps the sealed Homes' sessions saved under their address from before the rename", () => {
    const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "eh-vault-"));
    const vaultPath = path.join(tmpDir, "vault.json");
    const store = new CredentialStore(vaultPath, {
      isAvailable: () => true,
      encrypt: (plain) => Buffer.from(`enc:${plain}`, "utf8"),
      decrypt: (buf) => buf.toString("utf8").replace(/^enc:/, ""),
    });
    const home = "a".repeat(32);
    const other = "b".repeat(32);
    const seal = (value: object | string) => ({
      encrypted: true,
      data: Buffer.from(`enc:${typeof value === "string" ? value : JSON.stringify(value)}`).toString("base64"),
    });
    fs.writeFileSync(
      vaultPath,
      JSON.stringify({
        [`emberhut-home://${home}`]: seal({ serverUrl: `emberhut-home://${home}`, accessToken: "old-home", deviceId: 3 }),
        [`emberhut-home://${other}`]: seal({ serverUrl: `emberhut-home://${other}`, accessToken: "stale", deviceId: 4 }),
        [`opensecond-home://${other}`]: seal({ serverUrl: `opensecond-home://${other}`, accessToken: "current", deviceId: 5 }),
        "http://127.0.0.1:18990": seal({ serverUrl: "http://127.0.0.1:18990", accessToken: "local", deviceId: 1 }),
        "app:lastServer": seal(`emberhut-home://${home}`),
        "secret:opensecond.device.identity.v1": seal("seed"),
      }),
    );

    expect(store.adoptLegacyHomeKeys()).toBe(2);

    expect(store.listServers().sort()).toEqual(["http://127.0.0.1:18990", `opensecond-home://${home}`, `opensecond-home://${other}`]);
    expect(store.getSession(`opensecond-home://${home}`)).toMatchObject({
      accessToken: "old-home",
      serverUrl: `opensecond-home://${home}`,
    });
    expect(store.getSession(`opensecond-home://${other}`)?.accessToken).toBe("current");
    expect(store.getLastServer()).toBe(`opensecond-home://${home}`);
    expect(store.getSecret("opensecond.device.identity.v1")).toBe("seed");
    expect(store.adoptLegacyHomeKeys()).toBe(0);
    fs.rmSync(tmpDir, { recursive: true, force: true });
  });

  it("allows only https, http, and mailto URLs for shell.openExternal", () => {
    expect(isSafeExternalUrl("https://opensecond.ai/docs")).toBe(true);
    expect(isSafeExternalUrl("http://127.0.0.1:18990")).toBe(true);
    expect(isSafeExternalUrl("mailto:support@example.com")).toBe(true);
    expect(isSafeExternalUrl("javascript:alert(1)")).toBe(false);
    expect(isSafeExternalUrl("file:///etc/passwd")).toBe(false);
    expect(isSafeExternalUrl("data:text/html,hello")).toBe(false);
    expect(isSafeExternalUrl("not a url")).toBe(false);
  });

  it("restricts IPC picked file reads strictly to granted dialog paths", () => {
    const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "eh-pick-"));
    const allowed = path.join(tmpDir, "notes.txt");
    const ungranted = path.join(tmpDir, "secret.txt");
    fs.writeFileSync(allowed, "hello world", "utf8");
    fs.writeFileSync(ungranted, "nope", "utf8");

    const registry = new PickedFileRegistry();
    expect(() => registry.readGranted(allowed)).toThrow("not granted");
    registry.grant([allowed]);
    expect(() => registry.readGranted(ungranted)).toThrow("not granted");

    const read = registry.readGranted(allowed);
    expect(read.name).toBe("notes.txt");
    expect(read.mimeType).toBe("text/plain");
    expect(new TextDecoder().decode(read.bytes)).toBe("hello world");

    fs.rmSync(tmpDir, { recursive: true, force: true });
  });

  it("auto-starts the bundled local server silently on loopback-paired machines only, never on Day-0", () => {
    // First launch: nothing starts until onboarding's "Start on this computer".
    expect(shouldAutoStartLocalServer({ hasBinary: true, savedServerUrls: [], env: {} })).toBe(false);
    expect(shouldAutoStartLocalServer({ hasBinary: true, savedServerUrls: ["http://127.0.0.1:18990"], env: {} })).toBe(true);
    expect(shouldAutoStartLocalServer({ hasBinary: true, savedServerUrls: ["https://remote.example.com"], env: {} })).toBe(false);
    expect(
      shouldAutoStartLocalServer({
        hasBinary: true,
        savedServerUrls: [],
        env: { OPENSECOND_DISABLE_AUTO_START: "1" },
      }),
    ).toBe(false);
    expect(shouldAutoStartLocalServer({ hasBinary: false, savedServerUrls: [], env: {} })).toBe(false);
  });
});

describe("account pairing failures", () => {
  /** An error as the connect layer's `AccountPairError` carries it across the sealed-homes chunk. */
  const refused = (status: number, message: string) => Object.assign(new Error(message), { status });

  it("sends a Home that refused 403 or 404, or never answered, to its pairing code", () => {
    expect(accountPairFailure(refused(403, "This Home belongs to another account."))).toEqual({
      ok: false,
      wantsCode: true,
      status: 403,
      message: "This Home belongs to another account.",
    });
    expect(accountPairFailure(refused(404, "Not linked."))).toMatchObject({ wantsCode: true, status: 404 });
    expect(accountPairFailure(new Error("Sealed session closed (6): not-paired"))).toMatchObject({ wantsCode: true, status: null });
  });

  it("keeps a sign-in or a busy directory as a refusal to show, with no code", () => {
    expect(accountPairFailure(refused(401, "Sign in again."))).toEqual({
      ok: false,
      wantsCode: false,
      status: 401,
      message: "Sign in again.",
    });
    expect(accountPairFailure(refused(503, "Try again in a minute."))).toMatchObject({ wantsCode: false, status: 503 });
    expect(accountPairFailure("odd")).toMatchObject({ wantsCode: true, message: "Pairing with your account failed." });
  });
});
