import type { ClientPerfBuffer } from "@opensecond/client-kernel/perf";
import { createStore } from "zustand/vanilla";
import type { ChatMsg, DecisionCardBlock, OpenSecondApi } from "@/api";
import { mobilePerf } from "./clientPerf";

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
  /** Optimistically marks a matching inline decision card answered, returning the prior snapshot for rollback. */
  patchDecisionBlock: (
    room: number,
    target: { messageId?: number; taskId?: number | null; threadId?: number | null },
    choice: string,
  ) => ChatMsg[] | null;
  /** Restores a room's held message array snapshot after an optimistic mutation rolls back. */
  restoreRoomMessages: (room: number, snapshot: ChatMsg[]) => void;
  /** Drops a deleted room's cached chat history. */
  forgetRoom: (room: number) => void;
  /** What a room got since the last message held (none held: its newest page). */
  catchUp: (room: number) => Promise<void>;
  /** The 60 before the oldest held; a second call while one runs waits on the same one. */
  loadEarlier: (room: number) => Promise<void>;
}

export interface CreateChatStoreOptions {
  readLocalEarlier?: (room: number, beforeId: number, limit: number) => ChatMsg[];
  onFetchedEarlier?: (room: number, messages: readonly ChatMsg[], hasEarlier: boolean) => void;
  perf?: ClientPerfBuffer;
}

export function createChatStore(api: OpenSecondApi, options?: CreateChatStoreOptions) {
  const perf = options?.perf ?? mobilePerf;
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

    patchDecisionBlock(room, target, choice) {
      const held = get().chats[room];
      if (!held) return null;
      let changed = false;
      const next = held.map((m) => {
        if (!m.blocks || m.blocks.length === 0) return m;
        let blockChanged = false;
        const nextBlocks = m.blocks.map((block) => {
          if (block.kind !== "decision") return block;
          const payload = block.payload as DecisionCardBlock | undefined;
          if (!payload) return block;
          const matchMessage = target.messageId !== undefined && m.id === target.messageId;
          const matchTask = target.taskId != null && payload.taskId === target.taskId;
          const matchThread = target.threadId != null && payload.threadId === target.threadId;
          if (!matchMessage && !matchTask && !matchThread) return block;
          blockChanged = true;
          return {
            ...block,
            payload: { ...payload, state: "answered" as const, answeredChoice: choice },
          };
        });
        if (!blockChanged) return m;
        changed = true;
        return { ...m, blocks: nextBlocks };
      });
      if (!changed) return null;
      set((s) => ({ chats: { ...s.chats, [room]: next } }));
      return held;
    },

    restoreRoomMessages(room, snapshot) {
      set((s) => ({ chats: { ...s.chats, [room]: snapshot } }));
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
      let load!: Promise<void>;
      load = (async () => {
        const before = get().chats[room]?.[0]?.id;
        if (before === undefined || get().complete[room]) return;
        if (options?.readLocalEarlier) {
          const localStart = Date.now();
          const local = options.readLocalEarlier(room, before, pageSize);
          const localOlder = local.filter((m) => m.id > 0 && m.id < before);
          if (localOlder.length > 0) {
            set((s) => {
              const held = s.chats[room] ?? [];
              const first = held[0]?.id ?? before;
              const older = localOlder.filter((m) => m.id < first);
              if (older.length === 0) return s;
              return { chats: { ...s.chats, [room]: [...older, ...held] } };
            });
            perf.recordSpan("pagination_local", Date.now() - localStart, { room, count: localOlder.length });
            return;
          }
        }
        const endNetworkSpan = perf.startSpan("pagination_network", { room });
        let page: Awaited<ReturnType<OpenSecondApi["chat"]["history"]>>;
        try {
          page = await api.chat.history(room, { before });
        } catch (err) {
          endNetworkSpan({ ok: false });
          throw err;
        }
        const hasEarlier = page.chat.length >= pageSize;
        set((s) => {
          const held = s.chats[room] ?? [];
          // Only what is still older than the oldest held: the chat may have moved while the page came.
          const first = held[0]?.id ?? before;
          const older = page.chat.filter((m) => m.id > 0 && m.id < first);
          return { chats: { ...s.chats, [room]: [...older, ...held] }, complete: { ...s.complete, [room]: !hasEarlier } };
        });
        options?.onFetchedEarlier?.(room, page.chat, hasEarlier);
        endNetworkSpan({ ok: true, count: page.chat.length, hasEarlier });
      })().finally(() => {
        if (loading.get(room) === load) loading.delete(room);
      });
      loading.set(room, load);
      return load;
    },
  }));
}
