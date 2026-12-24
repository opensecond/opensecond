// @vitest-environment node
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { migrateLegacyHutData, nodeHutMigrationFs, type HutMigrationFs } from "./hutMigration.ts";
import {
  RUNNER_NAMES,
  RunnerSidecar,
  LEGACY_RUNNER_NAMES,
  nodeSidecarFs,
  resolveRunnerPaths,
  type RunnerPaths,
  type ProcessRunner,
} from "./runnerSidecar.ts";

const tempDirs: string[] = [];

function tempHome(): { home: string; env: Record<string, string> } {
  const home = fs.mkdtempSync(path.join(os.tmpdir(), "opensecond-hut-migration-"));
  tempDirs.push(home);
  return {
    home,
    env: {
      XDG_DATA_HOME: path.join(home, "data"),
      XDG_STATE_HOME: path.join(home, "state"),
      XDG_CONFIG_HOME: path.join(home, "config"),
    },
  };
}

function seedLegacyHut(legacy: RunnerPaths, state: object = { port: 18990, pid: 777, keep: { whenClosed: false, atLogin: false } }): void {
  fs.mkdirSync(path.join(legacy.secretsDir), { recursive: true, mode: 0o700 });
  fs.writeFileSync(legacy.machineKeyPath, "machine-secret-key", { mode: 0o600 });
  fs.writeFileSync(legacy.databasePath, "sqlite main file");
  fs.writeFileSync(`${legacy.databasePath}-wal`, "sqlite wal");
  fs.writeFileSync(`${legacy.databasePath}-shm`, "sqlite shm");
  fs.writeFileSync(path.join(legacy.secretsDir, "openai"), "sk-test", { mode: 0o600 });
  fs.writeFileSync(legacy.statePath, JSON.stringify(state));
}

function listTree(dir: string): string[] {
  return fs.readdirSync(dir, { recursive: true, encoding: "utf8" }).sort();
}

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) fs.rmSync(dir, { recursive: true, force: true });
  }
});

describe("migrateLegacyHutData", () => {
  it("names the hut's folders, database and services from before the rename", () => {
    const mac = resolveRunnerPaths("darwin", "/Users/example", {}, LEGACY_RUNNER_NAMES);
    expect(mac.dataDir).toBe("/Users/example/Library/Application Support/Emberhut/Hut");
    expect(mac.databasePath).toBe("/Users/example/Library/Application Support/Emberhut/Hut/emberhut.db");
    expect(mac.launchAgentPath).toBe("/Users/example/Library/LaunchAgents/com.emberhut.hut.plist");
    const linux = resolveRunnerPaths("linux", "/home/example", {}, LEGACY_RUNNER_NAMES);
    expect(linux.dataDir).toBe("/home/example/.local/share/emberhut/hut");
    expect(linux.systemdUnitPath).toBe("/home/example/.config/systemd/user/emberhut-hut.service");
    expect(resolveRunnerPaths("linux", "/home/example", {})).toEqual(resolveRunnerPaths("linux", "/home/example", {}, RUNNER_NAMES));
  });

  it("copies the machine key, the database with its WAL and the secrets, and leaves the old folder as it was", () => {
    const { home, env } = tempHome();
    const legacy = resolveRunnerPaths("linux", home, env, LEGACY_RUNNER_NAMES);
    const current = resolveRunnerPaths("linux", home, env);
    seedLegacyHut(legacy);
    const before = listTree(legacy.dataDir);

    const result = migrateLegacyHutData({ legacy, current });

    expect(result).toEqual({ status: "migrated", from: legacy.dataDir, to: current.dataDir, setAside: null });
    expect(fs.readFileSync(current.machineKeyPath, "utf8")).toBe("machine-secret-key");
    expect(fs.readFileSync(current.databasePath, "utf8")).toBe("sqlite main file");
    expect(fs.readFileSync(`${current.databasePath}-wal`, "utf8")).toBe("sqlite wal");
    expect(fs.existsSync(`${current.databasePath}-shm`)).toBe(false);
    expect(fs.existsSync(path.join(current.dataDir, "emberhut.db"))).toBe(false);
    expect(fs.readFileSync(path.join(current.secretsDir, "openai"), "utf8")).toBe("sk-test");
    if (process.platform !== "win32") {
      expect(fs.statSync(current.machineKeyPath).mode & 0o777).toBe(0o600);
    }
    expect(listTree(legacy.dataDir)).toEqual(before);
    expect(fs.readFileSync(`${legacy.databasePath}-shm`, "utf8")).toBe("sqlite shm");
    expect(fs.readdirSync(path.dirname(current.dataDir)).filter((n) => n.includes("migrating"))).toEqual([]);
  });

  it("keeps a rollback journal with its database", () => {
    const { home, env } = tempHome();
    const legacy = resolveRunnerPaths("linux", home, env, LEGACY_RUNNER_NAMES);
    const current = resolveRunnerPaths("linux", home, env);
    seedLegacyHut(legacy);
    fs.rmSync(`${legacy.databasePath}-wal`);
    fs.writeFileSync(`${legacy.databasePath}-journal`, "hot journal");

    expect(migrateLegacyHutData({ legacy, current }).status).toBe("migrated");

    expect(fs.readFileSync(`${current.databasePath}-journal`, "utf8")).toBe("hot journal");
    expect(fs.readdirSync(current.dataDir).filter((n) => n.startsWith("emberhut"))).toEqual([]);
  });

  it("sets aside a new folder that holds no machine yet instead of deleting it", () => {
    const { home, env } = tempHome();
    const legacy = resolveRunnerPaths("linux", home, env, LEGACY_RUNNER_NAMES);
    const current = resolveRunnerPaths("linux", home, env);
    seedLegacyHut(legacy);
    fs.mkdirSync(current.dataDir, { recursive: true });
    fs.writeFileSync(current.databasePath, "");
    fs.writeFileSync(current.statePath, '{"port":18990}');

    const result = migrateLegacyHutData({ legacy, current, now: () => 42 });

    expect(result.status).toBe("migrated");
    const aside = result.status === "migrated" ? result.setAside : null;
    expect(aside).toBe(`${current.dataDir}.before-migration-${process.pid}-42`);
    expect(fs.readFileSync(path.join(aside ?? "", "hut.json"), "utf8")).toBe('{"port":18990}');
    expect(fs.readFileSync(current.machineKeyPath, "utf8")).toBe("machine-secret-key");
  });

  it("never touches a new folder that already holds a machine", () => {
    const { home, env } = tempHome();
    const legacy = resolveRunnerPaths("linux", home, env, LEGACY_RUNNER_NAMES);
    const current = resolveRunnerPaths("linux", home, env);
    seedLegacyHut(legacy);
    fs.mkdirSync(current.dataDir, { recursive: true });
    fs.writeFileSync(current.machineKeyPath, "new-key");

    expect(migrateLegacyHutData({ legacy, current })).toEqual({
      status: "skipped",
      reason: "target-in-use",
      from: legacy.dataDir,
      to: current.dataDir,
    });
    expect(fs.readFileSync(current.machineKeyPath, "utf8")).toBe("new-key");
  });

  it("does nothing without an old machine", () => {
    const { home, env } = tempHome();
    const legacy = resolveRunnerPaths("linux", home, env, LEGACY_RUNNER_NAMES);
    const current = resolveRunnerPaths("linux", home, env);
    expect(migrateLegacyHutData({ legacy, current })).toEqual({
      status: "skipped",
      reason: "nothing-to-move",
      from: legacy.dataDir,
      to: current.dataDir,
    });
    expect(fs.existsSync(current.dataDir)).toBe(false);
  });

  it("puts back a folder it set aside and removes its staging copy when the move fails", () => {
    const { home, env } = tempHome();
    const legacy = resolveRunnerPaths("linux", home, env, LEGACY_RUNNER_NAMES);
    const current = resolveRunnerPaths("linux", home, env);
    seedLegacyHut(legacy);
    fs.mkdirSync(current.dataDir, { recursive: true });
    fs.writeFileSync(current.statePath, '{"port":18991}');
    const failing: HutMigrationFs = {
      ...nodeHutMigrationFs,
      rename: (from, to) => {
        if (to === current.dataDir && from.includes("migrating")) throw new Error("disk full");
        fs.renameSync(from, to);
      },
    };

    const result = migrateLegacyHutData({ legacy, current, fsImpl: failing });

    expect(result).toEqual({ status: "failed", from: legacy.dataDir, to: current.dataDir, error: "disk full" });
    expect(fs.readFileSync(current.statePath, "utf8")).toBe('{"port":18991}');
    expect(fs.readdirSync(path.dirname(current.dataDir)).sort()).toEqual(["hut"]);
    expect(fs.existsSync(legacy.machineKeyPath)).toBe(true);
  });
});

describe("RunnerSidecar's first start after the rename", () => {
  function fakeRunner(calls: string[][], alive: { value: boolean }): ProcessRunner {
    return {
      spawnDetachedLog: () => {
        alive.value = true;
        return { pid: 5150, hasExited: () => false, kill: () => undefined };
      },
      runSync: (prog, args) => {
        calls.push([prog, ...args]);
        return { ok: true, stdout: "", stderr: "" };
      },
      terminatePid: () => undefined,
      isPidAlive: () => false,
    };
  }

  it("takes the old Keep Lit unit off, moves the data, starts on it and puts Keep Lit back under the new name", async () => {
    const { home, env } = tempHome();
    const legacy = resolveRunnerPaths("linux", home, env, LEGACY_RUNNER_NAMES);
    const current = resolveRunnerPaths("linux", home, env);
    seedLegacyHut(legacy, { port: 18990, pid: 777, keep: { whenClosed: true, atLogin: true } });
    fs.mkdirSync(path.dirname(legacy.systemdUnitPath ?? ""), { recursive: true });
    fs.writeFileSync(legacy.systemdUnitPath ?? "", "[Unit]\nDescription=Emberhut personal server\n");
    const calls: string[][] = [];
    const alive = { value: false };

    const sidecar = new RunnerSidecar({
      platform: "linux",
      paths: current,
      legacyPaths: legacy,
      binaryPath: "/usr/local/bin/opensecond-server",
      runner: fakeRunner(calls, alive),
      prober: {
        checkHealth: (port) => Promise.resolve(alive.value && port === 18990),
        probeMachineId: () => Promise.resolve(null),
      },
      fs: nodeSidecarFs,
      pollIntervalMs: 5,
      startTimeoutMs: 500,
      stopTimeoutMs: 100,
      resolveShellPath: () => null,
      resolveAgentCommand: () => "claude",
    });

    const started = await sidecar.start();

    expect(started.error).toBeNull();
    expect(started.running).toBe(true);
    expect(sidecar.lastMigration?.status).toBe("migrated");
    expect(calls).toContainEqual(["systemctl", "--user", "disable", "--now", "emberhut-hut.service"]);
    expect(fs.existsSync(legacy.systemdUnitPath ?? "")).toBe(false);
    expect(fs.readFileSync(current.machineKeyPath, "utf8")).toBe("machine-secret-key");
    const state = JSON.parse(fs.readFileSync(current.statePath, "utf8")) as { pid?: number; keep?: object };
    expect(state.pid).toBe(5150);
    expect(state.keep).toEqual({ whenClosed: true, atLogin: true });
    expect(fs.readFileSync(current.systemdUnitPath ?? "", "utf8")).toContain("/opensecond/hut/opensecond.db");
    expect(calls).toContainEqual(["systemctl", "--user", "enable", "opensecond-hut.service"]);
    expect(fs.existsSync(legacy.machineKeyPath)).toBe(true);
  });

  it("doesn't start, or make a new machine, while the old hut still answers", async () => {
    const { home, env } = tempHome();
    const legacy = resolveRunnerPaths("linux", home, env, LEGACY_RUNNER_NAMES);
    const current = resolveRunnerPaths("linux", home, env);
    seedLegacyHut(legacy, { port: 18995, pid: 777 });
    const calls: string[][] = [];

    const sidecar = new RunnerSidecar({
      platform: "linux",
      paths: current,
      legacyPaths: legacy,
      binaryPath: "/usr/local/bin/opensecond-server",
      runner: fakeRunner(calls, { value: false }),
      prober: {
        checkHealth: (port) => Promise.resolve(port === 18995),
        probeMachineId: (port) => Promise.resolve(port === 18995 ? "old-machine" : null),
      },
      fs: nodeSidecarFs,
      pollIntervalMs: 5,
      startTimeoutMs: 200,
      stopTimeoutMs: 30,
      resolveShellPath: () => null,
      resolveAgentCommand: () => "claude",
    });

    const started = await sidecar.start();

    expect(started.error).toContain("still running on port 18995");
    expect(fs.existsSync(current.dataDir)).toBe(false);
    expect(fs.existsSync(legacy.machineKeyPath)).toBe(true);
  });
});
