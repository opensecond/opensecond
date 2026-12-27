import type { MirrorRoomRecord, MirrorThreadRecord } from "./mappers";

/** Stage-1 bootstrap fetches metadata plus the active/top rooms for fast first paint. */
export const STAGE1_ROOMS_LIMIT = 8;
export const STAGE1_ROOMS_LIMIT_CELLULAR = 3;
export const STAGE1_ROOMS_LIMIT_SLOW = 2;
export const STAGE1_MESSAGES_PER_ROOM = 25;

/** Stage-2 background hydration fetches remaining active rooms in bounded batches. */
export const STAGE2_BATCH_SIZE = 5;
export const STAGE2_MESSAGES_PER_ROOM = 30;
export const STAGE2_MAX_ROOMS_FAST = 24;
export const STAGE2_MAX_ROOMS_CELLULAR = 8;
export const STAGE2_MAX_ROOMS_SLOW = 3;

function parseMs(iso: string | null | undefined): number {
  if (!iso) return 0;
  const ms = Date.parse(iso);
  return Number.isFinite(ms) ? ms : 0;
}

function roomHasServerActivity(room: MirrorRoomRecord): boolean {
  return room.lastMessageId !== null || Boolean(room.lastMessageAt) || Boolean(room.lastMessagePreview?.trim()) || room.unreadCount > 0;
}

export interface PlanStage2RoomBatchesParams {
  rooms: readonly MirrorRoomRecord[];
  threads: readonly MirrorThreadRecord[];
  hydratedRoomIds: ReadonlySet<number>;
  excludeRoomIds?: ReadonlySet<number>;
  maxRooms: number;
  batchSize?: number;
}

/**
 * Selects active, unarchived rooms and threads that have server activity and are not yet hydrated,
 * orders them by recency and `needsYou`, caps at `maxRooms`, and splits into chunks of `batchSize`.
 */
export function planStage2RoomBatches(params: PlanStage2RoomBatchesParams): number[][] {
  const { rooms, threads, hydratedRoomIds, excludeRoomIds, maxRooms } = params;
  const batchSize = Math.max(1, params.batchSize ?? STAGE2_BATCH_SIZE);
  if (maxRooms <= 0) return [];

  const roomById = new Map<number, MirrorRoomRecord>();
  const archivedRoomIds = new Set<number>();
  for (const room of rooms) {
    roomById.set(room.id, room);
    if (room.archived) archivedRoomIds.add(room.id);
  }

  const candidates = new Map<number, { roomId: number; activityMs: number; needsYou: number }>();

  for (const room of rooms) {
    if (room.id <= 0 || room.archived || hydratedRoomIds.has(room.id) || excludeRoomIds?.has(room.id)) continue;
    if (!roomHasServerActivity(room)) continue;
    candidates.set(room.id, {
      roomId: room.id,
      activityMs: Math.max(parseMs(room.lastMessageAt), parseMs(room.updatedAt)),
      needsYou: room.needsCount > 0 ? 1 : 0,
    });
  }

  for (const thread of threads) {
    const rid = thread.roomId ?? thread.id;
    if (rid <= 0 || archivedRoomIds.has(rid) || thread.status === "archived") continue;
    if (hydratedRoomIds.has(rid) || excludeRoomIds?.has(rid)) continue;
    const room = roomById.get(rid);
    const hasActivity =
      (thread.summary.replies ?? 0) > 0 ||
      Boolean(thread.summary.lastMessage?.trim()) ||
      Boolean(thread.summary.lastAt) ||
      (room !== undefined && roomHasServerActivity(room));
    if (!hasActivity) continue;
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

  const orderedIds = [...candidates.values()]
    .sort((a, b) => b.activityMs - a.activityMs || b.needsYou - a.needsYou || b.roomId - a.roomId)
    .slice(0, maxRooms)
    .map((entry) => entry.roomId);

  const batches: number[][] = [];
  for (let i = 0; i < orderedIds.length; i += batchSize) {
    batches.push(orderedIds.slice(i, i + batchSize));
  }
  return batches;
}
