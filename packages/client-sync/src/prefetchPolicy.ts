import type { ChatMsg, RoomRow } from "@opensecond/api-types";
import { STAGE1_ROOMS_LIMIT, STAGE1_ROOMS_LIMIT_CELLULAR, STAGE1_ROOMS_LIMIT_SLOW } from "./bootstrap";
import type { MirrorChatMsg, MirrorRoomRecord, MirrorThreadRecord } from "./mappers";

/** Default freshness window before background prefetch re-requests Agent Info or Group Info metadata. */
export const DEFAULT_METADATA_FRESH_TTL_MS = 5 * 60_000;

export type PrefetchNetworkTier = "fast" | "cellular" | "slow";

export interface NetworkPrefetchBudget {
  tier: PrefetchNetworkTier;
  prefetchThumbnails: boolean;
  maxThumbnailCount: number;
  maxPrefetchRooms: number;
  topRoomsCount: number;
  stage1RoomsLimit: number;
  concurrency: number;
  prefetchMetadataNPlusOne: boolean;
}

export interface ResolvePrefetchBudgetInput {
  isCellular?: boolean;
  isSlowConnection?: boolean;
  rttMs?: number | null;
  defaultTopRooms?: number;
  defaultMaxRooms?: number;
  defaultStage1Rooms?: number;
  defaultConcurrency?: number;
}

function parseMs(iso: string | null | undefined): number {
  if (!iso) return 0;
  const ms = Date.parse(iso);
  return Number.isFinite(ms) ? ms : 0;
}

function isThreadRoomRecord(room: MirrorRoomRecord): boolean {
  return room.kind === "bounded" || room.taskId !== null || room.parentId !== null;
}

/**
 * Classifies current network quality into a prefetch budget so slow cellular links skip thumbnails,
 * avoid N+1 metadata fan-out, and cap prefetching to top Tier-1 rooms.
 */
export function resolveNetworkPrefetchBudget(input: ResolvePrefetchBudgetInput): NetworkPrefetchBudget {
  const defaultTopRooms = input.defaultTopRooms ?? 5;
  const defaultMaxRooms = input.defaultMaxRooms ?? 48;
  const defaultStage1Rooms = Math.max(1, input.defaultStage1Rooms ?? STAGE1_ROOMS_LIMIT);
  const defaultConcurrency = input.defaultConcurrency ?? 2;
  const isCellular = Boolean(input.isCellular);
  const rttMs = typeof input.rttMs === "number" && Number.isFinite(input.rttMs) ? input.rttMs : null;
  const isPoorRtt = input.isSlowConnection === true || (rttMs !== null && rttMs >= 600) || (isCellular && rttMs !== null && rttMs >= 350);

  if (isPoorRtt) {
    const cappedTop = Math.max(1, Math.min(defaultTopRooms, 3));
    return {
      tier: "slow",
      prefetchThumbnails: false,
      maxThumbnailCount: 0,
      topRoomsCount: cappedTop,
      maxPrefetchRooms: cappedTop,
      stage1RoomsLimit: Math.min(defaultStage1Rooms, STAGE1_ROOMS_LIMIT_SLOW),
      concurrency: 1,
      prefetchMetadataNPlusOne: false,
    };
  }

  if (isCellular) {
    return {
      tier: "cellular",
      prefetchThumbnails: true,
      maxThumbnailCount: 6,
      topRoomsCount: Math.min(defaultTopRooms, 3),
      maxPrefetchRooms: Math.min(defaultMaxRooms, 12),
      stage1RoomsLimit: Math.min(defaultStage1Rooms, STAGE1_ROOMS_LIMIT_CELLULAR),
      concurrency: 1,
      prefetchMetadataNPlusOne: false,
    };
  }

  return {
    tier: "fast",
    prefetchThumbnails: true,
    maxThumbnailCount: Number.POSITIVE_INFINITY,
    topRoomsCount: defaultTopRooms,
    maxPrefetchRooms: defaultMaxRooms,
    stage1RoomsLimit: defaultStage1Rooms,
    concurrency: defaultConcurrency,
    prefetchMetadataNPlusOne: true,
  };
}

/** Returns true when a cached entity timestamp is still within `ttlMs` of `nowMs`. */
export function isMetadataFresh(updatedAtIso: string | null | undefined, nowMs: number, ttlMs = DEFAULT_METADATA_FRESH_TTL_MS): boolean {
  if (ttlMs <= 0) return false;
  const updatedMs = parseMs(updatedAtIso);
  if (updatedMs <= 0) return false;
  return nowMs - updatedMs >= 0 && nowMs - updatedMs < ttlMs;
}

/**
 * Selects bounded prefetch targets prioritized as:
 * 1) Tier 1: active room + top `topRoomsCount` unarchived channels/DMs (also eligible for WebP thumbnails).
 * 2) Tier 2: remaining unarchived channels/DMs AND open/recent task threads (from `rooms` and `threads`)
 *    sorted by recency up to `maxPrefetchRooms`.
 */
export function selectPrefetchRoomIds(params: {
  rooms: readonly MirrorRoomRecord[];
  threads: readonly MirrorThreadRecord[];
  activeRoomId?: number;
  topRoomsCount: number;
  maxPrefetchRooms: number;
}): { roomIds: number[]; thumbnailRoomIds: ReadonlySet<number> } {
  const { rooms, threads, activeRoomId, topRoomsCount, maxPrefetchRooms } = params;
  const roomById = new Map<number, MirrorRoomRecord>();
  const archivedRoomIds = new Set<number>();
  for (const room of rooms) {
    roomById.set(room.id, room);
    if (room.archived) archivedRoomIds.add(room.id);
  }

  const roomIds: number[] = [];
  const added = new Set<number>();
  const thumbnailRoomIds = new Set<number>();
  const push = (roomId: number, withThumbs: boolean) => {
    if (roomId <= 0 || archivedRoomIds.has(roomId) || added.has(roomId) || roomIds.length >= maxPrefetchRooms) return;
    added.add(roomId);
    roomIds.push(roomId);
    if (withThumbs) thumbnailRoomIds.add(roomId);
  };

  if (activeRoomId !== undefined && activeRoomId > 0 && !archivedRoomIds.has(activeRoomId)) {
    push(activeRoomId, true);
  }

  // Tier 1: top active non-thread channels and DMs.
  const topNonThreads = rooms
    .filter((r) => !r.archived && !isThreadRoomRecord(r))
    .sort((a, b) => {
      const aMs = Math.max(parseMs(a.lastMessageAt), parseMs(a.updatedAt));
      const bMs = Math.max(parseMs(b.lastMessageAt), parseMs(b.updatedAt));
      return bMs - aMs || b.id - a.id;
    });
  for (const room of topNonThreads) {
    if (thumbnailRoomIds.size >= topRoomsCount) break;
    push(room.id, true);
  }

  // Tier 2: remaining unarchived channels, DMs, AND open/recent task threads sorted by recency.
  const candidates = new Map<number, { roomId: number; activityMs: number; needsYou: number }>();
  for (const room of rooms) {
    if (room.archived || added.has(room.id)) continue;
    candidates.set(room.id, {
      roomId: room.id,
      activityMs: Math.max(parseMs(room.lastMessageAt), parseMs(room.updatedAt)),
      needsYou: room.needsCount > 0 ? 1 : 0,
    });
  }
  for (const thread of threads) {
    const rid = thread.roomId ?? thread.id;
    if (rid <= 0 || added.has(rid) || archivedRoomIds.has(rid) || thread.status === "archived") continue;
    const room = roomById.get(rid);
    const threadMs = Math.max(parseMs(thread.summary.lastAt), parseMs(thread.updatedAt));
    const existing = candidates.get(rid);
    if (existing) {
      existing.activityMs = Math.max(existing.activityMs, threadMs);
      existing.needsYou = Math.max(existing.needsYou, thread.needsYou ? 1 : 0);
    } else {
      candidates.set(rid, {
        roomId: rid,
        activityMs: Math.max(threadMs, parseMs(room?.lastMessageAt), parseMs(room?.updatedAt)),
        needsYou: thread.needsYou ? 1 : 0,
      });
    }
  }

  const ordered = [...candidates.values()].sort((a, b) => b.activityMs - a.activityMs || b.needsYou - a.needsYou || b.roomId - a.roomId);
  for (const candidate of ordered) {
    if (roomIds.length >= maxPrefetchRooms) break;
    push(candidate.roomId, false);
  }

  return { roomIds, thumbnailRoomIds };
}

/**
 * Whether local SQLite already holds the latest messages for a room/thread, avoiding redundant
 * `/api/history` fetches while still letting legacy snapshots without authoritative `lastId` refresh.
 */
export function isRoomCacheFresh(
  room: MirrorRoomRecord | null,
  thread: MirrorThreadRecord | null,
  cached: readonly MirrorChatMsg[],
): boolean {
  if (room !== null) {
    const authoritativeLastId = room.data.lastId ?? null;
    if (authoritativeLastId !== null) {
      const effectiveLastId = Math.max(authoritativeLastId, room.lastMessageId ?? 0);
      return room.newestLoadedMsgId !== null && room.newestLoadedMsgId >= effectiveLastId && cached.length > 0;
    }
    if (
      cached.length === 0 &&
      room.hasEarlier === false &&
      room.lastMessageId === null &&
      !room.lastMessageAt &&
      !room.lastMessagePreview?.trim() &&
      room.unreadCount === 0
    ) {
      return true;
    }
    return false;
  }

  if (thread !== null && cached.length > 0) {
    const threadLastMs = parseMs(thread.summary.lastAt);
    const cachedLastMs = parseMs(cached.at(-1)?.at);
    const cachedCount = cached.filter((m) => !m.event).length;
    return (threadLastMs === 0 || cachedLastMs >= threadLastMs) && cachedCount >= (thread.summary.replies ?? 0);
  }

  return false;
}

/** Extracts unique inline `/uploads/...` image attachment paths from chat messages. */
export function extractInlineImagePaths(messages: readonly { files?: readonly { kind?: string; url?: string }[] }[]): string[] {
  const seen = new Set<string>();
  for (const msg of messages) {
    for (const file of msg.files ?? []) {
      if (file.kind === "image" && typeof file.url === "string" && file.url.startsWith("/uploads/")) {
        seen.add(file.url);
      }
    }
  }
  return [...seen];
}

export type RoomPreviewLike = Pick<RoomRow, "id" | "last" | "lastAt" | "lastMine" | "lastId" | "unread">;

/** The newest non-event message in a room's held chat (messages are oldest first). */
export function latestSaidMessage(chat: readonly ChatMsg[] | undefined): ChatMsg | undefined {
  if (!chat) return undefined;
  for (let i = chat.length - 1; i >= 0; i -= 1) {
    const msg = chat[i];
    if (msg && !msg.event) return msg;
  }
  return undefined;
}

/**
 * Whether a room summary from `rooms[]` is strictly newer than the messages held locally for that room.
 * Prefers the server's monotonic `lastId`, falling back to `lastAt`, same-millisecond `lastMine` flips,
 * preview presence, and `unread` for older servers that omit `lastId`.
 */
export function isRoomChatStale(row: RoomPreviewLike | undefined, heldChat: readonly ChatMsg[] | undefined): boolean {
  if (!row) return false;
  const latest = latestSaidMessage(heldChat);
  if (row.lastId != null) {
    return latest === undefined || row.lastId > latest.id;
  }
  if (latest === undefined) {
    return Boolean(row.lastAt || (row.last && row.last.trim() !== "") || row.unread > 0);
  }
  const rowMs = row.lastAt ? Date.parse(row.lastAt) : Number.NaN;
  const heldMs = latest.at ? Date.parse(latest.at) : Number.NaN;
  if (!Number.isNaN(rowMs)) {
    if (Number.isNaN(heldMs) || rowMs > heldMs) return true;
    if (rowMs === heldMs && row.lastMine != null && Boolean(row.lastMine) !== Boolean(latest.mine)) return true;
  }
  if (row.unread > 0 && latest.mine === true) return true;
  return false;
}
