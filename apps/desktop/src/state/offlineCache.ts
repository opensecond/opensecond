import type { ChatMsg, OpenSecondState, PinnedMessage, SpaceView } from "@/api/types.ts";
import { getDesktopBridge, isElectronMirrorBridge } from "@/platform/bridge.ts";
import type { OpenSecondBridge } from "@/shared/ipc.ts";

export const KEPT_CACHED_MESSAGES = 200;
const WRITE_DEBOUNCE_MS = 250;

const wsTimers = new Map<string, ReturnType<typeof setTimeout>>();
const rmTimers = new Map<string, ReturnType<typeof setTimeout>>();
const serverGen = new Map<string, number>();

const normUrl = (url: string) => url.trim().replace(/\/+$/, "");
const getGen = (key: string) => serverGen.get(key) ?? 0;

/** True when backed by the Electron SQLite mirror bridge rather than the browser fallback. */
export function hasMirrorPersistence(bridge: OpenSecondBridge = getDesktopBridge()): boolean {
  return isElectronMirrorBridge(bridge);
}

/** Keeps positive-id server messages capped to the newest 200 entries. */
export function sanitizeMessagesForCache(messages: readonly ChatMsg[]): ChatMsg[] {
  const real = messages.filter((m) => typeof m.id === "number" && m.id > 0);
  return real.length <= KEPT_CACHED_MESSAGES ? real : real.slice(-KEPT_CACHED_MESSAGES);
}

/** Strips ephemeral/sensitive fields (`live`, `busy`, `auth`, `queued`) before caching workspace state on disk. */
export function sanitizeStateForCache(state: OpenSecondState): OpenSecondState {
  return { ...state, busy: false, live: null, auth: null, queued: [], chat: sanitizeMessagesForCache(state.chat ?? []) };
}

/** Merges hydrated cached messages with live server messages (live wins on matching IDs), keeping real IDs ascending before negative optimistic IDs. */
export function reconcileHydratedRoomMessages(cached: readonly ChatMsg[], live: readonly ChatMsg[]): ChatMsg[] {
  const byId = new Map<number, ChatMsg>();
  for (const m of cached) byId.set(m.id, m);
  for (const m of live) byId.set(m.id, m);
  return [...byId.values()].sort((a, b) => {
    const aPos = a.id > 0;
    const bPos = b.id > 0;
    if (aPos !== bPos) return aPos ? -1 : 1;
    return aPos ? a.id - b.id : b.id - a.id;
  });
}

export interface HydratedWorkspaceResult {
  workspace: { activeRoom: number; state: OpenSecondState } | null;
  room: { roomId: number; messages: ChatMsg[]; pinned?: PinnedMessage[] } | null;
}

export interface HydratedColdStartResult extends HydratedWorkspaceResult {
  source: "mirror" | "legacy" | "none";
  spaces?: SpaceView[];
  hasEarlier?: boolean;
  roomMessagesByRoom?: Record<number, ChatMsg[]>;
  roomHasEarlierByRoom?: Record<number, boolean>;
  syncMeta?: { lastSeq: number; etag: string | null } | null;
}

export interface CachedRoomResult {
  source: "mirror" | "legacy" | "none";
  messages: ChatMsg[];
  pinned?: PinnedMessage[];
  hasEarlier?: boolean;
}

/** Reads cold-start workspace and top-N room state from the SQLite mirror first, migrating legacy JSON once on miss. */
export async function hydrateWorkspaceFromMirrorOrCache(serverUrl: string, activeRoom: number): Promise<HydratedColdStartResult> {
  const key = normUrl(serverUrl);
  const gen = getGen(key);
  const bridge = getDesktopBridge();
  const { hydrateColdStartImpl } = await import("./mirrorHydration.ts");
  return hydrateColdStartImpl(
    bridge,
    serverUrl,
    activeRoom,
    key,
    () => Boolean(key) && getGen(key) === gen && hasMirrorPersistence(bridge),
    sanitizeStateForCache,
    sanitizeMessagesForCache,
    reconcileHydratedRoomMessages,
  );
}

/** Reads cached room messages from the SQLite mirror first, migrating legacy JSON once on miss. */
export async function readRoomFromMirrorOrCache(serverUrl: string, roomId: number): Promise<CachedRoomResult> {
  const key = normUrl(serverUrl);
  const gen = getGen(key);
  const bridge = getDesktopBridge();
  const { readRoomFromMirrorOrCacheImpl } = await import("./mirrorHydration.ts");
  return readRoomFromMirrorOrCacheImpl(
    bridge,
    serverUrl,
    roomId,
    key,
    () => Boolean(key) && getGen(key) === gen && hasMirrorPersistence(bridge),
    sanitizeMessagesForCache,
  );
}

/** Reads per-hut workspace and active-room snapshots before the initial `/api/state` network response returns. */
export async function hydrateWorkspaceFromCache(serverUrl: string, activeRoom: number): Promise<HydratedWorkspaceResult> {
  const { hydrateWorkspaceFromCacheImpl } = await import("./mirrorHydration.ts");
  return hydrateWorkspaceFromCacheImpl(getDesktopBridge(), serverUrl, activeRoom, sanitizeStateForCache, sanitizeMessagesForCache);
}

function scheduleWrite(timers: Map<string, ReturnType<typeof setTimeout>>, tKey: string, sKey: string, run: () => void): void {
  clearTimeout(timers.get(tKey));
  const gen = getGen(sKey);
  timers.set(
    tKey,
    setTimeout(() => {
      timers.delete(tKey);
      if (getGen(sKey) === gen) run();
    }, WRITE_DEBOUNCE_MS),
  );
}

/** Schedules an owner-only sanitized workspace write (SQLite mirror in Electron, JSON snapshot in browser fallback). */
export function persistWorkspaceSnapshot(serverUrl: string, activeRoom: number, state: OpenSecondState): void {
  const key = normUrl(serverUrl);
  if (!key) return;
  const sanitized = sanitizeStateForCache(state);
  scheduleWrite(wsTimers, key, key, () => {
    const bridge = getDesktopBridge();
    if (hasMirrorPersistence(bridge)) {
      bridge.mirror.ingestLegacyState(key, activeRoom, sanitized).catch(() => undefined);
    } else {
      bridge.cache
        .writeWorkspace({ serverUrl: key, activeRoom, savedAt: new Date().toISOString(), state: sanitized })
        .catch(() => undefined);
    }
  });
}

/** Schedules an owner-only sanitized room message write (SQLite mirror in Electron, JSON snapshot in browser fallback). */
export function persistRoomSnapshot(
  serverUrl: string,
  roomId: number,
  messages: readonly ChatMsg[],
  pinned?: readonly PinnedMessage[],
): void {
  const sKey = normUrl(serverUrl);
  if (!sKey) return;
  const clean = sanitizeMessagesForCache(messages);
  scheduleWrite(rmTimers, `${sKey}::${roomId}`, sKey, () => {
    const bridge = getDesktopBridge();
    if (hasMirrorPersistence(bridge)) {
      bridge.mirror.upsertRoomMessages(sKey, roomId, clean).catch(() => undefined);
    } else {
      bridge.cache
        .writeRoom({
          serverUrl: sKey,
          roomId,
          savedAt: new Date().toISOString(),
          messages: clean,
          ...(pinned ? { pinned: [...pinned] } : {}),
        })
        .catch(() => undefined);
    }
  });
}

function clearTimers(timers: Map<string, ReturnType<typeof setTimeout>>, prefix?: string): void {
  for (const [k, timer] of timers.entries()) {
    if (prefix && !k.startsWith(prefix)) continue;
    const sKey = prefix ? prefix.replace(/::$/, "") : k.split("::")[0];
    if (sKey) serverGen.set(sKey, getGen(sKey) + 1);
    clearTimeout(timer);
    timers.delete(k);
  }
}

/** Cancels pending writes and clears all cached snapshots for a single hut server. */
export async function clearServerOfflineCache(serverUrl: string): Promise<void> {
  const key = normUrl(serverUrl);
  if (!key) return;
  serverGen.set(key, getGen(key) + 1);
  clearTimeout(wsTimers.get(key));
  wsTimers.delete(key);
  clearTimers(rmTimers, `${key}::`);
  const bridge = getDesktopBridge();
  await Promise.all([
    bridge.cache.clearServer(key).catch(() => undefined),
    bridge.mirror?.clearServer?.(key).catch(() => undefined),
    bridge.mediaCache?.clearServer?.(key).catch(() => undefined),
  ]);
}

/** Cancels all pending snapshot writes and clears the entire offline cache. */
export async function clearAllOfflineCache(): Promise<void> {
  clearTimers(wsTimers);
  clearTimers(rmTimers);
  const bridge = getDesktopBridge();
  await Promise.all([
    bridge.cache.clearAll().catch(() => undefined),
    bridge.mirror?.clearAll?.().catch(() => undefined),
    bridge.mediaCache?.clearAll?.().catch(() => undefined),
  ]);
}
