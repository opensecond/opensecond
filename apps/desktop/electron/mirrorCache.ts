import fs from "node:fs";
import path from "node:path";
import type { OpenSecondState } from "@opensecond/api-types";
import {
  ENTITY_KINDS,
  scopeAgentToGroupMember,
  type HydratedMirrorState,
  type MirrorChatMsg,
  type MirrorOutboxRecord,
  type MirrorRoomRecord,
  type MirrorSyncMeta,
  type OutboxStatus,
} from "@opensecond/client-sync/mappers";
import {
  createMirrorDb,
  type ApplySyncEnvelopeOptions,
  type MirrorDb,
  type MirrorMessageSearchHit,
  type SyncEnvelopeInput,
} from "@opensecond/client-sync/mirrorDb";
import { safeMirrorJson } from "@opensecond/client-sync/serverId";
import type { SqliteAdapter } from "@opensecond/client-sync/sqlite";
import { createNodeSqliteAdapter } from "@opensecond/client-sync-node";
import {
  IPC_CHANNELS,
  type HydratedTopRoomsState,
  type MirrorApplySyncEnvelopeRequest,
  type MirrorGetRoomRequest,
  type MirrorHydrateColdStateRequest,
  type MirrorHydrateTopRoomsOptions,
  type MirrorHydrateTopRoomsRequest,
  type MirrorIngestLegacyStateRequest,
  type MirrorListRoomMessagesRequest,
  type MirrorOutboxEnqueueRequest,
  type MirrorOutboxListRequest,
  type MirrorOutboxMarkRetryRequest,
  type MirrorOutboxRemoveRequest,
  type MirrorSearchMessagesRequest,
  type MirrorUpsertRoomMessagesRequest,
} from "../src/shared/ipc.ts";
import { SEALED_HOME_PROTOCOL } from "../src/shared/sealedHome.ts";
import { normalizeServerKey } from "./credentials.ts";
import { folderForServer } from "./snapshotCache.ts";

const ALLOWED_MIRROR_PROTOCOLS = new Set(["http:", "https:", SEALED_HOME_PROTOCOL]);
const DEFAULT_MESSAGE_LIMIT = 50;
const MAX_MESSAGE_LIMIT = 1000;
const DEFAULT_TOP_ROOMS = 35;
const MAX_TOP_ROOMS = 100;

interface OpenMirrorEntry {
  serverId: string;
  serverFolder: string;
  dbPath: string;
  adapter: SqliteAdapter;
  db: MirrorDb;
  clearGen: number;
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

export type MirrorIpcChannel =
  | typeof IPC_CHANNELS.MIRROR_HYDRATE_COLD_STATE
  | typeof IPC_CHANNELS.MIRROR_HYDRATE_TOP_ROOMS
  | typeof IPC_CHANNELS.MIRROR_LIST_ROOM_MESSAGES
  | typeof IPC_CHANNELS.MIRROR_GET_ROOM
  | typeof IPC_CHANNELS.MIRROR_APPLY_SYNC_ENVELOPE
  | typeof IPC_CHANNELS.MIRROR_INGEST_LEGACY_STATE
  | typeof IPC_CHANNELS.MIRROR_UPSERT_ROOM_MESSAGES
  | typeof IPC_CHANNELS.MIRROR_SEARCH_MESSAGES
  | typeof IPC_CHANNELS.MIRROR_OUTBOX_ENQUEUE
  | typeof IPC_CHANNELS.MIRROR_OUTBOX_LIST
  | typeof IPC_CHANNELS.MIRROR_OUTBOX_MARK_RETRY
  | typeof IPC_CHANNELS.MIRROR_OUTBOX_REMOVE
  | typeof IPC_CHANNELS.MIRROR_CLEAR_SERVER
  | typeof IPC_CHANNELS.MIRROR_CLEAR_ALL;

const OUTBOX_STATUSES = new Set<OutboxStatus>(["pending", "sending", "failed", "review"]);

function isValidOutboxStatus(value: unknown): value is OutboxStatus {
  return typeof value === "string" && OUTBOX_STATUSES.has(value as OutboxStatus);
}

function isWritableOutboxStatus(value: unknown): value is "pending" | "failed" {
  return value === "pending" || value === "failed";
}

function assertNonEmptyString(value: unknown, label: string): string {
  if (typeof value !== "string") {
    throw new Error(`${label} must be a non-empty string`);
  }
  const trimmed = value.trim();
  if (!trimmed) {
    throw new Error(`${label} must be a non-empty string`);
  }
  return trimmed;
}

function assertValidClientId(clientId: unknown): string {
  return assertNonEmptyString(clientId, "clientId");
}

function isPositiveInteger(value: unknown): value is number {
  return typeof value === "number" && Number.isInteger(value) && value > 0;
}

function isPositiveFiniteNumber(value: unknown): value is number {
  return typeof value === "number" && Number.isFinite(value) && value > 0;
}

/** Validates and dispatches `mirror:*` IPC calls inside the lazy-loaded SQLite mirror chunk. */
export function handleMirrorIpc(host: DesktopMirrorHost, channel: MirrorIpcChannel, rawReq: unknown): unknown {
  switch (channel) {
    case IPC_CHANNELS.MIRROR_HYDRATE_COLD_STATE: {
      if (!rawReq || typeof rawReq !== "object" || Array.isArray(rawReq)) return null;
      const candidate = rawReq as Partial<MirrorHydrateColdStateRequest>;
      if (!isValidMirrorServerUrl(candidate.serverUrl) || !isPositiveInteger(candidate.activeRoomId)) return null;
      if (candidate.messageLimit !== undefined && !isPositiveFiniteNumber(candidate.messageLimit)) return null;
      return host.hydrateColdState(candidate.serverUrl, candidate.activeRoomId, candidate.messageLimit);
    }
    case IPC_CHANNELS.MIRROR_HYDRATE_TOP_ROOMS: {
      if (!rawReq || typeof rawReq !== "object" || Array.isArray(rawReq)) return null;
      const candidate = rawReq as Partial<MirrorHydrateTopRoomsRequest>;
      if (!isValidMirrorServerUrl(candidate.serverUrl) || !isPositiveInteger(candidate.activeRoomId)) return null;
      if (candidate.maxRooms !== undefined && !isPositiveFiniteNumber(candidate.maxRooms)) return null;
      if (candidate.messagesPerRoom !== undefined && !isPositiveFiniteNumber(candidate.messagesPerRoom)) return null;
      if (candidate.activeMessageLimit !== undefined && !isPositiveFiniteNumber(candidate.activeMessageLimit)) return null;
      return host.hydrateTopRooms(candidate.serverUrl, candidate.activeRoomId, {
        maxRooms: candidate.maxRooms,
        messagesPerRoom: candidate.messagesPerRoom,
        activeMessageLimit: candidate.activeMessageLimit,
      });
    }
    case IPC_CHANNELS.MIRROR_LIST_ROOM_MESSAGES: {
      if (!rawReq || typeof rawReq !== "object" || Array.isArray(rawReq)) return [];
      const candidate = rawReq as Partial<MirrorListRoomMessagesRequest>;
      if (!isValidMirrorServerUrl(candidate.serverUrl) || !isPositiveInteger(candidate.roomId)) return [];
      if (candidate.limit !== undefined && !isPositiveFiniteNumber(candidate.limit)) return [];
      return host.listRoomMessages(candidate.serverUrl, candidate.roomId, candidate.limit);
    }
    case IPC_CHANNELS.MIRROR_GET_ROOM: {
      if (!rawReq || typeof rawReq !== "object" || Array.isArray(rawReq)) return null;
      const candidate = rawReq as Partial<MirrorGetRoomRequest>;
      if (!isValidMirrorServerUrl(candidate.serverUrl) || !isPositiveInteger(candidate.roomId)) return null;
      return host.getRoom(candidate.serverUrl, candidate.roomId);
    }
    case IPC_CHANNELS.MIRROR_APPLY_SYNC_ENVELOPE: {
      if (!rawReq || typeof rawReq !== "object" || Array.isArray(rawReq)) {
        throw new Error("Invalid mirror sync envelope payload");
      }
      const candidate = rawReq as Partial<MirrorApplySyncEnvelopeRequest>;
      if (!isValidMirrorServerUrl(candidate.serverUrl)) {
        throw new Error("Invalid mirror serverUrl");
      }
      if (
        !candidate.envelope ||
        typeof candidate.envelope !== "object" ||
        Array.isArray(candidate.envelope) ||
        typeof candidate.envelope.seq !== "number" ||
        !Number.isFinite(candidate.envelope.seq)
      ) {
        throw new Error("Invalid mirror sync envelope payload");
      }
      if (candidate.etag !== undefined && candidate.etag !== null && typeof candidate.etag !== "string") {
        throw new Error("Invalid mirror sync etag");
      }
      if (
        candidate.options !== undefined &&
        (typeof candidate.options !== "object" || candidate.options === null || Array.isArray(candidate.options))
      ) {
        throw new Error("Invalid mirror sync options");
      }
      return host.applySyncEnvelope(candidate.serverUrl, candidate.envelope, candidate.etag, candidate.options);
    }
    case IPC_CHANNELS.MIRROR_INGEST_LEGACY_STATE: {
      if (!rawReq || typeof rawReq !== "object" || Array.isArray(rawReq)) {
        throw new Error("Invalid mirror legacy state payload");
      }
      const candidate = rawReq as Partial<MirrorIngestLegacyStateRequest>;
      if (!isValidMirrorServerUrl(candidate.serverUrl)) {
        throw new Error("Invalid mirror serverUrl");
      }
      if (!isPositiveInteger(candidate.roomId)) {
        throw new Error("Invalid mirror roomId");
      }
      if (!candidate.state || typeof candidate.state !== "object" || Array.isArray(candidate.state)) {
        throw new Error("Invalid mirror legacy state payload");
      }
      if (candidate.etag !== undefined && candidate.etag !== null && typeof candidate.etag !== "string") {
        throw new Error("Invalid mirror legacy state etag");
      }
      return host.ingestLegacyState(candidate.serverUrl, candidate.roomId, candidate.state, candidate.etag);
    }
    case IPC_CHANNELS.MIRROR_UPSERT_ROOM_MESSAGES: {
      if (!rawReq || typeof rawReq !== "object" || Array.isArray(rawReq)) {
        throw new Error("Invalid mirror messages payload");
      }
      const candidate = rawReq as Partial<MirrorUpsertRoomMessagesRequest>;
      if (!isValidMirrorServerUrl(candidate.serverUrl)) {
        throw new Error("Invalid mirror serverUrl");
      }
      if (!isPositiveInteger(candidate.roomId)) {
        throw new Error("Invalid mirror roomId");
      }
      if (
        !Array.isArray(candidate.messages) ||
        !candidate.messages.every(
          (item) =>
            Boolean(item) &&
            typeof item === "object" &&
            typeof (item as { id?: unknown }).id === "number" &&
            Number.isFinite((item as { id: number }).id),
        )
      ) {
        throw new Error("Invalid mirror messages payload");
      }
      const opts: { hasEarlier?: boolean; replaceAllForRoom?: boolean } = {};
      if (typeof candidate.hasEarlier === "boolean") opts.hasEarlier = candidate.hasEarlier;
      if (typeof candidate.replaceAllForRoom === "boolean") opts.replaceAllForRoom = candidate.replaceAllForRoom;
      return host.upsertRoomMessages(candidate.serverUrl, candidate.roomId, candidate.messages as readonly MirrorChatMsg[], opts);
    }
    case IPC_CHANNELS.MIRROR_SEARCH_MESSAGES: {
      if (!rawReq || typeof rawReq !== "object" || Array.isArray(rawReq)) return [];
      const candidate = rawReq as Partial<MirrorSearchMessagesRequest>;
      if (!isValidMirrorServerUrl(candidate.serverUrl) || typeof candidate.query !== "string" || !candidate.query.trim()) return [];
      if (candidate.roomIds !== undefined && (!Array.isArray(candidate.roomIds) || !candidate.roomIds.every(isPositiveInteger))) {
        return [];
      }
      return host.searchMessages(candidate.serverUrl, candidate.query, candidate.roomIds);
    }
    case IPC_CHANNELS.MIRROR_OUTBOX_ENQUEUE: {
      if (!rawReq || typeof rawReq !== "object" || Array.isArray(rawReq)) {
        throw new Error("Invalid mirror outbox enqueue payload");
      }
      const candidate = rawReq as Partial<MirrorOutboxEnqueueRequest>;
      if (!isValidMirrorServerUrl(candidate.serverUrl)) {
        throw new Error("Invalid mirror serverUrl");
      }
      const clientId = assertValidClientId(candidate.clientId);
      const kind = candidate.kind !== undefined ? assertNonEmptyString(candidate.kind, "kind") : undefined;
      if (candidate.roomId !== undefined && candidate.roomId !== null && !isPositiveInteger(candidate.roomId)) {
        throw new Error("Invalid mirror outbox roomId");
      }
      if (candidate.payload === undefined) {
        throw new Error("Invalid mirror outbox payload");
      }
      if (candidate.status !== undefined && !isWritableOutboxStatus(candidate.status)) {
        throw new Error("Invalid mirror outbox status");
      }
      if (candidate.lastError !== undefined && candidate.lastError !== null && typeof candidate.lastError !== "string") {
        throw new Error("Invalid mirror outbox lastError");
      }
      return host.enqueueOutbox(candidate.serverUrl, {
        clientId,
        kind,
        roomId: candidate.roomId,
        payload: candidate.payload,
        status: candidate.status,
        lastError: candidate.lastError,
      });
    }
    case IPC_CHANNELS.MIRROR_OUTBOX_LIST: {
      if (!rawReq || typeof rawReq !== "object" || Array.isArray(rawReq)) return [];
      const candidate = rawReq as Partial<MirrorOutboxListRequest>;
      if (!isValidMirrorServerUrl(candidate.serverUrl)) return [];
      if (candidate.statuses !== undefined && (!Array.isArray(candidate.statuses) || !candidate.statuses.every(isValidOutboxStatus))) {
        return [];
      }
      return host.listOutbox(candidate.serverUrl, candidate.statuses);
    }
    case IPC_CHANNELS.MIRROR_OUTBOX_MARK_RETRY: {
      if (!rawReq || typeof rawReq !== "object" || Array.isArray(rawReq)) {
        throw new Error("Invalid mirror outbox markRetry payload");
      }
      const candidate = rawReq as Partial<MirrorOutboxMarkRetryRequest>;
      if (!isValidMirrorServerUrl(candidate.serverUrl)) {
        throw new Error("Invalid mirror serverUrl");
      }
      const clientId = assertValidClientId(candidate.clientId);
      if (typeof candidate.lastError !== "string") {
        throw new Error("Invalid mirror outbox lastError");
      }
      if (candidate.nextAttemptAt !== undefined && candidate.nextAttemptAt !== null && typeof candidate.nextAttemptAt !== "string") {
        throw new Error("Invalid mirror outbox nextAttemptAt");
      }
      if (candidate.status !== undefined && !isWritableOutboxStatus(candidate.status)) {
        throw new Error("Invalid mirror outbox status");
      }
      return host.markOutboxRetry(candidate.serverUrl, clientId, {
        lastError: candidate.lastError,
        nextAttemptAt: candidate.nextAttemptAt,
        status: candidate.status,
      });
    }
    case IPC_CHANNELS.MIRROR_OUTBOX_REMOVE: {
      if (!rawReq || typeof rawReq !== "object" || Array.isArray(rawReq)) {
        throw new Error("Invalid mirror outbox remove payload");
      }
      const candidate = rawReq as Partial<MirrorOutboxRemoveRequest>;
      if (!isValidMirrorServerUrl(candidate.serverUrl)) {
        throw new Error("Invalid mirror serverUrl");
      }
      const clientId = assertValidClientId(candidate.clientId);
      return host.removeOutbox(candidate.serverUrl, clientId);
    }
    case IPC_CHANNELS.MIRROR_CLEAR_SERVER: {
      if (!isValidMirrorServerUrl(rawReq)) return undefined;
      host.clearServer(rawReq);
      return undefined;
    }
    case IPC_CHANNELS.MIRROR_CLEAR_ALL: {
      host.clearAll();
      return undefined;
    }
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

function normalizeMaxRooms(maxRooms?: number): number {
  if (maxRooms === undefined) return DEFAULT_TOP_ROOMS;
  if (typeof maxRooms !== "number" || !Number.isFinite(maxRooms) || maxRooms <= 0) {
    throw new Error("maxRooms must be a positive finite number");
  }
  return Math.min(MAX_TOP_ROOMS, Math.max(1, Math.floor(maxRooms)));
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

  hydrateTopRooms(serverUrl: string, activeRoomId: number, opts?: MirrorHydrateTopRoomsOptions): HydratedTopRoomsState | null {
    const { serverId, serverFolder } = this.resolveServer(serverUrl);
    const safeRoomId = assertValidRoomId(activeRoomId);
    const safeMaxRooms = normalizeMaxRooms(opts?.maxRooms);
    const safeMessagesPerRoom = normalizeMessageLimit(opts?.messagesPerRoom);
    const safeActiveLimit = normalizeMessageLimit(opts?.activeMessageLimit);
    const entry = this.openServerDb(serverId, serverFolder, false);
    if (!entry) return null;

    const cold = entry.db.hydrateColdState(serverId, safeRoomId, safeActiveLimit);
    const topRooms = cold.rooms
      .filter((room) => !room.archived)
      .sort((a, b) => {
        const aAt = a.lastMessageAt ?? "";
        const bAt = b.lastMessageAt ?? "";
        if (bAt !== aAt) return bAt > aAt ? 1 : -1;
        const aLast = a.lastMessageId ?? 0;
        const bLast = b.lastMessageId ?? 0;
        if (bLast !== aLast) return bLast - aLast;
        if (b.updatedAt !== a.updatedAt) return b.updatedAt > a.updatedAt ? 1 : -1;
        return a.id - b.id;
      })
      .slice(0, safeMaxRooms);

    const roomMessagesByRoom: Record<number, MirrorChatMsg[]> = {};
    const roomHasEarlierByRoom: Record<number, boolean> = {};

    for (const room of topRooms) {
      if (room.id === safeRoomId) {
        if (cold.activeMessages.length > 0) {
          roomMessagesByRoom[room.id] = cold.activeMessages;
          let hasEarlier = room.hasEarlier;
          if (!hasEarlier && cold.activeMessages.length >= safeActiveLimit) {
            const oldest = cold.activeMessages[0]?.id;
            if (oldest && oldest > 0 && entry.db.listMessages(serverId, safeRoomId, 1, oldest).length > 0) {
              hasEarlier = true;
            }
          }
          roomHasEarlierByRoom[room.id] = hasEarlier;
        } else if (!room.hasEarlier) {
          roomHasEarlierByRoom[room.id] = false;
        }
      } else {
        const fetched = entry.db.listMessages(serverId, room.id, safeMessagesPerRoom + 1);
        const hasMoreInDb = fetched.length > safeMessagesPerRoom;
        const msgs = hasMoreInDb ? fetched.slice(-safeMessagesPerRoom) : fetched;
        if (msgs.length > 0) {
          roomMessagesByRoom[room.id] = msgs;
          roomHasEarlierByRoom[room.id] = hasMoreInDb || room.hasEarlier;
        } else if (!room.hasEarlier) {
          roomHasEarlierByRoom[room.id] = false;
        }
      }
    }

    return {
      ...cold,
      roomMessagesByRoom,
      roomHasEarlierByRoom,
    };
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

  enqueueOutbox(
    serverUrl: string,
    item: Omit<MirrorOutboxEnqueueRequest, "serverUrl">,
    opts?: { expectedGeneration?: number },
  ): MirrorOutboxRecord | null {
    const { serverId, serverFolder } = this.resolveServer(serverUrl);
    const safeClientId = assertValidClientId(item.clientId);
    const safeKind = item.kind !== undefined ? assertNonEmptyString(item.kind, "kind") : "send_message";
    const safeRoomId = item.roomId !== undefined && item.roomId !== null ? assertValidRoomId(item.roomId) : null;
    if (item.payload === undefined) {
      throw new Error("payload is required");
    }
    if (item.status !== undefined && !isWritableOutboxStatus(item.status)) {
      throw new Error("status must be 'pending' or 'failed'");
    }
    if (item.lastError !== undefined && item.lastError !== null && typeof item.lastError !== "string") {
      throw new Error("lastError must be a string or null");
    }
    const expectedGen = opts?.expectedGeneration ?? this.getClearGen(serverFolder);
    if (this.getClearGen(serverFolder) !== expectedGen) {
      return null;
    }
    const entry = this.openServerDb(serverId, serverFolder, true);
    if (!entry || this.getClearGen(serverFolder) !== expectedGen) {
      return null;
    }

    // `outbox.ts` skips secret stripping when payload is already a JSON string.
    let safePayload: unknown = item.payload;
    if (typeof item.payload === "string") {
      try {
        safePayload = safeMirrorJson(JSON.parse(item.payload) as unknown);
      } catch {
        safePayload = safeMirrorJson(item.payload);
      }
    }

    const record = entry.db.adapter.withTransactionSync(() => {
      const enqueued = entry.db.enqueueOutbox(serverId, {
        clientId: safeClientId,
        kind: safeKind,
        roomId: safeRoomId,
        payload: safePayload,
        status: item.status === "failed" ? "failed" : "pending",
      });
      if (item.status === "failed" || (typeof item.lastError === "string" && item.lastError.length > 0)) {
        return (
          entry.db.markOutboxRetry(serverId, safeClientId, {
            error: item.lastError ?? "",
            nextRetryAt: null,
            failed: item.status === "failed",
          }) ?? enqueued
        );
      }
      return enqueued;
    });
    hardenDbFilePermissions(entry.dbPath);
    return record;
  }

  listOutbox(serverUrl: string, statuses?: readonly OutboxStatus[]): MirrorOutboxRecord[] {
    const { serverId, serverFolder } = this.resolveServer(serverUrl);
    if (statuses !== undefined && (!Array.isArray(statuses) || !statuses.every(isValidOutboxStatus))) {
      throw new Error("statuses must contain valid outbox statuses");
    }
    const entry = this.openServerDb(serverId, serverFolder, false);
    if (!entry) return [];
    return entry.db.listOutbox(serverId, statuses);
  }

  markOutboxRetry(
    serverUrl: string,
    clientId: string,
    update: { lastError: string; nextAttemptAt?: string | null; status?: "pending" | "failed" },
  ): boolean {
    const { serverId, serverFolder } = this.resolveServer(serverUrl);
    const safeClientId = assertValidClientId(clientId);
    if (typeof update.lastError !== "string") {
      throw new Error("lastError must be a string");
    }
    if (update.nextAttemptAt !== undefined && update.nextAttemptAt !== null && typeof update.nextAttemptAt !== "string") {
      throw new Error("nextAttemptAt must be a string or null");
    }
    if (update.status !== undefined && !isWritableOutboxStatus(update.status)) {
      throw new Error("status must be 'pending' or 'failed'");
    }
    const entry = this.openServerDb(serverId, serverFolder, false);
    if (!entry) return false;
    const updated = entry.db.markOutboxRetry(serverId, safeClientId, {
      error: update.lastError,
      nextRetryAt: update.nextAttemptAt ?? null,
      failed: update.status === "failed",
    });
    hardenDbFilePermissions(entry.dbPath);
    return updated !== null;
  }

  removeOutbox(serverUrl: string, clientId: string): boolean {
    const { serverId, serverFolder } = this.resolveServer(serverUrl);
    const safeClientId = assertValidClientId(clientId);
    const entry = this.openServerDb(serverId, serverFolder, false);
    if (!entry) return false;
    entry.db.removeOutbox(serverId, safeClientId);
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
