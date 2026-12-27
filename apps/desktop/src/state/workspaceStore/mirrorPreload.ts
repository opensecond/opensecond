import type { MirrorRoomRecord, MirrorThreadRecord } from "@opensecond/client-sync/mappers";
import { isRoomCacheFresh, resolveNetworkPrefetchBudget, selectPrefetchRoomIds } from "@opensecond/client-sync/prefetchPolicy";
import type { AnchorThread, ChatMsg, RoomRow, ThreadSummary } from "@/api/types.ts";
import { HISTORY_PAGE_SIZE } from "@/api/wire.ts";
import { getDesktopBridge } from "@/platform/bridge.ts";
import { reconcileHydratedRoomMessages, sanitizeMessagesForCache } from "../offlineCache.ts";
import { syncMessagePinFlags } from "./helpers.ts";
import { pruneStoreRooms } from "./roomMemoryLru.ts";
import type { WorkspaceGet, WorkspaceRuntime, WorkspaceSet } from "./types.ts";

const PRELOAD_MESSAGE_LIMIT = 50;
const PRELOAD_MAX_ROOMS = 20;
const PRELOAD_TOP_ROOMS = 5;
const PRELOAD_CONCURRENCY = 2;

function isPreloadBlockedMode(mode: string): boolean {
  return mode === "preview" || mode === "signed_out" || mode === "no_internet" || mode === "offline";
}

function messageIdBounds(messages: readonly ChatMsg[]): { oldest: number | null; newest: number | null } {
  let oldest: number | null = null;
  let newest: number | null = null;
  for (const msg of messages) {
    if (typeof msg.id !== "number" || !Number.isFinite(msg.id) || msg.id <= 0) continue;
    if (oldest === null || msg.id < oldest) oldest = msg.id;
    if (newest === null || msg.id > newest) newest = msg.id;
  }
  return { oldest, newest };
}

function roomRowToMirrorRecord(
  serverId: string,
  row: RoomRow,
  messages: readonly ChatMsg[],
  hasEarlier: boolean | undefined,
): MirrorRoomRecord {
  const { oldest, newest } = messageIdBounds(messages);
  return {
    serverId,
    id: row.id,
    spaceId: row.space ?? 1,
    parentId: row.parent ?? null,
    taskId: row.task ?? null,
    name: row.name,
    kind: row.kind ?? "ongoing",
    visibility: row.visibility ?? "private",
    archived: !row.active,
    starred: Boolean(row.starred),
    unreadCount: row.unread ?? 0,
    needsCount: row.needs ?? 0,
    lastMessageId: row.lastId ?? null,
    lastMessagePreview: row.last ?? null,
    lastMessageAt: row.lastAt ?? null,
    lastMine: Boolean(row.lastMine),
    leadAgentId: row.leadAgentId ?? null,
    groupBrief: row.groupBrief ?? null,
    groupBriefVersion: row.groupBriefVersion ?? 0,
    groupBriefUpdatedBy: row.groupBriefUpdatedBy ?? null,
    notificationMode: row.notifications?.mode ?? null,
    oldestLoadedMsgId: oldest,
    newestLoadedMsgId: newest,
    hasEarlier: hasEarlier ?? true,
    data: row,
    updatedAt: row.lastAt ?? "",
    deletedAt: null,
  };
}

function anchorThreadToMirrorRecord(serverId: string, thread: AnchorThread, roomRow: RoomRow | undefined): MirrorThreadRecord {
  const status = thread.threadStatus ?? (thread.status === "done" || thread.status === "cancelled" ? "archived" : "open");
  const updatedAt = thread.lastAt ?? "";
  const summary: ThreadSummary = {
    activity: thread.executionActivity ?? "idle",
    channelId: roomRow?.parent ?? roomRow?.id ?? thread.room,
    createdAt: updatedAt,
    handle: `thread-${thread.room}`,
    id: thread.room,
    lastAt: thread.lastAt ?? null,
    parentThreadId: roomRow?.parent ?? null,
    phase: thread.phase ?? null,
    replies: thread.replies,
    spaceId: roomRow?.space ?? 1,
    status,
    statusLabel: thread.status,
    statusSummary: thread.statusSummary ?? thread.title,
    surface: thread.surface ?? "recent",
    threadGroup: thread.threadGroup ?? "active",
    threadState: status === "archived" ? "done" : "running",
    title: thread.title,
    unread: thread.unread ?? 0,
    updatedAt,
  };
  return {
    serverId,
    id: thread.room,
    roomId: thread.room,
    spaceId: roomRow?.space ?? null,
    parentRoomId: roomRow?.parent ?? null,
    taskId: thread.task,
    title: thread.title,
    status,
    phase: thread.phase?.kind ?? null,
    urgencyTier: null,
    assigneeAgentId: null,
    needsYou: thread.surface === "needs_you" || thread.phase?.kind === "waiting",
    workStage: null,
    workKind: null,
    closureKind: null,
    firstDoneAt: null,
    needsDecision: false,
    blocked: false,
    shippedLabel: null,
    regressionFound: false,
    leadKind: null,
    leadAgentId: null,
    summary,
    detailJson: null,
    etag: null,
    detailFetchedAt: null,
    updatedAt,
    deletedAt: null,
  };
}

export interface RunRoomPreloadParams {
  rt: WorkspaceRuntime;
  set: WorkspaceSet;
  get: WorkspaceGet;
  signal: AbortSignal;
  connectGen: number;
  spaceId?: number;
}

/** Preloads top active channels, DMs, and open threads into memory and SQLite mirror with bounded concurrency. */
export async function runRoomPreload({ rt, set, get, signal, connectGen, spaceId }: RunRoomPreloadParams): Promise<void> {
  const startState = get();
  const client = rt.client;
  const serverUrl = startState.primaryUrl;
  const workspace = startState.state;
  if (!client || !serverUrl || !workspace || isPreloadBlockedMode(startState.connectionMode)) return;

  const allRows = workspace.rooms ?? [];
  const rowById = new Map<number, RoomRow>();
  for (const row of allRows) rowById.set(row.id, row);

  const roomRecords = allRows.map((row) =>
    roomRowToMirrorRecord(serverUrl, row, startState.roomMessages[row.id] ?? [], startState.roomHasEarlier[row.id]),
  );
  const threadRecords = (workspace.taskThreads ?? []).map((thread) =>
    anchorThreadToMirrorRecord(serverUrl, thread, rowById.get(thread.room)),
  );
  const threadByRoomId = new Map<number, MirrorThreadRecord>();
  for (const thread of threadRecords) {
    const rid = thread.roomId ?? thread.id;
    if (rid > 0) threadByRoomId.set(rid, thread);
  }

  const scopedRooms = spaceId !== undefined ? roomRecords.filter((r) => r.spaceId === spaceId) : roomRecords;
  const scopedThreads = spaceId !== undefined ? threadRecords.filter((t) => t.spaceId === null || t.spaceId === spaceId) : threadRecords;

  const budget = resolveNetworkPrefetchBudget({
    isSlowConnection: startState.failover?.health === "slow_connecting" || startState.failover?.health === "degraded",
    defaultTopRooms: PRELOAD_TOP_ROOMS,
    defaultMaxRooms: PRELOAD_MAX_ROOMS,
    defaultConcurrency: PRELOAD_CONCURRENCY,
  });
  const { roomIds } = selectPrefetchRoomIds({
    rooms: scopedRooms,
    threads: scopedThreads,
    activeRoomId: startState.activeRoom,
    topRoomsCount: budget.topRoomsCount,
    maxPrefetchRooms: budget.maxPrefetchRooms,
  });
  const candidateIds = workspace.room === startState.activeRoom ? roomIds.filter((id) => id !== startState.activeRoom) : roomIds;
  if (candidateIds.length === 0) return;

  const bridge = getDesktopBridge();
  const shouldStop = (): boolean => {
    if (signal.aborted || connectGen !== rt.connectGeneration) return true;
    const cur = get();
    return cur.primaryUrl !== serverUrl || rt.client !== client || isPreloadBlockedMode(cur.connectionMode);
  };

  const preloadRoom = async (roomId: number): Promise<void> => {
    if (shouldStop()) return;
    try {
      const curBefore = get();
      const row = curBefore.state?.rooms?.find((r) => r.id === roomId);
      const threadRec = threadByRoomId.get(roomId) ?? null;
      const inMem = curBefore.roomMessages[roomId] ?? [];
      const memRoomRec = row ? roomRowToMirrorRecord(serverUrl, row, inMem, curBefore.roomHasEarlier[roomId]) : null;
      if (isRoomCacheFresh(memRoomRec, threadRec, inMem)) return;

      const [mirrorRoom, mirrorMsgsRaw] = await Promise.all([
        bridge.mirror?.getRoom?.(serverUrl, roomId).catch(() => null) ?? Promise.resolve(null),
        bridge.mirror?.listRoomMessages?.(serverUrl, roomId, PRELOAD_MESSAGE_LIMIT).catch(() => [] as ChatMsg[]) ??
          Promise.resolve([] as ChatMsg[]),
      ]);
      if (shouldStop()) return;

      const mirrorMsgs = Array.isArray(mirrorMsgsRaw) ? sanitizeMessagesForCache(mirrorMsgsRaw) : [];
      if (mirrorMsgs.length > 0 && (get().roomMessages[roomId]?.length ?? 0) === 0) {
        set((prev) => {
          if (shouldStop() || (prev.roomMessages[roomId]?.length ?? 0) > 0) return prev;
          const synced = syncMessagePinFlags(mirrorMsgs, prev.pinnedByRoom[roomId] ?? []);
          return pruneStoreRooms(
            rt,
            prev,
            { ...prev.roomMessages, [roomId]: synced },
            mirrorRoom ? { ...prev.roomHasEarlier, [roomId]: mirrorRoom.hasEarlier } : prev.roomHasEarlier,
            prev.pinnedByRoom,
            roomId,
          );
        });
      }

      const effectiveMirrorRoom: MirrorRoomRecord | null = mirrorRoom
        ? {
            ...mirrorRoom,
            lastMessageId: memRoomRec
              ? Math.max(memRoomRec.lastMessageId ?? 0, mirrorRoom.lastMessageId ?? 0) || null
              : mirrorRoom.lastMessageId,
            data: memRoomRec ? { ...mirrorRoom.data, lastId: memRoomRec.data.lastId ?? mirrorRoom.data.lastId } : mirrorRoom.data,
          }
        : null;
      if (isRoomCacheFresh(effectiveMirrorRoom, threadRec, mirrorMsgs)) return;

      const knownMsgs = mirrorMsgs.length >= inMem.length ? mirrorMsgs : inMem;
      const canFetchAfter =
        knownMsgs.length >= PRELOAD_MESSAGE_LIMIT || (knownMsgs.length > 0 && effectiveMirrorRoom?.hasEarlier === false);
      const after = canFetchAfter ? (effectiveMirrorRoom?.newestLoadedMsgId ?? messageIdBounds(knownMsgs).newest ?? 0) : 0;

      const page = await client.history(roomId, { after }, signal);
      if (shouldStop() || !Array.isArray(page?.chat)) return;

      if (page.chat.length > 0) {
        const hasEarlier = after === 0 ? page.chat.length >= HISTORY_PAGE_SIZE : undefined;
        set((prev) => {
          if (shouldStop()) return prev;
          const merged = reconcileHydratedRoomMessages(prev.roomMessages[roomId] ?? [], page.chat);
          const synced = syncMessagePinFlags(merged, prev.pinnedByRoom[roomId] ?? []);
          return pruneStoreRooms(
            rt,
            prev,
            { ...prev.roomMessages, [roomId]: synced },
            hasEarlier !== undefined ? { ...prev.roomHasEarlier, [roomId]: hasEarlier } : prev.roomHasEarlier,
            prev.pinnedByRoom,
            roomId,
          );
        });
        bridge.mirror
          ?.upsertRoomMessages?.(
            serverUrl,
            roomId,
            sanitizeMessagesForCache(page.chat),
            hasEarlier !== undefined ? { hasEarlier } : undefined,
          )
          .catch(() => undefined);
      } else if (after === 0) {
        set((prev) => (shouldStop() ? prev : { roomHasEarlier: { ...prev.roomHasEarlier, [roomId]: false } }));
        bridge.mirror?.upsertRoomMessages?.(serverUrl, roomId, [], { hasEarlier: false }).catch(() => undefined);
      }
    } catch {
      // Best-effort preload: skip failed room so remaining targets still warm up.
    }
  };

  let cursor = 0;
  const workerCount = Math.max(1, Math.min(PRELOAD_CONCURRENCY, budget.concurrency, candidateIds.length));
  await Promise.all(
    Array.from({ length: workerCount }, async () => {
      while (!shouldStop() && cursor < candidateIds.length) {
        const roomId = candidateIds[cursor]!;
        cursor += 1;
        await preloadRoom(roomId);
      }
    }),
  );
}
