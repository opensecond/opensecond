import type { ChatMsg, PinnedMessage } from "@/api/types.ts";

export const MAX_HOT_ROOMS = 40;
export const MAX_HOT_MESSAGES_PER_ROOM = 200;

export interface PruneRoomMemoryParams {
  roomMessages: Record<number, ChatMsg[]>;
  roomHasEarlier: Record<number, boolean>;
  pinnedByRoom: Record<number, PinnedMessage[]>;
  order: readonly number[];
  protectedRoomIds: ReadonlySet<number>;
  activeRoomId: number;
  maxRooms?: number;
  maxMessagesPerNonActiveRoom?: number;
}

export interface PruneRoomMemoryResult {
  roomMessages: Record<number, ChatMsg[]>;
  roomHasEarlier: Record<number, boolean>;
  pinnedByRoom: Record<number, PinnedMessage[]>;
  order: number[];
  evictedRoomIds: number[];
}

/** Moves `roomId` to the most-recently-used tail of `order` without duplicates. */
export function touchRoomLru(order: readonly number[], roomId: number): number[] {
  return Number.isFinite(roomId) ? [...order.filter((id) => id !== roomId), roomId] : [...order];
}

/** Collects room IDs that must stay hot in memory (non-empty drafts or active live turns). */
export function collectProtectedRoomIds(
  drafts: Record<number, string>,
  liveByRoom: Record<number, unknown>,
  liveLanes?: Record<number, Record<string, unknown>>,
): Set<number> {
  const out = new Set<number>();
  const addIf = (rec: Record<string, unknown>, keep: (v: unknown) => boolean) => {
    for (const [k, v] of Object.entries(rec)) {
      const id = Number(k);
      if (Number.isFinite(id) && keep(v)) out.add(id);
    }
  };
  addIf(drafts, (v) => typeof v === "string" && v.trim().length > 0);
  addIf(liveByRoom, Boolean);
  if (liveLanes) addIf(liveLanes, (v) => Boolean(v && Object.keys(v).length > 0));
  return out;
}

/** Evicts oldest non-protected rooms above `maxRooms` and trims non-active rooms above `maxMessagesPerNonActiveRoom`. */
export function pruneRoomMemory(p: PruneRoomMemoryParams): PruneRoomMemoryResult {
  const maxRooms = Math.max(1, p.maxRooms ?? MAX_HOT_ROOMS);
  const maxMsgs = Math.max(1, p.maxMessagesPerNonActiveRoom ?? MAX_HOT_MESSAGES_PER_ROOM);

  const loaded = new Set<number>();
  for (const k of Object.keys(p.roomMessages)) {
    const id = Number(k);
    if (Number.isFinite(id)) loaded.add(id);
  }

  const seen = new Set<number>();
  const tracked: number[] = [];
  for (const id of p.order) {
    if (Number.isFinite(id) && !seen.has(id)) {
      seen.add(id);
      tracked.push(id);
    }
  }
  const untracked = [...loaded].filter((id) => !seen.has(id)).sort((a, b) => a - b);
  const order = untracked.length ? [...untracked, ...tracked] : tracked;

  const evictedRoomIds: number[] = [];
  const evicted = new Set<number>();
  for (let excess = loaded.size - maxRooms, i = 0; excess > 0 && i < order.length; i += 1) {
    const id = order[i]!;
    if (!loaded.has(id) || id === p.activeRoomId || p.protectedRoomIds.has(id)) continue;
    evicted.add(id);
    evictedRoomIds.push(id);
    excess -= 1;
  }

  let { roomMessages, roomHasEarlier, pinnedByRoom } = p;
  if (evictedRoomIds.length) {
    roomMessages = { ...roomMessages };
    let ce = false;
    let cp = false;
    for (const id of evictedRoomIds) {
      delete roomMessages[id];
      if (id in roomHasEarlier) {
        if (!ce) {
          roomHasEarlier = { ...roomHasEarlier };
          ce = true;
        }
        delete roomHasEarlier[id];
      }
      if (id in pinnedByRoom) {
        if (!cp) {
          pinnedByRoom = { ...pinnedByRoom };
          cp = true;
        }
        delete pinnedByRoom[id];
      }
    }
  }

  let cm = roomMessages !== p.roomMessages;
  let ce = roomHasEarlier !== p.roomHasEarlier;
  for (const [k, msgs] of Object.entries(roomMessages)) {
    const id = Number(k);
    if (!Number.isFinite(id) || id === p.activeRoomId || !msgs || msgs.length <= maxMsgs) continue;
    if (!cm) {
      roomMessages = { ...roomMessages };
      cm = true;
    }
    roomMessages[id] = msgs.slice(-maxMsgs);
    if (roomHasEarlier[id] !== true) {
      if (!ce) {
        roomHasEarlier = { ...roomHasEarlier };
        ce = true;
      }
      roomHasEarlier[id] = true;
    }
  }

  return {
    roomMessages,
    roomHasEarlier,
    pinnedByRoom,
    order: evicted.size ? order.filter((id) => !evicted.has(id)) : order,
    evictedRoomIds,
  };
}

/** Touches optional target + active room and prunes renderer room caches with draft/live protection. */
export function pruneStoreRooms(
  rt: {
    roomLruOrder: number[];
    liveStore: { getState: () => { byRoom: Record<number, unknown>; lanes?: Record<number, Record<string, unknown>> } };
  },
  prev: { drafts: Record<number, string>; activeRoom: number },
  roomMessages: Record<number, ChatMsg[]>,
  roomHasEarlier: Record<number, boolean>,
  pinnedByRoom: Record<number, PinnedMessage[]>,
  touchedRoomId?: number,
  activeRoomId = prev.activeRoom,
): Pick<PruneRoomMemoryResult, "roomMessages" | "roomHasEarlier" | "pinnedByRoom"> {
  let order = rt.roomLruOrder;
  if (touchedRoomId !== undefined && touchedRoomId !== activeRoomId) order = touchRoomLru(order, touchedRoomId);
  order = touchRoomLru(order, activeRoomId);
  const live = rt.liveStore.getState();
  const res = pruneRoomMemory({
    roomMessages,
    roomHasEarlier,
    pinnedByRoom,
    order,
    protectedRoomIds: collectProtectedRoomIds(prev.drafts, live.byRoom, live.lanes),
    activeRoomId,
  });
  rt.roomLruOrder = res.order;
  return { roomMessages: res.roomMessages, roomHasEarlier: res.roomHasEarlier, pinnedByRoom: res.pinnedByRoom };
}
