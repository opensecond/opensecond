import fs from "node:fs";
import path from "node:path";
import { LEGACY_USER_DATA_DIRS, type UserDataMigrationResult } from "./userDataMigration.ts";

/**
 * The file in the app's data folder naming the app name its encrypted vaults' key is kept under, when that is the name
 * from before the rename (Emberhut is now OpenSecond).
 *
 * `safeStorage` keeps its key in the system's store under the app's name: macOS's Keychain (`<name> Safe Storage`) and
 * Linux's secret service. The data folder moved with the rename, but a key looked up under the new name isn't there,
 * so every session, the device's identity and each Home's pin would no longer open. A data folder moved from before
 * the rename keeps the old name for its key, for good; a new install uses the app's own.
 */
export const SAFE_STORAGE_NAME_FILE = "safe-storage-name";

/** What reading and writing the file needs. */
export interface SafeStorageNameFs {
  readFileSync: (filePath: string, encoding: "utf8") => string;
  writeFileSync: (filePath: string, data: string, options: { mode: number }) => void;
}

/** The app name from before the rename that a migrated data folder `from` (in `appDataDir`) had, or null. */
export function legacyAppName(appDataDir: string, from: string): string | null {
  const name = path.relative(appDataDir, from).split(path.sep).join("/");
  return LEGACY_USER_DATA_DIRS.includes(name) ? name : null;
}

/** The name the vaults' key is kept under, as `userDataDir` records it; null for the app's own. */
export function readSafeStorageName(userDataDir: string, fsImpl: SafeStorageNameFs = fs): string | null {
  try {
    const name = fsImpl.readFileSync(path.join(userDataDir, SAFE_STORAGE_NAME_FILE), "utf8").trim();
    return LEGACY_USER_DATA_DIRS.includes(name) ? name : null;
  } catch {
    return null;
  }
}

/**
 * After the data folder's migration (`result`): records the old app name in the moved folder, then returns the name
 * the vaults' key is kept under (null for the app's own). A folder moved on an earlier start keeps what it recorded.
 */
export function safeStorageNameAfter(
  result: UserDataMigrationResult,
  appDataDir: string,
  userDataDir: string,
  fsImpl: SafeStorageNameFs = fs,
): string | null {
  const moved = result.status === "migrated" ? legacyAppName(appDataDir, result.from) : null;
  if (moved !== null) {
    try {
      fsImpl.writeFileSync(path.join(userDataDir, SAFE_STORAGE_NAME_FILE), `${moved}\n`, { mode: 0o600 });
    } catch {
      // Not recorded: this start still uses the old name, a later one the app's own (as without this file)
    }
    return moved;
  }
  return readSafeStorageName(userDataDir, fsImpl);
}
