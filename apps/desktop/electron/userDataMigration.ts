import fs from "node:fs";
import path from "node:path";

/**
 * Electron userData directory name before the rename (Emberhut is now OpenSecond): the package was `@emberhut/desktop`,
 * so every existing install keeps its sessions, vaults and settings here.
 */
export const LEGACY_USER_DATA_DIR = "@emberhut/desktop";
/** The name before that, when the desktop package was `@emberhut/desktop-electron`. */
export const OLDER_USER_DATA_DIR = "@emberhut/desktop-electron";
/** Every earlier userData directory name, the one to prefer first. */
export const LEGACY_USER_DATA_DIRS: readonly string[] = [LEGACY_USER_DATA_DIR, OLDER_USER_DATA_DIR];
/** Current Electron userData directory name for `@opensecond/desktop`. */
export const CURRENT_USER_DATA_DIR = "@opensecond/desktop";

export interface UserDataMigrationFs {
  lstatSync: (targetPath: string) => fs.Stats;
  readdirSync: (dirPath: string) => string[];
  mkdirSync: (dirPath: string, options: { recursive: true }) => void;
  rmdirSync: (dirPath: string) => void;
  renameSync: (fromPath: string, toPath: string) => void;
  cpSync: (fromPath: string, toPath: string, options: { recursive: true; preserveTimestamps: true; verbatimSymlinks?: true }) => void;
  rmSync: (targetPath: string, options: { recursive: true; force: true }) => void;
}

export interface UserDataMigrationOptions {
  appDataDir: string;
  currentUserDataDir?: string;
  fsImpl?: UserDataMigrationFs;
}

export type UserDataMigrationResult =
  | { status: "migrated"; method: "rename" | "copy"; from: string; to: string }
  | {
      status: "skipped";
      reason: "custom-user-data-dir" | "legacy-missing" | "legacy-empty" | "target-exists";
      from: string;
      to: string;
    }
  | { status: "failed"; from: string; to: string; error: string };

function isNotFoundError(err: unknown): boolean {
  return typeof err === "object" && err !== null && "code" in err && (err as { code?: unknown }).code === "ENOENT";
}

function safeLstat(fsOps: UserDataMigrationFs, targetPath: string): fs.Stats | null {
  try {
    return fsOps.lstatSync(targetPath);
  } catch (err) {
    if (isNotFoundError(err)) return null;
    throw err;
  }
}

/** The first earlier userData directory that holds something, else the preferred one (to report on). */
function pickLegacyDir(fsOps: UserDataMigrationFs, appDataDir: string): string {
  for (const name of LEGACY_USER_DATA_DIRS) {
    const candidate = path.join(appDataDir, name);
    const stat = safeLstat(fsOps, candidate);
    if (stat?.isDirectory() && fsOps.readdirSync(candidate).length > 0) return candidate;
  }
  return path.join(appDataDir, LEGACY_USER_DATA_DIR);
}

/**
 * Migrates saved Electron userData from the pre-rename package directory (`@emberhut/desktop`, or the older
 * `@emberhut/desktop-electron`) to `@opensecond/desktop` when the target does not already hold data. Never throws on
 * startup.
 */
export function migrateLegacyUserData(options: UserDataMigrationOptions): UserDataMigrationResult {
  let from = path.join(options.appDataDir, LEGACY_USER_DATA_DIR);
  const to = path.join(options.appDataDir, CURRENT_USER_DATA_DIR);
  const fsOps: UserDataMigrationFs = options.fsImpl ?? fs;

  if (options.currentUserDataDir && path.resolve(options.currentUserDataDir) !== path.resolve(to)) {
    return { status: "skipped", reason: "custom-user-data-dir", from, to };
  }

  try {
    from = pickLegacyDir(fsOps, options.appDataDir);
    const legacyStat = safeLstat(fsOps, from);
    if (!legacyStat || !legacyStat.isDirectory()) {
      return { status: "skipped", reason: "legacy-missing", from, to };
    }

    if (fsOps.readdirSync(from).length === 0) {
      return { status: "skipped", reason: "legacy-empty", from, to };
    }

    const targetStat = safeLstat(fsOps, to);
    if (targetStat) {
      if (!targetStat.isDirectory() || fsOps.readdirSync(to).length > 0) {
        return { status: "skipped", reason: "target-exists", from, to };
      }
      // Remove an empty pre-created directory so atomic rename into `to` succeeds.
      fsOps.rmdirSync(to);
    }

    fsOps.mkdirSync(path.dirname(to), { recursive: true });

    try {
      fsOps.renameSync(from, to);
      return { status: "migrated", method: "rename", from, to };
    } catch {
      // Fall back to a staging copy when rename fails (e.g., cross-device EXDEV or file lock).
      const staging = `${to}.migrating-${process.pid}-${Date.now()}`;
      try {
        fsOps.cpSync(from, staging, { recursive: true, preserveTimestamps: true, verbatimSymlinks: true });
        fsOps.renameSync(staging, to);
        return { status: "migrated", method: "copy", from, to };
      } catch (copyErr) {
        try {
          fsOps.rmSync(staging, { recursive: true, force: true });
        } catch {
          // Best-effort cleanup of failed staging directory
        }
        throw copyErr;
      }
    }
  } catch (err) {
    return {
      status: "failed",
      from,
      to,
      error: err instanceof Error ? err.message : String(err),
    };
  }
}
