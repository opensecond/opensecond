// @vitest-environment node
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import {
  CURRENT_USER_DATA_DIR,
  LEGACY_USER_DATA_DIR,
  migrateLegacyUserData,
  OLDER_USER_DATA_DIR,
  type UserDataMigrationFs,
} from "./userDataMigration.ts";

const tempDirs: string[] = [];

function makeTempAppData(): string {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "opensecond-userdata-migration-"));
  tempDirs.push(dir);
  return dir;
}

function seedLegacyUserData(legacyDir: string): void {
  fs.mkdirSync(path.join(legacyDir, "offline-cache", "srv"), { recursive: true, mode: 0o700 });
  fs.mkdirSync(path.join(legacyDir, "Local Storage", "leveldb"), { recursive: true });
  fs.writeFileSync(path.join(legacyDir, "sessions.vault.json"), '{"http://127.0.0.1:18990":{"encrypted":false,"data":"e30="}}', {
    encoding: "utf8",
    mode: 0o600,
  });
  fs.writeFileSync(path.join(legacyDir, "accounts.vault.json"), '{"accounts":[]}', { encoding: "utf8", mode: 0o600 });
  fs.writeFileSync(path.join(legacyDir, "window-prefs.json"), '{"closeToTray":true}', "utf8");
  fs.writeFileSync(path.join(legacyDir, "lock-prefs.json"), '{"enabled":true}', { encoding: "utf8", mode: 0o600 });
  fs.writeFileSync(path.join(legacyDir, "offline-cache", "srv", "workspace.json"), '{"version":1}', { encoding: "utf8", mode: 0o600 });
  fs.writeFileSync(path.join(legacyDir, "Local Storage", "leveldb", "CURRENT"), "MANIFEST-000001\n", "utf8");
}

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) fs.rmSync(dir, { recursive: true, force: true });
  }
});

describe("migrateLegacyUserData", () => {
  it("atomically moves legacy userData and preserves vaults, nested cache, storage, and 0600 permissions", () => {
    const appDataDir = makeTempAppData();
    const legacyDir = path.join(appDataDir, LEGACY_USER_DATA_DIR);
    const targetDir = path.join(appDataDir, CURRENT_USER_DATA_DIR);
    seedLegacyUserData(legacyDir);

    const result = migrateLegacyUserData({ appDataDir, currentUserDataDir: targetDir });

    expect(result).toEqual({
      status: "migrated",
      method: "rename",
      from: legacyDir,
      to: targetDir,
    });
    expect(fs.existsSync(legacyDir)).toBe(false);
    expect(fs.readFileSync(path.join(targetDir, "sessions.vault.json"), "utf8")).toContain("18990");
    expect(fs.readFileSync(path.join(targetDir, "accounts.vault.json"), "utf8")).toBe('{"accounts":[]}');
    expect(fs.readFileSync(path.join(targetDir, "window-prefs.json"), "utf8")).toBe('{"closeToTray":true}');
    expect(fs.readFileSync(path.join(targetDir, "lock-prefs.json"), "utf8")).toBe('{"enabled":true}');
    expect(fs.readFileSync(path.join(targetDir, "offline-cache", "srv", "workspace.json"), "utf8")).toBe('{"version":1}');
    expect(fs.readFileSync(path.join(targetDir, "Local Storage", "leveldb", "CURRENT"), "utf8")).toBe("MANIFEST-000001\n");
    if (process.platform !== "win32") {
      expect(fs.statSync(path.join(targetDir, "sessions.vault.json")).mode & 0o777).toBe(0o600);
      expect(fs.statSync(path.join(targetDir, "accounts.vault.json")).mode & 0o777).toBe(0o600);
      expect(fs.statSync(path.join(targetDir, "lock-prefs.json")).mode & 0o777).toBe(0o600);
      expect(fs.statSync(path.join(targetDir, "offline-cache", "srv", "workspace.json")).mode & 0o777).toBe(0o600);
    }
  });

  it("migrates cleanly when target directory was pre-created as an empty directory", () => {
    const appDataDir = makeTempAppData();
    const legacyDir = path.join(appDataDir, LEGACY_USER_DATA_DIR);
    const targetDir = path.join(appDataDir, CURRENT_USER_DATA_DIR);
    seedLegacyUserData(legacyDir);
    fs.mkdirSync(targetDir, { recursive: true });

    const result = migrateLegacyUserData({ appDataDir, currentUserDataDir: targetDir });

    expect(result).toEqual({
      status: "migrated",
      method: "rename",
      from: legacyDir,
      to: targetDir,
    });
    expect(fs.existsSync(legacyDir)).toBe(false);
    expect(fs.readFileSync(path.join(targetDir, "window-prefs.json"), "utf8")).toBe('{"closeToTray":true}');
  });

  it("skips without overwriting when target already contains saved data", () => {
    const appDataDir = makeTempAppData();
    const legacyDir = path.join(appDataDir, LEGACY_USER_DATA_DIR);
    const targetDir = path.join(appDataDir, CURRENT_USER_DATA_DIR);
    seedLegacyUserData(legacyDir);
    fs.mkdirSync(targetDir, { recursive: true });
    fs.writeFileSync(path.join(targetDir, "sessions.vault.json"), '{"existing":true}', "utf8");

    const result = migrateLegacyUserData({ appDataDir, currentUserDataDir: targetDir });

    expect(result).toEqual({
      status: "skipped",
      reason: "target-exists",
      from: legacyDir,
      to: targetDir,
    });
    expect(fs.readFileSync(path.join(targetDir, "sessions.vault.json"), "utf8")).toBe('{"existing":true}');
    expect(fs.existsSync(path.join(legacyDir, "sessions.vault.json"))).toBe(true);
  });

  it("skips when legacy directory does not exist or is a file instead of a directory", () => {
    const appDataDir = makeTempAppData();
    const legacyDir = path.join(appDataDir, LEGACY_USER_DATA_DIR);
    const targetDir = path.join(appDataDir, CURRENT_USER_DATA_DIR);

    expect(migrateLegacyUserData({ appDataDir, currentUserDataDir: targetDir })).toEqual({
      status: "skipped",
      reason: "legacy-missing",
      from: legacyDir,
      to: targetDir,
    });

    fs.mkdirSync(path.dirname(legacyDir), { recursive: true });
    fs.writeFileSync(legacyDir, "not a directory", "utf8");

    expect(migrateLegacyUserData({ appDataDir, currentUserDataDir: targetDir })).toEqual({
      status: "skipped",
      reason: "legacy-missing",
      from: legacyDir,
      to: targetDir,
    });
    expect(fs.existsSync(targetDir)).toBe(false);
  });

  it("skips when legacy directory exists but is empty", () => {
    const appDataDir = makeTempAppData();
    const legacyDir = path.join(appDataDir, LEGACY_USER_DATA_DIR);
    const targetDir = path.join(appDataDir, CURRENT_USER_DATA_DIR);
    fs.mkdirSync(legacyDir, { recursive: true });

    const result = migrateLegacyUserData({ appDataDir, currentUserDataDir: targetDir });

    expect(result).toEqual({
      status: "skipped",
      reason: "legacy-empty",
      from: legacyDir,
      to: targetDir,
    });
    expect(fs.existsSync(targetDir)).toBe(false);
  });

  it("skips when a custom userData path is active", () => {
    const appDataDir = makeTempAppData();
    const legacyDir = path.join(appDataDir, LEGACY_USER_DATA_DIR);
    const targetDir = path.join(appDataDir, CURRENT_USER_DATA_DIR);
    const customDir = path.join(appDataDir, "custom-profile");
    seedLegacyUserData(legacyDir);

    const result = migrateLegacyUserData({ appDataDir, currentUserDataDir: customDir });

    expect(result).toEqual({
      status: "skipped",
      reason: "custom-user-data-dir",
      from: legacyDir,
      to: targetDir,
    });
    expect(fs.existsSync(targetDir)).toBe(false);
    expect(fs.existsSync(path.join(legacyDir, "sessions.vault.json"))).toBe(true);
  });

  it("falls back to atomic staging copy when rename fails with EXDEV", () => {
    const appDataDir = makeTempAppData();
    const legacyDir = path.join(appDataDir, LEGACY_USER_DATA_DIR);
    const targetDir = path.join(appDataDir, CURRENT_USER_DATA_DIR);
    seedLegacyUserData(legacyDir);

    const fsImpl: UserDataMigrationFs = {
      lstatSync: (p) => fs.lstatSync(p),
      readdirSync: (p) => fs.readdirSync(p),
      mkdirSync: (p, opts) => fs.mkdirSync(p, opts),
      rmdirSync: (p) => fs.rmdirSync(p),
      renameSync: (fromPath, toPath) => {
        if (fromPath === legacyDir) {
          const err = new Error("cross-device link not permitted") as NodeJS.ErrnoException;
          err.code = "EXDEV";
          throw err;
        }
        fs.renameSync(fromPath, toPath);
      },
      cpSync: (fromPath, toPath, opts) => fs.cpSync(fromPath, toPath, opts),
      rmSync: (p, opts) => fs.rmSync(p, opts),
    };

    const result = migrateLegacyUserData({ appDataDir, currentUserDataDir: targetDir, fsImpl });

    expect(result).toEqual({
      status: "migrated",
      method: "copy",
      from: legacyDir,
      to: targetDir,
    });
    expect(fs.readFileSync(path.join(targetDir, "sessions.vault.json"), "utf8")).toContain("18990");
    expect(fs.readFileSync(path.join(targetDir, "offline-cache", "srv", "workspace.json"), "utf8")).toBe('{"version":1}');
    if (process.platform !== "win32") {
      expect(fs.statSync(path.join(targetDir, "sessions.vault.json")).mode & 0o777).toBe(0o600);
    }
  });

  it("cleans up partial staging directory and returns failed without throwing if copy fallback fails", () => {
    const appDataDir = makeTempAppData();
    const legacyDir = path.join(appDataDir, LEGACY_USER_DATA_DIR);
    const targetDir = path.join(appDataDir, CURRENT_USER_DATA_DIR);
    seedLegacyUserData(legacyDir);

    let capturedStaging = "";
    const fsImpl: UserDataMigrationFs = {
      lstatSync: (p) => fs.lstatSync(p),
      readdirSync: (p) => fs.readdirSync(p),
      mkdirSync: (p, opts) => fs.mkdirSync(p, opts),
      rmdirSync: (p) => fs.rmdirSync(p),
      renameSync: () => {
        const err = new Error("operation not permitted") as NodeJS.ErrnoException;
        err.code = "EPERM";
        throw err;
      },
      cpSync: (_fromPath, toPath) => {
        capturedStaging = toPath;
        fs.mkdirSync(toPath, { recursive: true });
        fs.writeFileSync(path.join(toPath, "partial"), "incomplete", "utf8");
        throw new Error("disk full");
      },
      rmSync: (p, opts) => fs.rmSync(p, opts),
    };

    const result = migrateLegacyUserData({ appDataDir, currentUserDataDir: targetDir, fsImpl });

    expect(result).toEqual({
      status: "failed",
      from: legacyDir,
      to: targetDir,
      error: "disk full",
    });
    expect(capturedStaging).not.toBe("");
    expect(fs.existsSync(capturedStaging)).toBe(false);
    expect(fs.existsSync(targetDir)).toBe(false);
    expect(fs.existsSync(path.join(legacyDir, "sessions.vault.json"))).toBe(true);
  });

  it("names the folders the app used before the rename", () => {
    expect(LEGACY_USER_DATA_DIR).toBe("@emberhut/desktop");
    expect(OLDER_USER_DATA_DIR).toBe("@emberhut/desktop-electron");
    expect(CURRENT_USER_DATA_DIR).toBe("@opensecond/desktop");
  });

  it("moves the older @emberhut/desktop-electron folder when it is the only one there", () => {
    const appDataDir = makeTempAppData();
    const olderDir = path.join(appDataDir, OLDER_USER_DATA_DIR);
    const targetDir = path.join(appDataDir, CURRENT_USER_DATA_DIR);
    seedLegacyUserData(olderDir);

    const result = migrateLegacyUserData({ appDataDir, currentUserDataDir: targetDir });

    expect(result).toEqual({ status: "migrated", method: "rename", from: olderDir, to: targetDir });
    expect(fs.readFileSync(path.join(targetDir, "window-prefs.json"), "utf8")).toBe('{"closeToTray":true}');
  });

  it("prefers @emberhut/desktop over the older folder and leaves the older one alone", () => {
    const appDataDir = makeTempAppData();
    const legacyDir = path.join(appDataDir, LEGACY_USER_DATA_DIR);
    const olderDir = path.join(appDataDir, OLDER_USER_DATA_DIR);
    const targetDir = path.join(appDataDir, CURRENT_USER_DATA_DIR);
    seedLegacyUserData(legacyDir);
    fs.mkdirSync(olderDir, { recursive: true });
    fs.writeFileSync(path.join(olderDir, "window-prefs.json"), '{"closeToTray":false}', "utf8");

    const result = migrateLegacyUserData({ appDataDir, currentUserDataDir: targetDir });

    expect(result).toEqual({ status: "migrated", method: "rename", from: legacyDir, to: targetDir });
    expect(fs.readFileSync(path.join(targetDir, "window-prefs.json"), "utf8")).toBe('{"closeToTray":true}');
    expect(fs.readFileSync(path.join(olderDir, "window-prefs.json"), "utf8")).toBe('{"closeToTray":false}');
  });
});
