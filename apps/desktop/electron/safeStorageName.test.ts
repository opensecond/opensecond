// @vitest-environment node
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { legacyAppName, readSafeStorageName, SAFE_STORAGE_NAME_FILE, safeStorageNameAfter } from "./safeStorageName.ts";
import { CURRENT_USER_DATA_DIR, LEGACY_USER_DATA_DIR, OLDER_USER_DATA_DIR, migrateLegacyUserData } from "./userDataMigration.ts";

const tempDirs: string[] = [];

function makeAppData(): string {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "opensecond-safe-storage-"));
  tempDirs.push(dir);
  return dir;
}

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) fs.rmSync(dir, { recursive: true, force: true });
  }
});

describe("safeStorageNameAfter", () => {
  it("keeps the old app name for the vaults' key of a data folder moved from before the rename, on every start", () => {
    const appData = makeAppData();
    const legacy = path.join(appData, LEGACY_USER_DATA_DIR);
    const current = path.join(appData, CURRENT_USER_DATA_DIR);
    fs.mkdirSync(legacy, { recursive: true });
    fs.writeFileSync(path.join(legacy, "sessions.vault.json"), "{}");

    const moved = migrateLegacyUserData({ appDataDir: appData, currentUserDataDir: current });
    expect(safeStorageNameAfter(moved, appData, current)).toBe("@emberhut/desktop");
    expect(fs.readFileSync(path.join(current, SAFE_STORAGE_NAME_FILE), "utf8").trim()).toBe("@emberhut/desktop");

    const next = migrateLegacyUserData({ appDataDir: appData, currentUserDataDir: current });
    expect(next.status).toBe("skipped");
    expect(safeStorageNameAfter(next, appData, current)).toBe("@emberhut/desktop");
  });

  it("names the older folder's app for its own key", () => {
    const appData = makeAppData();
    expect(legacyAppName(appData, path.join(appData, OLDER_USER_DATA_DIR))).toBe("@emberhut/desktop-electron");
    expect(legacyAppName(appData, path.join(appData, CURRENT_USER_DATA_DIR))).toBeNull();
    expect(legacyAppName(appData, path.join(appData, "elsewhere"))).toBeNull();
  });

  it("uses the app's own name for a new install, and for a file naming anything else", () => {
    const appData = makeAppData();
    const current = path.join(appData, CURRENT_USER_DATA_DIR);
    const fresh = migrateLegacyUserData({ appDataDir: appData, currentUserDataDir: current });
    expect(safeStorageNameAfter(fresh, appData, current)).toBeNull();
    expect(fs.existsSync(path.join(current, SAFE_STORAGE_NAME_FILE))).toBe(false);

    fs.mkdirSync(current, { recursive: true });
    fs.writeFileSync(path.join(current, SAFE_STORAGE_NAME_FILE), "Some Other App\n");
    expect(readSafeStorageName(current)).toBeNull();
  });
});
