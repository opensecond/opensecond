import { createStore } from "zustand/vanilla";
import type { ChatMsg, OpenSecondState, RoomRow } from "@/api";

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

/** Other cached rooms whose preview in `state.rooms` is newer than the chat held locally. */
export function staleRoomIdsFromState(
  state: Pick<OpenSecondState, "room" | "rooms">,
  heldChats: Readonly<Record<number, readonly ChatMsg[] | undefined>>,
): number[] {
  const stale: number[] = [];
  for (const row of state.rooms ?? []) {
    if (row.id === state.room) continue;
    const held = heldChats[row.id];
    if (held === undefined) continue;
    if (isRoomChatStale(row, held)) stale.push(row.id);
  }
  return stale;
}

/** Whether opening a room should trigger a network refresh (never skips genuinely uncached, behind, or stale rooms). */
export function shouldRefreshRoomOnOpen(params: {
  hasChat: boolean;
  previewAhead: boolean;
  seedStale: boolean;
  deltaSyncHealthy?: boolean;
}): boolean {
  if (params.deltaSyncHealthy && params.hasChat && !params.previewAhead) return false;
  return !params.hasChat || params.previewAhead || params.seedStale;
}

/** Extracts a positive safe room id from an app deep link such as `opensecond://chat?room=4` or `opensecond://room/4`. */
export function roomIdFromAppLink(url: string | null | undefined): number | null {
  if (!url) return null;
  const trimmed = url.trim();
  const chatMatch = /^[a-z][a-z0-9+.-]*:\/\/chat(?:\/|\?|$)/i.exec(trimmed);
  if (chatMatch) {
    const queryIndex = trimmed.indexOf("?");
    if (queryIndex < 0) return null;
    const hashIndex = trimmed.indexOf("#", queryIndex);
    const query = trimmed.slice(queryIndex + 1, hashIndex < 0 ? undefined : hashIndex);
    for (const part of query.split("&")) {
      const [rawKey, rawValue = ""] = part.split("=");
      if (rawKey === "room") {
        const value = decodeURIComponent(rawValue).trim();
        if (/^\d+$/.test(value)) {
          const parsed = Number.parseInt(value, 10);
          return Number.isSafeInteger(parsed) && parsed > 0 ? parsed : null;
        }
        return null;
      }
    }
    return null;
  }
  const roomMatch = /^[a-z][a-z0-9+.-]*:\/\/room\/(\d+)(?:[/?#]|$)/i.exec(trimmed);
  if (roomMatch?.[1]) {
    const parsed = Number.parseInt(roomMatch[1], 10);
    return Number.isSafeInteger(parsed) && parsed > 0 ? parsed : null;
  }
  return null;
}

export interface RoomSyncState {
  /** True while the app is backgrounded so live SSE streams disconnect cleanly until foreground resume. */
  ssePaused: boolean;
  /** Bumped on foreground resume from background to force active room SSE streams to reconnect immediately. */
  reconnectSeq: number;
  /** Bumped per room when a notification tap requests an immediate fresh live stream for that room. */
  roomReconnectSeq: Record<number, number>;
  /** Bumped per room when opening a room from a notification or unread row should reveal the newest message. */
  revealNewestSeq: Record<number, number>;
  /** Pending scroll-to-message request queued from pushed screens (such as Context's pinned chips). */
  jumpTargetByRoom: Record<number, { id: number; seq: number }>;
  setSsePaused: (paused: boolean) => void;
  bumpReconnectAll: () => void;
  bumpRoomReconnect: (room: number) => void;
  bumpRevealNewest: (room: number) => void;
  requestJumpToMessage: (room: number, id: number) => void;
  clearJumpToMessage: (room: number, seq: number) => void;
  reset: () => void;
}

/** Coordinates foreground SSE reconnection and notification-driven room refreshes without coupling UI and push layers. */
export function createRoomSyncStore() {
  return createStore<RoomSyncState>()((set) => ({
    ssePaused: false,
    reconnectSeq: 0,
    roomReconnectSeq: {},
    revealNewestSeq: {},
    jumpTargetByRoom: {},
    setSsePaused(paused) {
      set((s) => (s.ssePaused === paused ? s : { ssePaused: paused }));
    },
    bumpReconnectAll() {
      set((s) => ({ reconnectSeq: s.reconnectSeq + 1 }));
    },
    bumpRoomReconnect(room) {
      set((s) => ({
        roomReconnectSeq: { ...s.roomReconnectSeq, [room]: (s.roomReconnectSeq[room] ?? 0) + 1 },
      }));
    },
    bumpRevealNewest(room) {
      set((s) => ({
        revealNewestSeq: { ...s.revealNewestSeq, [room]: (s.revealNewestSeq[room] ?? 0) + 1 },
      }));
    },
    requestJumpToMessage(room, id) {
      set((s) => ({
        jumpTargetByRoom: {
          ...s.jumpTargetByRoom,
          [room]: { id, seq: (s.jumpTargetByRoom[room]?.seq ?? 0) + 1 },
        },
      }));
    },
    clearJumpToMessage(room, seq) {
      set((s) => {
        const cur = s.jumpTargetByRoom[room];
        if (!cur || cur.seq !== seq) return s;
        const next = { ...s.jumpTargetByRoom };
        delete next[room];
        return { jumpTargetByRoom: next };
      });
    },
    reset() {
      set({ ssePaused: false, reconnectSeq: 0, roomReconnectSeq: {}, revealNewestSeq: {}, jumpTargetByRoom: {} });
    },
  }));
}

export interface AppResumeHandlerDeps {
  initiallyBackgrounded?: boolean;
  onBackground: () => void;
  onResumeFromBackground: () => void;
  onActive: () => void;
}

/**
 * Distinguishes real `background -> active` transitions (where iOS suspends sockets) from brief
 * `active -> inactive -> active` overlays such as Control Center or Notification Center.
 */
export function createAppResumeHandler(deps: AppResumeHandlerDeps): (nextState: string) => void {
  let wasBackgrounded = Boolean(deps.initiallyBackgrounded);
  return (nextState) => {
    if (nextState === "background") {
      wasBackgrounded = true;
      deps.onBackground();
      return;
    }
    if (nextState !== "active") return;
    const resumed = wasBackgrounded;
    wasBackgrounded = false;
    if (resumed) deps.onResumeFromBackground();
    deps.onActive();
  };
}

export interface RefreshRoomOptions {
  revealNewest?: boolean;
  reconnectLive?: boolean;
}

export interface NotificationOpenDeps {
  refreshRoom: (room: number | undefined, options: RefreshRoomOptions) => void;
}

/** Marks the tapped notification's room stale, forces a fresh fetch/SSE reconnect, and reveals the newest message. */
export function handleNotificationOpen(
  event: { link: string | null | undefined; roomId?: number | null },
  deps: NotificationOpenDeps,
): number | null {
  const explicit = event.roomId != null && Number.isSafeInteger(event.roomId) && event.roomId > 0 ? event.roomId : null;
  const resolved = explicit ?? roomIdFromAppLink(event.link);
  deps.refreshRoom(resolved ?? undefined, { revealNewest: true, reconnectLive: true });
  return resolved;
}
