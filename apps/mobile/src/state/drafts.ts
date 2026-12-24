import { createJSONStorage, persist, type StateStorage } from "zustand/middleware";
import { createStore } from "zustand/vanilla";
import type { ChatQuote } from "@/api";
import { appendChatQuote, removeChatQuote } from "@/features/chat/quoteSelection";

export interface RoomDraft {
  text: string;
  quotes: ChatQuote[];
  updatedAt: number;
}

export const DEFAULT_DRAFT_SERVER_KEY = "default";
export const DRAFTS_STORAGE_KEY = "opensecond.drafts.v1";
export const DEFAULT_DRAFT_DEBOUNCE_MS = 250;
export const EMPTY_DRAFT_QUOTES: readonly ChatQuote[] = [];
export const EMPTY_SERVER_DRAFTS: Readonly<Record<number, RoomDraft>> = {};

export function normalizeDraftServerKey(serverKey: string | null | undefined): string {
  const trimmed = serverKey?.trim();
  return trimmed && trimmed.length > 0 ? trimmed : DEFAULT_DRAFT_SERVER_KEY;
}

/** Single-line trimmed draft preview for room list rows, or null when empty. */
export function formatDraftPreview(text: string, maxLength = 120): string | null {
  const collapsed = text.replace(/\s+/g, " ").trim();
  if (collapsed.length === 0) return null;
  if (collapsed.length <= maxLength) return collapsed;
  return `${collapsed.slice(0, Math.max(1, maxLength - 1))}…`;
}

export interface DraftState {
  byServer: Record<string, Record<number, RoomDraft>>;
  setDraftText: (serverKey: string | null, roomId: number, change: string | ((prev: string) => string)) => void;
  setDraftQuotes: (serverKey: string | null, roomId: number, quotes: readonly ChatQuote[]) => void;
  addDraftQuote: (serverKey: string | null, roomId: number, quote: ChatQuote) => void;
  removeDraftQuote: (serverKey: string | null, roomId: number, index: number) => void;
  clearDraft: (serverKey: string | null, roomId: number) => void;
  clearServerDrafts: (serverKey: string | null) => void;
}

export interface DraftStoreOptions {
  debounceMs?: number;
  now?: () => number;
  timers?: Pick<typeof globalThis, "setTimeout" | "clearTimeout">;
}

function sameQuotes(a: readonly ChatQuote[], b: readonly ChatQuote[]): boolean {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i += 1) {
    const qa = a[i]!;
    const qb = b[i]!;
    if (qa.id !== qb.id || qa.text !== qb.text || Boolean(qa.quoted) !== Boolean(qb.quoted) || (qa.comment ?? "") !== (qb.comment ?? "")) {
      return false;
    }
  }
  return true;
}

function applyRoomDraftUpdate(
  state: DraftState,
  serverKey: string | null,
  roomId: number,
  nextText: string,
  nextQuotes: readonly ChatQuote[],
  updatedAt: number,
): DraftState | Partial<DraftState> {
  const scope = normalizeDraftServerKey(serverKey);
  const currentScope = state.byServer[scope];
  const prev = currentScope?.[roomId];
  const isEmpty = nextText === "" && nextQuotes.length === 0;

  if (isEmpty) {
    if (!prev) return state;
    const nextScope = { ...currentScope };
    delete nextScope[roomId];
    const nextByServer = { ...state.byServer };
    if (Object.keys(nextScope).length === 0) {
      delete nextByServer[scope];
    } else {
      nextByServer[scope] = nextScope;
    }
    return { byServer: nextByServer };
  }

  if (prev && prev.text === nextText && sameQuotes(prev.quotes, nextQuotes)) {
    return state;
  }

  return {
    byServer: {
      ...state.byServer,
      [scope]: {
        ...(currentScope ?? {}),
        [roomId]: { text: nextText, quotes: [...nextQuotes], updatedAt },
      },
    },
  };
}

function createDebouncedStorage(
  base: StateStorage,
  debounceMs: number,
  timers: Pick<typeof globalThis, "setTimeout" | "clearTimeout">,
): { storage: StateStorage; flush: () => Promise<void> } {
  const pending = new Map<string, string>();
  const handles = new Map<string, ReturnType<typeof setTimeout>>();
  let chain: Promise<void> = Promise.resolve();

  const enqueue = (work: () => Promise<unknown>): Promise<void> => {
    chain = chain
      .then(() => work())
      .then(
        () => undefined,
        () => undefined,
      );
    return chain;
  };

  const commitKey = (name: string): Promise<void> => {
    const timer = handles.get(name);
    if (timer !== undefined) {
      timers.clearTimeout(timer);
      handles.delete(name);
    }
    if (!pending.has(name)) return chain;
    const value = pending.get(name)!;
    pending.delete(name);
    return enqueue(() => Promise.resolve(base.setItem(name, value)));
  };

  const storage: StateStorage = {
    getItem: (name) => base.getItem(name),
    setItem: (name, value) => {
      pending.set(name, value);
      if (debounceMs <= 0) {
        return commitKey(name);
      }
      const existing = handles.get(name);
      if (existing !== undefined) {
        timers.clearTimeout(existing);
      }
      const handle = timers.setTimeout(() => {
        handles.delete(name);
        commitKey(name).catch(() => {});
      }, debounceMs);
      handles.set(name, handle);
      return Promise.resolve();
    },
    removeItem: (name) => {
      const timer = handles.get(name);
      if (timer !== undefined) {
        timers.clearTimeout(timer);
        handles.delete(name);
      }
      pending.delete(name);
      return enqueue(() => Promise.resolve(base.removeItem(name)));
    },
  };

  const flush = (): Promise<void> => {
    const keys = [...pending.keys()];
    for (const key of keys) {
      commitKey(key).catch(() => {});
    }
    return chain;
  };

  return { storage, flush };
}

/**
 * Persisted per-server, per-room composer drafts (typed text + attached reply quotes).
 * Uses debounced AsyncStorage writes so keystrokes stay off the JS bridge while preserving drafts across room
 * switches, navigation, and app restarts.
 */
export function createDraftStore(baseStorage: StateStorage, options: DraftStoreOptions = {}) {
  const debounceMs = options.debounceMs ?? DEFAULT_DRAFT_DEBOUNCE_MS;
  const now = options.now ?? Date.now;
  const timers = options.timers ?? globalThis;
  const debounced = createDebouncedStorage(baseStorage, debounceMs, timers);

  const store = createStore<DraftState>()(
    persist(
      (set) => ({
        byServer: {},
        setDraftText(serverKey, roomId, change) {
          set((s) => {
            const scope = normalizeDraftServerKey(serverKey);
            const prev = s.byServer[scope]?.[roomId];
            const prevText = prev?.text ?? "";
            const nextText = typeof change === "function" ? change(prevText) : change;
            return applyRoomDraftUpdate(s, serverKey, roomId, nextText, prev?.quotes ?? EMPTY_DRAFT_QUOTES, now());
          });
        },
        setDraftQuotes(serverKey, roomId, quotes) {
          set((s) => {
            const scope = normalizeDraftServerKey(serverKey);
            const prev = s.byServer[scope]?.[roomId];
            return applyRoomDraftUpdate(s, serverKey, roomId, prev?.text ?? "", quotes, now());
          });
        },
        addDraftQuote(serverKey, roomId, quote) {
          set((s) => {
            const scope = normalizeDraftServerKey(serverKey);
            const prev = s.byServer[scope]?.[roomId];
            const nextQuotes = appendChatQuote(prev?.quotes ?? EMPTY_DRAFT_QUOTES, quote);
            return applyRoomDraftUpdate(s, serverKey, roomId, prev?.text ?? "", nextQuotes, now());
          });
        },
        removeDraftQuote(serverKey, roomId, index) {
          set((s) => {
            const scope = normalizeDraftServerKey(serverKey);
            const prev = s.byServer[scope]?.[roomId];
            if (!prev) return s;
            const nextQuotes = removeChatQuote(prev.quotes, index);
            return applyRoomDraftUpdate(s, serverKey, roomId, prev.text, nextQuotes, now());
          });
        },
        clearDraft(serverKey, roomId) {
          set((s) => applyRoomDraftUpdate(s, serverKey, roomId, "", EMPTY_DRAFT_QUOTES, now()));
        },
        clearServerDrafts(serverKey) {
          set((s) => {
            const scope = normalizeDraftServerKey(serverKey);
            if (!(scope in s.byServer)) return s;
            const nextByServer = { ...s.byServer };
            delete nextByServer[scope];
            return { byServer: nextByServer };
          });
        },
      }),
      {
        name: DRAFTS_STORAGE_KEY,
        version: 1,
        storage: createJSONStorage(() => debounced.storage),
        partialize: (state) => ({ byServer: state.byServer }),
      },
    ),
  );

  return Object.assign(store, {
    flush: debounced.flush,
  });
}

export type DraftStore = ReturnType<typeof createDraftStore>;

export const selectServerDrafts =
  (serverKey: string | null) =>
  (state: DraftState): Readonly<Record<number, RoomDraft>> =>
    state.byServer[normalizeDraftServerKey(serverKey)] ?? EMPTY_SERVER_DRAFTS;

export const selectDraftText =
  (serverKey: string | null, roomId: number) =>
  (state: DraftState): string =>
    state.byServer[normalizeDraftServerKey(serverKey)]?.[roomId]?.text ?? "";

export const selectDraftQuotes =
  (serverKey: string | null, roomId: number) =>
  (state: DraftState): readonly ChatQuote[] =>
    state.byServer[normalizeDraftServerKey(serverKey)]?.[roomId]?.quotes ?? EMPTY_DRAFT_QUOTES;

export const selectDraftPreview =
  (serverKey: string | null, roomId: number, maxLength = 120) =>
  (state: DraftState): string | null =>
    formatDraftPreview(state.byServer[normalizeDraftServerKey(serverKey)]?.[roomId]?.text ?? "", maxLength);
