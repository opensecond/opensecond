import { DatabaseSync, type SQLInputValue } from "node:sqlite";
import fs from "node:fs";
import path from "node:path";
import type { OpenSecondState } from "@opensecond/api-types";
import {
  ENTITY_KINDS,
  scopeAgentToGroupMember,
  type HydratedMirrorState,
  type MirrorChatMsg,
  type MirrorRoomRecord,
  type MirrorSyncMeta,
} from "@opensecond/client-sync/mappers";
import {
  createMirrorDb,
  type ApplySyncEnvelopeOptions,
  type MirrorDb,
  type MirrorMessageSearchHit,
  type SyncEnvelopeInput,
} from "@opensecond/client-sync/mirrorDb";
import type { RunResult, SqliteAdapter, SqliteAsyncTransaction, SqlParam, SqlRow } from "@opensecond/client-sync/sqlite";
import { SEALED_HOME_PROTOCOL } from "../src/shared/sealedHome.ts";
import { normalizeServerKey } from "./credentials.ts";
import { folderForServer } from "./snapshotCache.ts";

const ALLOWED_MIRROR_PROTOCOLS = new Set(["http:", "https:", SEALED_HOME_PROTOCOL]);
const DEFAULT_MESSAGE_LIMIT = 50;
const MAX_MESSAGE_LIMIT = 1000;

interface OpenMirrorEntry {
  serverId: string;
  serverFolder: string;
  dbPath: string;
  adapter: SqliteAdapter;
  db: MirrorDb;
  clearGen: number;
}

function toNodeParams(params: readonly SqlParam[] | undefined): SQLInputValue[] {
  if (!params || params.length === 0) return [];
  return params.map((value) => value);
}

function normalizeRow<T extends SqlRow>(row: unknown): T {
  return { ...(row as SqlRow) } as T;
}

/** Minimal synchronous (+ queued async tx) `SqliteAdapter` backed by Node 22 / Electron 45 `node:sqlite`. */
function createNodeSqliteAdapter(filename: string): SqliteAdapter {
  const db = new DatabaseSync(filename);
  let txDepth = 0;
  let closed = false;
  let asyncTxQueue: Promise<void> = Promise.resolve();

  function runSync(sql: string, params?: readonly SqlParam[]): RunResult {
    const stmt = db.prepare(sql);
    const result = stmt.run(...toNodeParams(params));
    return {
      changes: Number(result.changes),
      lastInsertRowid: Number(result.lastInsertRowid),
    };
  }

  function getFirstSync<T extends SqlRow = SqlRow>(sql: string, params?: readonly SqlParam[]): T | null {
    const stmt = db.prepare(sql);
    const row = stmt.get(...toNodeParams(params));
    return row === undefined ? null : normalizeRow<T>(row);
  }

  function getAllSync<T extends SqlRow = SqlRow>(sql: string, params?: readonly SqlParam[]): T[] {
    const stmt = db.prepare(sql);
    return stmt.all(...toNodeParams(params)).map((row) => normalizeRow<T>(row));
  }

  const txHandle: SqliteAsyncTransaction = {
    execAsync: (sql) => {
      db.exec(sql);
      return Promise.resolve();
    },
    runAsync: (sql, params) => Promise.resolve(runSync(sql, params)),
    getFirstAsync: <T extends SqlRow = SqlRow>(sql: string, params?: readonly SqlParam[]) => Promise.resolve(getFirstSync<T>(sql, params)),
    getAllAsync: <T extends SqlRow = SqlRow>(sql: string, params?: readonly SqlParam[]) => Promise.resolve(getAllSync<T>(sql, params)),
  };

  return {
    execSync(sql: string): void {
      db.exec(sql);
    },
    runSync,
    getFirstSync,
    getAllSync,
    withTransactionSync<T>(fn: () => T): T {
      if (txDepth > 0) {
        const savepoint = `mirror_sp_${txDepth}`;
        txDepth += 1;
        db.exec(`SAVEPOINT ${savepoint}`);
        try {
          const result = fn();
          db.exec(`RELEASE SAVEPOINT ${savepoint}`);
          return result;
        } catch (error) {
          try {
            db.exec(`ROLLBACK TO SAVEPOINT ${savepoint}`);
            db.exec(`RELEASE SAVEPOINT ${savepoint}`);
          } catch {
            // Preserve the original failure from fn().
          }
          throw error;
        } finally {
          txDepth -= 1;
        }
      }

      txDepth = 1;
      db.exec("BEGIN IMMEDIATE");
      try {
        const result = fn();
        db.exec("COMMIT");
        return result;
      } catch (error) {
        try {
          db.exec("ROLLBACK");
        } catch {
          // Preserve the original failure from fn().
        }
        throw error;
      } finally {
        txDepth = 0;
      }
    },
    withTransactionAsync<T>(fn: (tx: SqliteAsyncTransaction) => Promise<T>): Promise<T> {
      const run = async (): Promise<T> => {
        db.exec("BEGIN IMMEDIATE");
        try {
          const result = await fn(txHandle);
          db.exec("COMMIT");
          return result;
        } catch (error) {
          try {
            db.exec("ROLLBACK");
          } catch {
            // Preserve the original failure from fn().
          }
          throw error;
        }
      };
      const next = asyncTxQueue.then(run, run);
      asyncTxQueue = next.then(
        () => undefined,
        () => undefined,
      );
      return next;
    },
    closeSync(): void {
      if (closed) return;
      closed = true;
      db.close();
    },
  };
}

/** Validates and normalizes a server URL allowed to own a local desktop SQLite mirror database. */
export function normalizeMirrorServerUrl(serverUrl: string): string {
  if (typeof serverUrl !== "string") {
    throw new Error("serverUrl must be a non-empty string");
  }
  const trimmed = serverUrl.trim();
  if (!trimmed) {
    throw new Error("serverUrl must be a non-empty string");
  }
  let parsed: URL;
  try {
    parsed = new URL(trimmed);
  } catch {
    throw new Error("serverUrl must be a valid URL");
  }
  if (!ALLOWED_MIRROR_PROTOCOLS.has(parsed.protocol) || !parsed.host) {
    throw new Error("serverUrl uses an unsupported protocol or is missing a host");
  }
  return normalizeServerKey(trimmed);
}

/** Returns true when `serverUrl` is a non-empty string with an allowed server protocol and host. */
export function isValidMirrorServerUrl(serverUrl: unknown): serverUrl is string {
  if (typeof serverUrl !== "string") return false;
  try {
    normalizeMirrorServerUrl(serverUrl);
    return true;
  } catch {
    return false;
  }
}

function assertValidRoomId(roomId: number): number {
  if (typeof roomId !== "number" || !Number.isInteger(roomId) || roomId <= 0) {
    throw new Error("roomId must be a positive integer");
  }
  return roomId;
}

function normalizeMessageLimit(limit?: number): number {
  if (limit === undefined) return DEFAULT_MESSAGE_LIMIT;
  if (typeof limit !== "number" || !Number.isFinite(limit) || limit <= 0) {
    throw new Error("messageLimit must be a positive finite number");
  }
  return Math.min(MAX_MESSAGE_LIMIT, Math.max(1, Math.floor(limit)));
}

function hardenDbFilePermissions(dbPath: string): void {
  for (const file of [dbPath, `${dbPath}-wal`, `${dbPath}-shm`]) {
    if (!fs.existsSync(file)) continue;
    try {
      fs.chmodSync(file, 0o600);
    } catch {
      // Ignore chmod errors on non-POSIX filesystems
    }
  }
}

function stripTransientState(state: OpenSecondState): Partial<OpenSecondState> {
  const copy: Partial<OpenSecondState> = { ...state };
  delete copy.chat;
  delete copy.live;
  delete copy.queued;
  delete copy.auth;
  return {
    ...copy,
    busy: false,
    agentsNow: [],
    executions: [],
  };
}

/**
 * Main-process SQLite mirror host managing one owner-only (`0700` dir / `0600` DB files)
 * `mirror.db` per normalized server URL under `rootDir`.
 */
export class DesktopMirrorHost {
  private readonly entries = new Map<string, OpenMirrorEntry>();
  private readonly clearGenByServer = new Map<string, number>();
  private globalClearGen = 0;
  private readonly now: () => string;

  constructor(
    private readonly rootDir: string,
    options: { now?: () => string } = {},
  ) {
    this.now = options.now ?? (() => new Date().toISOString());
  }

  private getClearGen(serverFolder: string): number {
    return this.globalClearGen + (this.clearGenByServer.get(serverFolder) ?? 0);
  }

  private resolveServer(serverUrl: string): { serverId: string; serverFolder: string; serverDir: string; dbPath: string } {
    const serverId = normalizeMirrorServerUrl(serverUrl);
    const serverFolder = folderForServer(serverId);
    const serverDir = path.join(this.rootDir, serverFolder);
    return {
      serverId,
      serverFolder,
      serverDir,
      dbPath: path.join(serverDir, "mirror.db"),
    };
  }

  private closeEntryQuietly(entry: OpenMirrorEntry): void {
    try {
      entry.adapter.closeSync();
    } catch {
      // Ignore close errors during invalidation or shutdown
    }
  }

  /** Returns the monotonic clear generation for `serverUrl` so callers can drop stale writes. */
  getGeneration(serverUrl: string): number {
    const { serverFolder } = this.resolveServer(serverUrl);
    return this.getClearGen(serverFolder);
  }

  /** Resolves the on-disk SQLite database file path for a validated server URL. */
  dbPathForServer(serverUrl: string): string {
    return this.resolveServer(serverUrl).dbPath;
  }

  private openServerDb(serverId: string, serverFolder: string, createIfMissing: boolean): OpenMirrorEntry | null {
    const currentGen = this.getClearGen(serverFolder);
    const cached = this.entries.get(serverFolder);
    if (cached) {
      if (cached.clearGen === currentGen) {
        return cached;
      }
      this.entries.delete(serverFolder);
      this.closeEntryQuietly(cached);
    }

    const serverDir = path.join(this.rootDir, serverFolder);
    const dbPath = path.join(serverDir, "mirror.db");
    if (!createIfMissing && !fs.existsSync(dbPath)) {
      return null;
    }

    fs.mkdirSync(serverDir, { recursive: true, mode: 0o700 });
    try {
      fs.chmodSync(serverDir, 0o700);
    } catch {
      // Ignore chmod errors on non-POSIX filesystems
    }

    const adapter = createNodeSqliteAdapter(dbPath);
    let db: MirrorDb;
    try {
      db = createMirrorDb(adapter, { now: this.now });
    } catch (error) {
      try {
        adapter.closeSync();
      } catch {
        // Preserve original initialization error
      }
      throw error;
    }

    hardenDbFilePermissions(dbPath);

    if (this.getClearGen(serverFolder) !== currentGen) {
      try {
        adapter.closeSync();
      } catch {
        // Ignore close error on invalidated handle
      }
      return null;
    }

    const entry: OpenMirrorEntry = {
      serverId,
      serverFolder,
      dbPath,
      adapter,
      db,
      clearGen: currentGen,
    };
    this.entries.set(serverFolder, entry);
    return entry;
  }

  hydrateColdState(serverUrl: string, activeRoomId: number, messageLimit?: number): HydratedMirrorState | null {
    const { serverId, serverFolder } = this.resolveServer(serverUrl);
    const safeRoomId = assertValidRoomId(activeRoomId);
    const safeLimit = normalizeMessageLimit(messageLimit);
    const entry = this.openServerDb(serverId, serverFolder, false);
    if (!entry) return null;
    return entry.db.hydrateColdState(serverId, safeRoomId, safeLimit);
  }

  listRoomMessages(serverUrl: string, roomId: number, limit?: number): MirrorChatMsg[] {
    const { serverId, serverFolder } = this.resolveServer(serverUrl);
    const safeRoomId = assertValidRoomId(roomId);
    const safeLimit = normalizeMessageLimit(limit);
    const entry = this.openServerDb(serverId, serverFolder, false);
    if (!entry) return [];
    return entry.db.listMessages(serverId, safeRoomId, safeLimit);
  }

  getRoom(serverUrl: string, roomId: number): MirrorRoomRecord | null {
    const { serverId, serverFolder } = this.resolveServer(serverUrl);
    const safeRoomId = assertValidRoomId(roomId);
    const entry = this.openServerDb(serverId, serverFolder, false);
    if (!entry) return null;
    return entry.db.getRoom(serverId, safeRoomId);
  }

  searchMessages(serverUrl: string, query: string, roomIds?: readonly number[]): MirrorMessageSearchHit[] {
    const { serverId, serverFolder } = this.resolveServer(serverUrl);
    const safeRoomIds = roomIds?.map((id) => assertValidRoomId(id));
    if (typeof query !== "string" || !query.trim()) return [];
    const entry = this.openServerDb(serverId, serverFolder, false);
    if (!entry) return [];
    return [...entry.db.searchMessages(serverId, query, safeRoomIds).values()];
  }

  applySyncEnvelope(
    serverUrl: string,
    envelope: SyncEnvelopeInput,
    etag?: string | null,
    opts?: ApplySyncEnvelopeOptions & { expectedGeneration?: number },
  ): MirrorSyncMeta | null {
    const { serverId, serverFolder } = this.resolveServer(serverUrl);
    const expectedGen = opts?.expectedGeneration ?? this.getClearGen(serverFolder);
    if (this.getClearGen(serverFolder) !== expectedGen) {
      return null;
    }
    const entry = this.openServerDb(serverId, serverFolder, true);
    if (!entry || this.getClearGen(serverFolder) !== expectedGen) {
      return null;
    }
    const meta = entry.db.applySyncEnvelope(serverId, envelope, etag, opts);
    hardenDbFilePermissions(entry.dbPath);
    return meta;
  }

  ingestLegacyState(
    serverUrl: string,
    roomId: number,
    state: OpenSecondState,
    etag?: string | null,
    opts?: { expectedGeneration?: number },
  ): boolean {
    const { serverId, serverFolder } = this.resolveServer(serverUrl);
    const safeRoomId = assertValidRoomId(roomId);
    const expectedGen = opts?.expectedGeneration ?? this.getClearGen(serverFolder);
    if (this.getClearGen(serverFolder) !== expectedGen) {
      return false;
    }
    const entry = this.openServerDb(serverId, serverFolder, true);
    if (!entry || this.getClearGen(serverFolder) !== expectedGen) {
      return false;
    }

    const ts = this.now();
    entry.db.adapter.withTransactionSync(() => {
      if (state.rooms && state.rooms.length > 0) {
        entry.db.upsertRooms(serverId, state.rooms);
        for (const room of state.rooms) {
          if (room.agents && room.agents.length > 0) {
            entry.db.replaceRoomMembers(
              serverId,
              room.id,
              room.agents.map((agent) => scopeAgentToGroupMember(agent, ts)),
            );
          }
        }
      }
      if (state.agents && state.agents.length > 0) {
        entry.db.upsertAgents(serverId, state.agents);
      }
      if (state.chat && state.chat.length > 0) {
        entry.db.upsertMessages(serverId, safeRoomId, state.chat, {
          hasEarlier: state.earlier,
        });
      } else if (state.chat && state.chat.length === 0 && state.earlier === false) {
        entry.db.updateRoomPagination(serverId, safeRoomId, { hasEarlier: false });
      }
      if (state.approvals) {
        const existing = entry.db.listEntitiesByKind(serverId, ENTITY_KINDS.APPROVALS);
        const keep = new Set(state.approvals.map((approval) => String(approval.id)));
        for (const old of existing) {
          if (!keep.has(old.entityKey)) {
            entry.db.deleteEntity(serverId, ENTITY_KINDS.APPROVALS, old.entityKey);
          }
        }
        for (const approval of state.approvals) {
          entry.db.upsertEntity(serverId, {
            kind: ENTITY_KINDS.APPROVALS,
            entityKey: String(approval.id),
            roomId: null,
            payload: approval,
          });
        }
      }
      if (state.roomNotifications) {
        entry.db.upsertEntity(serverId, {
          kind: ENTITY_KINDS.ROOM_NOTIFICATIONS,
          entityKey: String(safeRoomId),
          roomId: safeRoomId,
          payload: state.roomNotifications,
        });
      }
      if (state.roomContext !== undefined) {
        entry.db.upsertEntity(serverId, {
          kind: ENTITY_KINDS.ROOM_CONTEXT,
          entityKey: String(safeRoomId),
          roomId: safeRoomId,
          payload: state.roomContext,
        });
      }
      if (state.pinned) {
        entry.db.upsertEntity(serverId, {
          kind: ENTITY_KINDS.PINNED_MESSAGES,
          entityKey: String(safeRoomId),
          roomId: safeRoomId,
          payload: state.pinned,
        });
      }
      entry.db.upsertEntity(serverId, {
        kind: ENTITY_KINDS.STATE_ENVELOPE,
        entityKey: "workspace",
        roomId: null,
        payload: stripTransientState(state),
        etag: etag ?? null,
      });

      const existingMeta = entry.db.getSyncMeta(serverId);
      if (!existingMeta) {
        entry.db.upsertSyncMeta(serverId, {
          lastSeq: 0,
          bootstrapAt: ts,
          etag: etag ?? null,
          updatedAt: ts,
        });
      } else if (etag !== undefined && etag !== existingMeta.etag) {
        entry.db.upsertSyncMeta(serverId, {
          etag,
          updatedAt: ts,
        });
      }
    });

    hardenDbFilePermissions(entry.dbPath);
    return true;
  }

  upsertRoomMessages(
    serverUrl: string,
    roomId: number,
    messages: readonly MirrorChatMsg[],
    opts?: { hasEarlier?: boolean; replaceAllForRoom?: boolean; expectedGeneration?: number },
  ): boolean {
    const { serverId, serverFolder } = this.resolveServer(serverUrl);
    const safeRoomId = assertValidRoomId(roomId);
    const expectedGen = opts?.expectedGeneration ?? this.getClearGen(serverFolder);
    if (this.getClearGen(serverFolder) !== expectedGen) {
      return false;
    }
    const entry = this.openServerDb(serverId, serverFolder, true);
    if (!entry || this.getClearGen(serverFolder) !== expectedGen) {
      return false;
    }
    entry.db.upsertMessages(serverId, safeRoomId, messages, opts);
    hardenDbFilePermissions(entry.dbPath);
    return true;
  }

  clearServer(serverUrl: string): void {
    const { serverFolder, serverDir } = this.resolveServer(serverUrl);
    this.clearGenByServer.set(serverFolder, (this.clearGenByServer.get(serverFolder) ?? 0) + 1);
    const open = this.entries.get(serverFolder);
    if (open) {
      this.entries.delete(serverFolder);
      this.closeEntryQuietly(open);
    }
    try {
      fs.rmSync(serverDir, { recursive: true, force: true });
    } catch {
      // Ignore cleanup failure
    }
  }

  clearAll(): void {
    this.globalClearGen += 1;
    this.closeAll();
    try {
      fs.rmSync(this.rootDir, { recursive: true, force: true });
    } catch {
      // Ignore cleanup failure
    }
  }

  closeAll(): void {
    const openEntries = [...this.entries.values()];
    this.entries.clear();
    for (const entry of openEntries) {
      this.closeEntryQuietly(entry);
    }
  }
}
