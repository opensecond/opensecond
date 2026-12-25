import type { Agent, AgentInfoResponse, ChatPage, GroupInfoResponse, OpenSecondApi } from "@/api";
import { ENTITY_KINDS, type MirrorChatMsg, type MirrorDb, type MirrorRoomRecord, type MirrorThreadRecord } from "@/mirror";

export interface PrefetchImageLoader {
  load(path: string, options?: { thumbWidth?: number; thumbFormat?: "webp" | "jpeg" | null; signal?: AbortSignal }): Promise<string>;
}

export interface IdlePrefetchOptions {
  mirror: MirrorDb;
  api: Pick<OpenSecondApi, "agents" | "scopes" | "chat">;
  imageLoader?: PrefetchImageLoader;
  isIdle?: () => boolean;
  concurrency?: number;
  idleDelayMs?: number;
  topRoomsCount?: number;
  maxPrefetchRooms?: number;
  targetMessagesPerRoom?: number;
  thumbWidth?: number;
  prefetchCooldownMs?: number;
  onDataUpdated?: (serverId: string, updatedRoomIds?: readonly number[]) => void;
  now?: () => number;
  timers?: Pick<typeof globalThis, "setTimeout" | "clearTimeout">;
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

async function runBounded<T>(
  items: readonly T[],
  concurrency: number,
  signal: AbortSignal,
  worker: (item: T) => Promise<void>,
): Promise<void> {
  let cursor = 0;
  const count = Math.max(1, Math.min(concurrency, items.length));
  await Promise.all(
    Array.from({ length: count }, async () => {
      while (!signal.aborted && cursor < items.length) {
        const idx = cursor;
        cursor += 1;
        await worker(items[idx]!);
      }
    }),
  );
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

/**
 * Background idle prefetcher hydrating all Agent Info records, all Group Info rosters,
 * Tier-1 active channels/DMs (with inline WebP thumbnails), and Tier-2 recent rooms and
 * task threads (bounded at `maxPrefetchRooms`) into SQLite for 0 ms opens.
 */
export function createIdlePrefetcher(options: IdlePrefetchOptions) {
  const {
    mirror,
    api,
    imageLoader,
    isIdle = () => true,
    concurrency = 2,
    idleDelayMs = 400,
    topRoomsCount = 5,
    maxPrefetchRooms = 48,
    targetMessagesPerRoom = 50,
    thumbWidth = 400,
    prefetchCooldownMs = 60_000,
    onDataUpdated,
    now = () => Date.now(),
    timers = globalThis,
  } = options;

  const lastCompletedAt = new Map<string, number>();
  let pendingTimer: ReturnType<typeof setTimeout> | undefined;
  let activeController: AbortController | null = null;
  let activeRun: Promise<void> | null = null;

  function cancel(): void {
    if (pendingTimer !== undefined) {
      timers.clearTimeout(pendingTimer);
      pendingTimer = undefined;
    }
    if (activeController) {
      activeController.abort();
      activeController = null;
    }
  }

  async function runNow(serverId: string, activeRoomId?: number, externalSignal?: AbortSignal): Promise<void> {
    if (activeRun) return activeRun;
    const controller = new AbortController();
    activeController = controller;
    const abortFromExternal = () => controller.abort(externalSignal?.reason);
    externalSignal?.addEventListener("abort", abortFromExternal, { once: true });

    const task = (async () => {
      const signal = controller.signal;
      let changed = false;

      // 1. All Agent Info records.
      let agents: Agent[] = [];
      try {
        agents = await api.agents.list(signal);
        if (agents.length > 0 && !signal.aborted) {
          mirror.upsertAgents(serverId, agents);
          changed = true;
        }
      } catch {
        // Older server or transient error: fall back to already-mirrored agents.
      }
      const agentIds = [...new Set([...agents.map((a) => a.id), ...mirror.listAgents(serverId).map((a) => a.id)])];
      await runBounded(agentIds, concurrency, signal, async (agentId) => {
        try {
          const info: AgentInfoResponse = await api.agents.info(agentId, signal);
          if (!signal.aborted) {
            mirror.upsertAgents(serverId, [info]);
            mirror.upsertEntity(serverId, {
              kind: ENTITY_KINDS.AGENT_INFO,
              entityKey: agentId,
              roomId: info.dmRoomId ?? null,
              payload: info,
            });
            changed = true;
          }
        } catch {
          // Individual agent info missing/404: continue prefetching others.
        }
      });

      if (signal.aborted) return;

      // 2. All Group Info rosters (room_members).
      const allRooms = mirror.listRooms(serverId).filter((r) => !r.archived);
      const groupRooms = allRooms.filter((r) => r.kind === "ongoing");
      await runBounded(groupRooms, concurrency, signal, async (room) => {
        try {
          const groupInfo: GroupInfoResponse = await api.scopes.groupInfo(room.id, signal);
          if (!signal.aborted) {
            mirror.upsertRooms(serverId, [
              {
                ...room.data,
                id: groupInfo.room,
                name: groupInfo.name,
                kind: groupInfo.kind,
                visibility: groupInfo.visibility,
                space: groupInfo.spaceId,
                active: !groupInfo.archived,
                starred: groupInfo.starred,
                groupBrief: groupInfo.groupBrief ?? null,
                groupBriefVersion: groupInfo.groupBriefVersion ?? 0,
                groupBriefUpdatedBy: groupInfo.groupBriefUpdatedBy ?? null,
                leadAgentId: groupInfo.leadAgentId ?? null,
              },
            ]);
            mirror.replaceRoomMembers(serverId, groupInfo.room, groupInfo.members);
            mirror.upsertEntity(serverId, {
              kind: ENTITY_KINDS.GROUP_INFO,
              entityKey: String(groupInfo.room),
              roomId: groupInfo.room,
              payload: groupInfo,
            });
            changed = true;
          }
        } catch {
          // Older server or inaccessible group: skip cleanly.
        }
      });

      if (signal.aborted) return;

      // 3. Tier-1 channels/DMs (messages + inline WebP thumbnails) and Tier-2 recent rooms & task threads (messages only).
      const allThreads = mirror.listThreads(serverId);
      const roomById = new Map<number, MirrorRoomRecord>();
      for (const r of allRooms) roomById.set(r.id, r);
      const threadByRoomId = new Map<number, MirrorThreadRecord>();
      for (const t of allThreads) {
        const rid = t.roomId ?? t.id;
        if (rid > 0) threadByRoomId.set(rid, t);
      }
      const { roomIds: prefetchRoomIds, thumbnailRoomIds } = selectPrefetchRoomIds({
        rooms: allRooms,
        threads: allThreads,
        activeRoomId,
        topRoomsCount,
        maxPrefetchRooms,
      });

      const updatedRoomIds = new Set<number>();
      const imagePaths = new Set<string>();
      await runBounded(prefetchRoomIds, concurrency, signal, async (roomId) => {
        const room = roomById.get(roomId) ?? mirror.getRoom(serverId, roomId);
        const thread = threadByRoomId.get(roomId) ?? null;
        const cached = mirror.listMessages(serverId, roomId, targetMessagesPerRoom);
        let msgs = cached;
        if (!isRoomCacheFresh(room, thread, cached)) {
          try {
            const after =
              cached.length >= targetMessagesPerRoom || (cached.length > 0 && room?.hasEarlier === false)
                ? (room?.newestLoadedMsgId ?? cached.at(-1)?.id ?? 0)
                : 0;
            const page: ChatPage = await api.chat.history(roomId, { after }, signal);
            if (!signal.aborted && page.chat.length > 0) {
              mirror.upsertMessages(serverId, roomId, page.chat, {
                hasEarlier: after === 0 ? page.chat.length >= 60 : undefined,
              });
              msgs = mirror.listMessages(serverId, roomId, targetMessagesPerRoom);
              updatedRoomIds.add(roomId);
              changed = true;
            } else if (!signal.aborted && after === 0 && page.chat.length === 0 && room !== null) {
              mirror.updateRoomPagination(serverId, roomId, { hasEarlier: false });
            }
          } catch {
            // Skip room on error so remaining rooms and task threads still prefetch.
          }
        }
        if (thumbnailRoomIds.has(roomId)) {
          for (const path of extractInlineImagePaths(msgs)) {
            imagePaths.add(path);
          }
        }
      });

      if (signal.aborted) return;

      if (imageLoader && imagePaths.size > 0) {
        await runBounded([...imagePaths], concurrency, signal, async (path) => {
          try {
            await imageLoader.load(path, { thumbWidth, thumbFormat: "webp", signal });
          } catch {
            // Thumbnail prefetch is best-effort.
          }
        });
      }

      if (!signal.aborted) {
        lastCompletedAt.set(serverId, now());
        if (changed) {
          onDataUpdated?.(serverId, [...updatedRoomIds]);
        }
      }
    })().finally(() => {
      externalSignal?.removeEventListener("abort", abortFromExternal);
      if (activeController === controller) activeController = null;
      activeRun = null;
    });

    activeRun = task;
    return task;
  }

  function schedule(serverId: string, activeRoomId?: number): void {
    const last = lastCompletedAt.get(serverId);
    if (last !== undefined && now() - last < prefetchCooldownMs) {
      return;
    }
    if (pendingTimer !== undefined) {
      timers.clearTimeout(pendingTimer);
    }
    pendingTimer = timers.setTimeout(() => {
      pendingTimer = undefined;
      if (!isIdle()) return;
      runNow(serverId, activeRoomId).catch(() => undefined);
    }, idleDelayMs);
  }

  function resetCooldown(serverId?: string): void {
    if (serverId === undefined) lastCompletedAt.clear();
    else lastCompletedAt.delete(serverId);
  }

  return {
    schedule,
    runNow,
    cancel,
    resetCooldown,
  };
}

export type IdlePrefetcher = ReturnType<typeof createIdlePrefetcher>;
