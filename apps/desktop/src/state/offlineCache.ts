import type { ChatMsg, OpenSecondState, PinnedMessage, SpaceView } from "@/api/types.ts";
import { getDesktopBridge } from "@/platform/bridge.ts";
import type { SnapshotRoomData, SnapshotWorkspaceData } from "@/shared/ipc.ts";

export const KEPT_CACHED_MESSAGES = 200;
const WRITE_DEBOUNCE_MS = 250;

const pendingWorkspaceTimers = new Map<string, ReturnType<typeof setTimeout>>();
const pendingRoomTimers = new Map<string, ReturnType<typeof setTimeout>>();
const serverGeneration = new Map<string, number>();

function normalizeCacheServerUrl(serverUrl: string): string {
  return serverUrl.trim().replace(/\/+$/, "");
}

function getServerGen(serverKey: string): number {
  return serverGeneration.get(serverKey) ?? 0;
}

/** Keeps positive-id server messages capped to the newest 200 entries. */
export function sanitizeMessagesForCache(messages: readonly ChatMsg[]): ChatMsg[] {
  const real = messages.filter((m) => typeof m.id === "number" && m.id > 0);
  if (real.length <= KEPT_CACHED_MESSAGES) return [...real];
  return real.slice(-KEPT_CACHED_MESSAGES);
}

/** Strips ephemeral/sensitive fields (`live`, `busy`, `auth`, `queued`) before caching workspace state on disk. */
export function sanitizeStateForCache(state: OpenSecondState): OpenSecondState {
  return {
    ...state,
    busy: false,
    live: null,
    auth: null,
    queued: [],
    chat: sanitizeMessagesForCache(state.chat ?? []),
  };
}

/** Merges hydrated cached messages with live server messages (live wins on matching IDs), ordered oldest-first. */
export function reconcileHydratedRoomMessages(cached: readonly ChatMsg[], live: readonly ChatMsg[]): ChatMsg[] {
  const byId = new Map<number, ChatMsg>();
  for (const m of cached) byId.set(m.id, m);
  for (const m of live) byId.set(m.id, m);
  return [...byId.values()].sort((a, b) => a.id - b.id);
}

function isSnapshotState(raw: unknown): raw is OpenSecondState {
  if (!raw || typeof raw !== "object") return false;
  const obj = raw as Partial<OpenSecondState>;
  return typeof obj.room === "number" && Array.isArray(obj.chat);
}

function isChatMessageArray(raw: unknown): raw is ChatMsg[] {
  return Array.isArray(raw) && raw.every((item) => item && typeof item === "object" && typeof (item as { id?: unknown }).id === "number");
}

function isPinnedArray(raw: unknown): raw is PinnedMessage[] {
  return Array.isArray(raw);
}

export interface HydratedWorkspaceResult {
  workspace: { activeRoom: number; state: OpenSecondState } | null;
  room: { roomId: number; messages: ChatMsg[]; pinned?: PinnedMessage[] } | null;
}

export interface HydratedColdStartResult extends HydratedWorkspaceResult {
  source: "mirror" | "legacy" | "none";
  spaces?: SpaceView[];
  hasEarlier?: boolean;
}

export interface CachedRoomResult {
  source: "mirror" | "legacy" | "none";
  messages: ChatMsg[];
  pinned?: PinnedMessage[];
  hasEarlier?: boolean;
}

/** Reads cold-start workspace and active-room state from the SQLite mirror first, falling back to legacy JSON snapshots. */
export async function hydrateWorkspaceFromMirrorOrCache(serverUrl: string, activeRoom: number): Promise<HydratedColdStartResult> {
  const bridge = getDesktopBridge();
  const mirrorHydrated = await bridge.mirror?.hydrateColdState?.(serverUrl, activeRoom, KEPT_CACHED_MESSAGES).catch(() => null);
  if (mirrorHydrated) {
    const { projectOpenSecondState } = await import("@opensecond/client-sync/mappers");
    const projected = projectOpenSecondState(mirrorHydrated, activeRoom);
    if (projected) {
      const sanitized = sanitizeStateForCache(projected);
      const messages = sanitizeMessagesForCache(projected.chat ?? []);
      const pinned = projected.pinned ?? [];
      const spaces = mirrorHydrated.spaces.length > 0 ? mirrorHydrated.spaces.map((s) => s.data) : undefined;
      return {
        source: "mirror",
        workspace: { activeRoom, state: sanitized },
        room: messages.length > 0 || pinned.length > 0 ? { roomId: activeRoom, messages, ...(pinned.length > 0 ? { pinned } : {}) } : null,
        ...(spaces ? { spaces } : {}),
        hasEarlier: projected.earlier,
      };
    }
  }
  const legacy = await hydrateWorkspaceFromCache(serverUrl, activeRoom);
  return {
    ...legacy,
    source: legacy.workspace || legacy.room ? "legacy" : "none",
  };
}

/** Reads cached room messages from the SQLite mirror first, falling back to legacy JSON cache only when mirror is empty. */
export async function readRoomFromMirrorOrCache(serverUrl: string, roomId: number): Promise<CachedRoomResult> {
  const bridge = getDesktopBridge();
  const [mirrorMsgs, mirrorRoom] = await Promise.all([
    bridge.mirror?.listRoomMessages?.(serverUrl, roomId, KEPT_CACHED_MESSAGES).catch(() => [] as ChatMsg[]) ??
      Promise.resolve([] as ChatMsg[]),
    bridge.mirror?.getRoom?.(serverUrl, roomId).catch(() => null) ?? Promise.resolve(null),
  ]);
  if (Array.isArray(mirrorMsgs) && mirrorMsgs.length > 0) {
    return {
      source: "mirror",
      messages: sanitizeMessagesForCache(mirrorMsgs),
      ...(mirrorRoom ? { hasEarlier: mirrorRoom.hasEarlier } : {}),
    };
  }
  const cachedRoom = await bridge.cache.readRoom(serverUrl, roomId).catch(() => null);
  if (cachedRoom && isChatMessageArray(cachedRoom.messages) && cachedRoom.messages.length > 0) {
    return {
      source: "legacy",
      messages: sanitizeMessagesForCache(cachedRoom.messages),
      ...(isPinnedArray(cachedRoom.pinned) ? { pinned: cachedRoom.pinned } : {}),
    };
  }
  return { source: "none", messages: [] };
}

/** Reads per-hut workspace and active-room snapshots before the initial `/api/state` network response returns. */
export async function hydrateWorkspaceFromCache(serverUrl: string, activeRoom: number): Promise<HydratedWorkspaceResult> {
  const bridge = getDesktopBridge();
  const [wsRaw, roomRaw] = await Promise.all([
    bridge.cache.readWorkspace(serverUrl).catch(() => null),
    bridge.cache.readRoom(serverUrl, activeRoom).catch(() => null),
  ]);

  let workspace: HydratedWorkspaceResult["workspace"] = null;
  if (wsRaw && isSnapshotState(wsRaw.state)) {
    workspace = {
      activeRoom: wsRaw.activeRoom,
      state: sanitizeStateForCache(wsRaw.state),
    };
  }

  let room: HydratedWorkspaceResult["room"] = null;
  if (roomRaw && isChatMessageArray(roomRaw.messages)) {
    room = {
      roomId: roomRaw.roomId,
      messages: sanitizeMessagesForCache(roomRaw.messages),
      ...(isPinnedArray(roomRaw.pinned) ? { pinned: roomRaw.pinned } : {}),
    };
  }

  return { workspace, room };
}

/** Schedules an owner-only sanitized workspace snapshot write, cancellable on sign-out or hut switch. */
export function persistWorkspaceSnapshot(serverUrl: string, activeRoom: number, state: OpenSecondState): void {
  const key = normalizeCacheServerUrl(serverUrl);
  if (!key) return;

  const existing = pendingWorkspaceTimers.get(key);
  if (existing !== undefined) clearTimeout(existing);

  const gen = getServerGen(key);
  const sanitized = sanitizeStateForCache(state);
  const timer = setTimeout(() => {
    pendingWorkspaceTimers.delete(key);
    if (getServerGen(key) !== gen) return;
    const payload: SnapshotWorkspaceData = {
      serverUrl: key,
      activeRoom,
      savedAt: new Date().toISOString(),
      state: sanitized,
    };
    getDesktopBridge()
      .cache.writeWorkspace(payload)
      .catch(() => undefined);
  }, WRITE_DEBOUNCE_MS);
  pendingWorkspaceTimers.set(key, timer);
}

/** Schedules an owner-only sanitized room message snapshot write, cancellable on sign-out or hut switch. */
export function persistRoomSnapshot(
  serverUrl: string,
  roomId: number,
  messages: readonly ChatMsg[],
  pinned?: readonly PinnedMessage[],
): void {
  const serverKey = normalizeCacheServerUrl(serverUrl);
  if (!serverKey) return;
  const roomKey = `${serverKey}::${roomId}`;

  const existing = pendingRoomTimers.get(roomKey);
  if (existing !== undefined) clearTimeout(existing);

  const gen = getServerGen(serverKey);
  const payload: SnapshotRoomData = {
    serverUrl: serverKey,
    roomId,
    savedAt: new Date().toISOString(),
    messages: sanitizeMessagesForCache(messages),
    ...(pinned ? { pinned: [...pinned] } : {}),
  };

  const timer = setTimeout(() => {
    pendingRoomTimers.delete(roomKey);
    if (getServerGen(serverKey) !== gen) return;
    getDesktopBridge()
      .cache.writeRoom(payload)
      .catch(() => undefined);
  }, WRITE_DEBOUNCE_MS);
  pendingRoomTimers.set(roomKey, timer);
}

/** Cancels pending writes and clears all cached snapshots for a single hut server. */
export async function clearServerOfflineCache(serverUrl: string): Promise<void> {
  const key = normalizeCacheServerUrl(serverUrl);
  if (!key) return;

  serverGeneration.set(key, getServerGen(key) + 1);
  const wsTimer = pendingWorkspaceTimers.get(key);
  if (wsTimer !== undefined) {
    clearTimeout(wsTimer);
    pendingWorkspaceTimers.delete(key);
  }
  for (const [roomKey, timer] of pendingRoomTimers.entries()) {
    if (roomKey.startsWith(`${key}::`)) {
      clearTimeout(timer);
      pendingRoomTimers.delete(roomKey);
    }
  }
  const bridge = getDesktopBridge();
  await Promise.all([bridge.cache.clearServer(key).catch(() => undefined), bridge.mirror?.clearServer?.(key).catch(() => undefined)]);
}

/** Cancels all pending snapshot writes and clears the entire offline cache. */
export async function clearAllOfflineCache(): Promise<void> {
  for (const key of Array.from(pendingWorkspaceTimers.keys())) {
    serverGeneration.set(key, getServerGen(key) + 1);
  }
  for (const timer of pendingWorkspaceTimers.values()) clearTimeout(timer);
  pendingWorkspaceTimers.clear();
  for (const [roomKey, timer] of pendingRoomTimers.entries()) {
    const serverKey = roomKey.split("::")[0];
    if (serverKey) serverGeneration.set(serverKey, getServerGen(serverKey) + 1);
    clearTimeout(timer);
  }
  pendingRoomTimers.clear();
  const bridge = getDesktopBridge();
  await Promise.all([bridge.cache.clearAll().catch(() => undefined), bridge.mirror?.clearAll?.().catch(() => undefined)]);
}
