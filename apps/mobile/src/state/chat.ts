import { createStore } from "zustand/vanilla";
import type { ChatMsg, OpenSecondApi } from "@/api";

/** The server's page size for /api/history and the state's chat. */
export const pageSize = 60;

/**
 * A page of a room's chat joined to what is held: the page's copies win. What's held before the page stays only when
 * nothing can be missing between them (they overlap, or the page isn't full); after a full page with a gap, the page
 * starts over. What's held after the page stays: the server's chat only grows.
 */
export function join(held: readonly ChatMsg[], page: readonly ChatMsg[]): ChatMsg[] {
  const cleanHeld = held.filter((m) => m.id > 0);
  const cleanPage = page.filter((m) => m.id > 0);
  const first = cleanPage[0]?.id;
  const last = cleanPage[cleanPage.length - 1]?.id;
  if (first === undefined || last === undefined) return cleanHeld;
  const touches = cleanPage.length < pageSize || cleanHeld.some((m) => m.id >= first);
  return [...(touches ? cleanHeld.filter((m) => m.id < first) : []), ...cleanPage, ...cleanHeld.filter((m) => m.id > last)];
}

export interface ChatState {
  /** Each room's chat as this device holds it, oldest first. */
  chats: Record<number, ChatMsg[]>;
  /** The room's first message is held: "Show earlier" has nothing more. */
  complete: Record<number, boolean>;
  /** Joins a page (the state's chat, a history page) into the room's chat. */
  hold: (room: number, page: readonly ChatMsg[]) => void;
  /** Marks a held non-event message pinned or unpinned without reordering or dropping pages. */
  setPinned: (room: number, messageId: number, pinned: boolean) => void;
  /** Synchronizes pinned flags across all held non-event messages in a room. */
  syncPinned: (room: number, pinnedIds: ReadonlySet<number>) => void;
  /** Drops a deleted room's cached chat history. */
  forgetRoom: (room: number) => void;
  /** What a room got since the last message held (none held: its newest page). */
  catchUp: (room: number) => Promise<void>;
  /** The 60 before the oldest held; a second call while one runs waits on the same one. */
  loadEarlier: (room: number) => Promise<void>;
}

export function createChatStore(api: OpenSecondApi) {
  const loading = new Map<number, Promise<void>>();
  return createStore<ChatState>()((set, get) => ({
    chats: {},
    complete: {},

    hold(room, page) {
      const known = get().chats[room];
      const held = known ?? [];
      const next = join(held, page);
      // A room's first page is held even when empty: a room with no messages yet is open, not still opening.
      if (known !== undefined && next.length === held.length && next.every((m, i) => m === held[i])) return;
      // The page started the chat over after a gap: what's before it is unknown again.
      const oldest = held[0]?.id;
      const restarted = oldest !== undefined && !next.some((m) => m.id === oldest);
      set((s) => ({ chats: { ...s.chats, [room]: next }, complete: restarted ? { ...s.complete, [room]: false } : s.complete }));
    },

    setPinned(room, messageId, pinned) {
      set((s) => {
        const held = s.chats[room];
        if (!held) return s;
        let changed = false;
        const next = held.map((m) => {
          if (m.id === messageId && !m.event && Boolean(m.pinned) !== pinned) {
            changed = true;
            return { ...m, pinned };
          }
          return m;
        });
        return changed ? { chats: { ...s.chats, [room]: next } } : s;
      });
    },

    syncPinned(room, pinnedIds) {
      set((s) => {
        const held = s.chats[room];
        if (!held) return s;
        let changed = false;
        const next = held.map((m) => {
          const shouldPin = !m.event && pinnedIds.has(m.id);
          if (Boolean(m.pinned) !== shouldPin) {
            changed = true;
            return { ...m, pinned: shouldPin };
          }
          return m;
        });
        return changed ? { chats: { ...s.chats, [room]: next } } : s;
      });
    },

    forgetRoom(room) {
      loading.delete(room);
      set((s) => {
        if (!(room in s.chats) && !(room in s.complete)) return s;
        const chats = { ...s.chats };
        const complete = { ...s.complete };
        delete chats[room];
        delete complete[room];
        return { chats, complete };
      });
    },

    async catchUp(room) {
      const after = get().chats[room]?.at(-1)?.id ?? 0;
      const page = await api.chat.history(room, { after });
      get().hold(room, page.chat);
    },

    loadEarlier(room) {
      const running = loading.get(room);
      if (running) return running;
      const load = (async () => {
        const before = get().chats[room]?.[0]?.id;
        if (before === undefined || get().complete[room]) return;
        const page = await api.chat.history(room, { before });
        set((s) => {
          const held = s.chats[room] ?? [];
          // Only what is still older than the oldest held: the chat may have moved while the page came.
          const first = held[0]?.id ?? before;
          const older = page.chat.filter((m) => m.id < first);
          return { chats: { ...s.chats, [room]: [...older, ...held] }, complete: { ...s.complete, [room]: page.chat.length < pageSize } };
        });
      })().finally(() => loading.delete(room));
      loading.set(room, load);
      return load;
    },
  }));
}
