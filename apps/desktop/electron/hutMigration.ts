import fs from "node:fs";
import path from "node:path";
import type { RunnerPaths } from "./runnerSidecar.ts";

/** The database file's companions SQLite keeps beside it: its write-ahead log and its index, or a rollback journal. */
const WAL_SUFFIX = "-wal";
const SHM_SUFFIX = "-shm";
const JOURNAL_SUFFIX = "-journal";

/** What the one-time move of the local server's data from its pre-rename folder needs of the file system. */
export interface HutMigrationFs {
  exists: (target: string) => boolean;
  /** The file's size in bytes, or null when it isn't there. */
  fileSize: (target: string) => number | null;
  /** Copies a folder and everything in it, keeping modes and times; `to` must not exist. */
  copyTree: (from: string, to: string) => void;
  rename: (from: string, to: string) => void;
  /** Removes a file or a folder this migration made itself (a staging copy), never the old data. */
  removeOwn: (target: string) => void;
  ensureDir: (dir: string) => void;
}

export const nodeHutMigrationFs: HutMigrationFs = {
  exists: (target) => fs.existsSync(target),
  fileSize: (target) => {
    try {
      return fs.statSync(target).size;
    } catch {
      return null;
    }
  },
  copyTree: (from, to) => {
    fs.cpSync(from, to, { recursive: true, preserveTimestamps: true, verbatimSymlinks: true, errorOnExist: true, force: false });
  },
  rename: (from, to) => {
    fs.renameSync(from, to);
  },
  removeOwn: (target) => {
    fs.rmSync(target, { recursive: true, force: true });
  },
  ensureDir: (dir) => {
    fs.mkdirSync(dir, { recursive: true, mode: 0o700 });
  },
};

export type HutMigrationResult =
  | { status: "migrated"; from: string; to: string; setAside: string | null }
  | { status: "skipped"; reason: "same-folder" | "nothing-to-move" | "target-in-use"; from: string; to: string }
  | { status: "failed"; from: string; to: string; error: string };

/** Whether a hut folder holds a machine: its key, or a database with something in it. */
export function hutHoldsData(paths: Pick<RunnerPaths, "machineKeyPath" | "databasePath">, fsOps: HutMigrationFs): boolean {
  return fsOps.exists(paths.machineKeyPath) || (fsOps.fileSize(paths.databasePath) ?? 0) > 0;
}

/**
 * Copies the local server's data from its folder before the rename (`Emberhut/Hut`, `emberhut.db`) to the current one
 * (`OpenSecond/Hut`, `opensecond.db`), once: when the old folder holds a machine and the new one doesn't. The old server
 * must be stopped first (the caller does it); the database and its `-wal` are copied together and renamed together,
 * its `-shm` (an index SQLite rebuilds) is left out. The old folder is never changed or removed, so the old app still
 * finds its data; a new folder made before (an empty database, a state file) is set aside beside it, not deleted.
 * The copy is made in a staging folder and renamed into place, so a failure leaves no half-copied folder.
 */
export function migrateLegacyHutData(options: {
  legacy: RunnerPaths;
  current: RunnerPaths;
  fsImpl?: HutMigrationFs;
  now?: () => number;
}): HutMigrationResult {
  const fsOps = options.fsImpl ?? nodeHutMigrationFs;
  const from = options.legacy.dataDir;
  const to = options.current.dataDir;
  if (path.resolve(from) === path.resolve(to)) return { status: "skipped", reason: "same-folder", from, to };
  if (!hutHoldsData(options.legacy, fsOps)) return { status: "skipped", reason: "nothing-to-move", from, to };
  if (hutHoldsData(options.current, fsOps)) return { status: "skipped", reason: "target-in-use", from, to };

  const stamp = `${process.pid}-${(options.now ?? Date.now)()}`;
  const staging = `${to}.migrating-${stamp}`;
  let setAside: string | null = null;
  try {
    fsOps.ensureDir(path.dirname(to));
    fsOps.copyTree(from, staging);
    const legacyDb = path.join(staging, path.basename(options.legacy.databasePath));
    const currentDb = path.join(staging, path.basename(options.current.databasePath));
    if (legacyDb !== currentDb) {
      if (fsOps.exists(`${legacyDb}${SHM_SUFFIX}`)) fsOps.removeOwn(`${legacyDb}${SHM_SUFFIX}`);
      // The log and a journal hold writes the file doesn't have yet: they keep their database's name.
      for (const suffix of [WAL_SUFFIX, JOURNAL_SUFFIX]) {
        if (fsOps.exists(`${legacyDb}${suffix}`)) fsOps.rename(`${legacyDb}${suffix}`, `${currentDb}${suffix}`);
      }
      if (fsOps.exists(legacyDb)) fsOps.rename(legacyDb, currentDb);
    }
    if (fsOps.exists(to)) {
      const aside = `${to}.before-migration-${stamp}`;
      fsOps.rename(to, aside);
      setAside = aside;
    }
    fsOps.rename(staging, to);
    return { status: "migrated", from, to, setAside };
  } catch (err) {
    try {
      if (setAside !== null && !fsOps.exists(to)) fsOps.rename(setAside, to);
    } catch {
      // The folder set aside stays where it is, beside the new one, to be found by hand
    }
    try {
      if (fsOps.exists(staging)) fsOps.removeOwn(staging);
    } catch {
      // Best-effort cleanup of our own staging copy
    }
    return { status: "failed", from, to, error: err instanceof Error ? err.message : String(err) };
  }
}
