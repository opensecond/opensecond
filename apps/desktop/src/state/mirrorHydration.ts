import { projectOpenSecondState, type HydratedMirrorState } from "@opensecond/client-sync/mappers";
import type { ChatMsg, OpenSecondState, PinnedMessage, SpaceView } from "@/api/types.ts";
import type { HydratedTopRoomsState, OpenSecondBridge } from "@/shared/ipc.ts";

const TOP_HYDRATE_ROOMS = 35;
const TOP_HYDRATE_MESSAGES_PER_ROOM = 50;
const KEPT_CACHED_MESSAGES = 200;

export interface ProjectedMirrorColdStart {
  source: "mirror" | "legacy" | "none";
  workspace: { activeRoom: number; state: OpenSecondState } | null;
  room: { roomId: number; messages: ChatMsg[]; pinned?: PinnedMessage[] } | null;
  spaces?: SpaceView[];
  hasEarlier?: boolean;
  roomMessagesByRoom?: Record<number, ChatMsg[]>;
  roomHasEarlierByRoom?: Record<number, boolean>;
  syncMeta?: { lastSeq: number; etag: string | null } | null;
}

const isSnapshotState = (raw: unknown): raw is OpenSecondState =>
  Boolean(
    raw && typeof raw === "object" && typeof (raw as OpenSecondState).room === "number" && Array.isArray((raw as OpenSecondState).chat),
  );

const isChatMsgList = (raw: unknown): raw is ChatMsg[] =>
  Array.isArray(raw) && raw.every((item) => item && typeof item === "object" && typeof (item as { id?: unknown }).id === "number");

/** Reads per-hut legacy JSON workspace and active-room snapshots (lazy chunk). */
export async function hydrateWorkspaceFromCacheImpl(
  bridge: OpenSecondBridge,
  serverUrl: string,
  activeRoom: number,
  sanitizeState: (state: OpenSecondState) => OpenSecondState,
  sanitizeMessages: (messages: readonly ChatMsg[]) => ChatMsg[],
): Promise<{
  workspace: { activeRoom: number; state: OpenSecondState } | null;
  room: { roomId: number; messages: ChatMsg[]; pinned?: PinnedMessage[] } | null;
}> {
  const [wsRaw, roomRaw] = await Promise.all([
    bridge.cache.readWorkspace(serverUrl).catch(() => null),
    bridge.cache.readRoom(serverUrl, activeRoom).catch(() => null),
  ]);
  const workspace = wsRaw && isSnapshotState(wsRaw.state) ? { activeRoom: wsRaw.activeRoom, state: sanitizeState(wsRaw.state) } : null;
  const room =
    roomRaw && isChatMsgList(roomRaw.messages)
      ? {
          roomId: roomRaw.roomId,
          messages: sanitizeMessages(roomRaw.messages),
          ...(Array.isArray(roomRaw.pinned) ? { pinned: roomRaw.pinned as PinnedMessage[] } : {}),
        }
      : null;
  return { workspace, room };
}

/** Projects a hydrated SQLite mirror payload (single-room or bulk top-N) into renderer cold-start state. */
function projectMirrorColdStart(
  hydrated: HydratedMirrorState | HydratedTopRoomsState,
  activeRoom: number,
  sanitizeState: (state: OpenSecondState) => OpenSecondState,
  sanitizeMessages: (messages: readonly ChatMsg[]) => ChatMsg[],
): ProjectedMirrorColdStart | null {
  const projected = projectOpenSecondState(hydrated, activeRoom);
  if (!projected) return null;

  const sanitized = sanitizeState(projected);
  const messages = sanitizeMessages(projected.chat ?? []);
  const pinned = projected.pinned ?? [];
  const spaces = hydrated.spaces.length > 0 ? hydrated.spaces.map((s) => s.data) : undefined;

  let roomMessagesByRoom: Record<number, ChatMsg[]> | undefined;
  let roomHasEarlierByRoom: Record<number, boolean> | undefined;

  if ("roomMessagesByRoom" in hydrated && hydrated.roomMessagesByRoom) {
    const msgsMap: Record<number, ChatMsg[]> = {};
    for (const [roomKey, rawMsgs] of Object.entries(hydrated.roomMessagesByRoom)) {
      const rid = Number(roomKey);
      if (!Number.isFinite(rid) || !Array.isArray(rawMsgs)) continue;
      const cleaned = sanitizeMessages(rawMsgs);
      if (cleaned.length > 0) msgsMap[rid] = cleaned;
    }
    roomMessagesByRoom = msgsMap;
  }

  if ("roomHasEarlierByRoom" in hydrated && hydrated.roomHasEarlierByRoom) {
    const earlierMap: Record<number, boolean> = {};
    for (const [roomKey, flag] of Object.entries(hydrated.roomHasEarlierByRoom)) {
      const rid = Number(roomKey);
      if (Number.isFinite(rid) && typeof flag === "boolean") earlierMap[rid] = flag;
    }
    roomHasEarlierByRoom = earlierMap;
  }

  return {
    source: "mirror",
    workspace: { activeRoom, state: sanitized },
    room: messages.length > 0 || pinned.length > 0 ? { roomId: activeRoom, messages, ...(pinned.length > 0 ? { pinned } : {}) } : null,
    ...(spaces ? { spaces } : {}),
    hasEarlier: projected.earlier,
    ...(roomMessagesByRoom ? { roomMessagesByRoom } : {}),
    ...(roomHasEarlierByRoom ? { roomHasEarlierByRoom } : {}),
    syncMeta: hydrated.syncMeta ? { lastSeq: hydrated.syncMeta.lastSeq, etag: hydrated.syncMeta.etag } : null,
  };
}

/** Lazy cold-start hydration: bulk top-N mirror first, falling back to single-room mirror then one-time legacy migration. */
export async function hydrateColdStartImpl(
  bridge: OpenSecondBridge,
  serverUrl: string,
  activeRoom: number,
  key: string,
  canMigrate: () => boolean,
  sanitizeState: (state: OpenSecondState) => OpenSecondState,
  sanitizeMessages: (messages: readonly ChatMsg[]) => ChatMsg[],
  reconcile: (cached: readonly ChatMsg[], live: readonly ChatMsg[]) => ChatMsg[],
): Promise<ProjectedMirrorColdStart> {
  const top = await bridge.mirror
    ?.hydrateTopRooms?.(serverUrl, activeRoom, {
      maxRooms: TOP_HYDRATE_ROOMS,
      messagesPerRoom: TOP_HYDRATE_MESSAGES_PER_ROOM,
      activeMessageLimit: KEPT_CACHED_MESSAGES,
    })
    .catch(() => null);
  const mirror = top ?? (await bridge.mirror?.hydrateColdState?.(serverUrl, activeRoom, KEPT_CACHED_MESSAGES).catch(() => null));
  if (mirror) {
    const projected = projectMirrorColdStart(mirror, activeRoom, sanitizeState, sanitizeMessages);
    if (projected) return projected;
  }

  const legacy = await hydrateWorkspaceFromCacheImpl(bridge, serverUrl, activeRoom, sanitizeState, sanitizeMessages);
  if ((legacy.workspace || legacy.room) && canMigrate()) {
    const ws = legacy.workspace;
    const rm = legacy.room;
    if (ws) {
      if (rm && rm.roomId === ws.activeRoom) {
        bridge.mirror
          .ingestLegacyState(
            key,
            ws.activeRoom,
            sanitizeState({
              ...ws.state,
              chat: reconcile(ws.state.chat ?? [], rm.messages),
              ...(rm.pinned ? { pinned: rm.pinned } : {}),
            }),
          )
          .catch(() => undefined);
      } else {
        bridge.mirror.ingestLegacyState(key, ws.activeRoom, ws.state).catch(() => undefined);
        if (rm && rm.messages.length > 0) bridge.mirror.upsertRoomMessages(key, rm.roomId, rm.messages).catch(() => undefined);
      }
    } else if (rm && rm.messages.length > 0) {
      bridge.mirror.upsertRoomMessages(key, rm.roomId, rm.messages).catch(() => undefined);
    }
  }
  return { ...legacy, source: legacy.workspace || legacy.room ? "legacy" : "none" };
}

/** Lazy room cache read: SQLite mirror first, migrating legacy JSON once on miss. */
export async function readRoomFromMirrorOrCacheImpl(
  bridge: OpenSecondBridge,
  serverUrl: string,
  roomId: number,
  key: string,
  canMigrate: () => boolean,
  sanitizeMessages: (messages: readonly ChatMsg[]) => ChatMsg[],
): Promise<{
  source: "mirror" | "legacy" | "none";
  messages: ChatMsg[];
  pinned?: PinnedMessage[];
  hasEarlier?: boolean;
}> {
  const [msgs, room] = await Promise.all([
    bridge.mirror?.listRoomMessages?.(serverUrl, roomId, KEPT_CACHED_MESSAGES).catch(() => [] as ChatMsg[]) ??
      Promise.resolve([] as ChatMsg[]),
    bridge.mirror?.getRoom?.(serverUrl, roomId).catch(() => null) ?? Promise.resolve(null),
  ]);
  if (Array.isArray(msgs) && msgs.length > 0) {
    return { source: "mirror", messages: sanitizeMessages(msgs), ...(room ? { hasEarlier: room.hasEarlier } : {}) };
  }
  const legacy = await bridge.cache.readRoom(serverUrl, roomId).catch(() => null);
  const raw = legacy?.messages;
  if (isChatMsgList(raw) && raw.length > 0) {
    const messages = sanitizeMessages(raw);
    if (messages.length > 0 && canMigrate()) {
      bridge.mirror.upsertRoomMessages(key, roomId, messages).catch(() => undefined);
    }
    return { source: "legacy", messages, ...(Array.isArray(legacy?.pinned) ? { pinned: legacy.pinned as PinnedMessage[] } : {}) };
  }
  return { source: "none", messages: [] };
}
