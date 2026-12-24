import { createJSONStorage, persist, type StateStorage } from "zustand/middleware";
import { createStore } from "zustand/vanilla";
import type { ChatFile, ChatQuote } from "@/api";
import { appendChatQuote, removeChatQuote } from "@/features/chat/quoteSelection";
import type { MirrorDb } from "@/mirror";

export interface RoomDraft {
  text: string;
  quotes: ChatQuote[];
  attachments: ChatFile[];
  updatedAt: number;
}

export const DEFAULT_DRAFT_SERVER_KEY = "default";
export const DRAFTS_STORAGE_KEY = "opensecond.drafts.v1";
export const DEFAULT_DRAFT_DEBOUNCE_MS = 150;
export const EMPTY_DRAFT_QUOTES: readonly ChatQuote[] = [];
export const EMPTY_DRAFT_ATTACHMENTS: readonly ChatFile[] = [];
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
  setDraftAttachments: (serverKey: string | null, roomId: number, attachments: readonly ChatFile[]) => void;
  addDraftAttachment: (serverKey: string | null, roomId: number, attachment: ChatFile) => void;
  removeDraftAttachment: (serverKey: string | null, roomId: number, urlOrPath: string) => void;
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

function sameAttachments(a: readonly ChatFile[], b: readonly ChatFile[]): boolean {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i += 1) {
    const fa = a[i]!;
    const fb = b[i]!;
    if (fa.url !== fb.url || fa.name !== fb.name || fa.kind !== fb.kind || (fa.path ?? "") !== (fb.path ?? "")) {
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
  nextAttachments: readonly ChatFile[],
  updatedAt: number,
): DraftState | Partial<DraftState> {
  const scope = normalizeDraftServerKey(serverKey);
  const currentScope = state.byServer[scope];
  const prev = currentScope?.[roomId];
  const isEmpty = nextText === "" && nextQuotes.length === 0 && nextAttachments.length === 0;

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

  if (
    prev &&
    prev.text === nextText &&
    sameQuotes(prev.quotes, nextQuotes) &&
    sameAttachments(prev.attachments ?? EMPTY_DRAFT_ATTACHMENTS, nextAttachments)
  ) {
    return state;
  }

  return {
    byServer: {
      ...state.byServer,
      [scope]: {
        ...(currentScope ?? {}),
        [roomId]: { text: nextText, quotes: [...nextQuotes], attachments: [...nextAttachments], updatedAt },
      },
    },
  };
}

function createDraftActions(
  set: (updater: (s: DraftState) => DraftState | Partial<DraftState>) => void,
  now: () => number,
  onRoomChange?: (scope: string, roomId: number, draft: RoomDraft | null) => void,
  onServerClear?: (scope: string) => void,
) {
  const updateRoom = (
    serverKey: string | null,
    roomId: number,
    compute: (prev: RoomDraft | undefined) => { text: string; quotes: readonly ChatQuote[]; attachments: readonly ChatFile[] },
  ) => {
    const scope = normalizeDraftServerKey(serverKey);
    const updatedAt = now();
    let changed = false;
    let nextDraft: RoomDraft | null = null;
    set((s) => {
      const prev = s.byServer[scope]?.[roomId];
      const computed = compute(prev);
      const result = applyRoomDraftUpdate(s, serverKey, roomId, computed.text, computed.quotes, computed.attachments, updatedAt);
      if (result !== s) {
        changed = true;
        nextDraft = (result as Partial<DraftState>).byServer?.[scope]?.[roomId] ?? null;
      }
      return result;
    });
    if (changed) {
      onRoomChange?.(scope, roomId, nextDraft);
    }
  };

  return {
    setDraftText(serverKey: string | null, roomId: number, change: string | ((prev: string) => string)) {
      updateRoom(serverKey, roomId, (prev) => ({
        text: typeof change === "function" ? change(prev?.text ?? "") : change,
        quotes: prev?.quotes ?? EMPTY_DRAFT_QUOTES,
        attachments: prev?.attachments ?? EMPTY_DRAFT_ATTACHMENTS,
      }));
    },
    setDraftQuotes(serverKey: string | null, roomId: number, quotes: readonly ChatQuote[]) {
      updateRoom(serverKey, roomId, (prev) => ({
        text: prev?.text ?? "",
        quotes,
        attachments: prev?.attachments ?? EMPTY_DRAFT_ATTACHMENTS,
      }));
    },
    addDraftQuote(serverKey: string | null, roomId: number, quote: ChatQuote) {
      updateRoom(serverKey, roomId, (prev) => ({
        text: prev?.text ?? "",
        quotes: appendChatQuote(prev?.quotes ?? EMPTY_DRAFT_QUOTES, quote),
        attachments: prev?.attachments ?? EMPTY_DRAFT_ATTACHMENTS,
      }));
    },
    removeDraftQuote(serverKey: string | null, roomId: number, index: number) {
      updateRoom(serverKey, roomId, (prev) => ({
        text: prev?.text ?? "",
        quotes: prev ? removeChatQuote(prev.quotes, index) : EMPTY_DRAFT_QUOTES,
        attachments: prev?.attachments ?? EMPTY_DRAFT_ATTACHMENTS,
      }));
    },
    setDraftAttachments(serverKey: string | null, roomId: number, attachments: readonly ChatFile[]) {
      updateRoom(serverKey, roomId, (prev) => ({
        text: prev?.text ?? "",
        quotes: prev?.quotes ?? EMPTY_DRAFT_QUOTES,
        attachments,
      }));
    },
    addDraftAttachment(serverKey: string | null, roomId: number, attachment: ChatFile) {
      updateRoom(serverKey, roomId, (prev) => {
        const existing = prev?.attachments ?? EMPTY_DRAFT_ATTACHMENTS;
        if (existing.some((f) => f.url === attachment.url)) {
          return { text: prev?.text ?? "", quotes: prev?.quotes ?? EMPTY_DRAFT_QUOTES, attachments: existing };
        }
        return { text: prev?.text ?? "", quotes: prev?.quotes ?? EMPTY_DRAFT_QUOTES, attachments: [...existing, attachment] };
      });
    },
    removeDraftAttachment(serverKey: string | null, roomId: number, urlOrPath: string) {
      updateRoom(serverKey, roomId, (prev) => ({
        text: prev?.text ?? "",
        quotes: prev?.quotes ?? EMPTY_DRAFT_QUOTES,
        attachments: (prev?.attachments ?? EMPTY_DRAFT_ATTACHMENTS).filter((f) => f.url !== urlOrPath && f.path !== urlOrPath),
      }));
    },
    clearDraft(serverKey: string | null, roomId: number) {
      const scope = normalizeDraftServerKey(serverKey);
      updateRoom(serverKey, roomId, () => ({
        text: "",
        quotes: EMPTY_DRAFT_QUOTES,
        attachments: EMPTY_DRAFT_ATTACHMENTS,
      }));
      // Always notify clear so any pending debounced write timer is cancelled even if already cleared in memory.
      onRoomChange?.(scope, roomId, null);
    },
    clearServerDrafts(serverKey: string | null) {
      const scope = normalizeDraftServerKey(serverKey);
      let cleared = false;
      set((s) => {
        if (!(scope in s.byServer)) return s;
        cleared = true;
        const nextByServer = { ...s.byServer };
        delete nextByServer[scope];
        return { byServer: nextByServer };
      });
      if (cleared) {
        onServerClear?.(scope);
      } else {
        onServerClear?.(scope);
      }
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
 * Persisted per-server, per-room composer drafts backed by AsyncStorage (kept for compatibility and tests).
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
        ...createDraftActions(set, now),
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

export interface SqliteDraftStoreOptions extends DraftStoreOptions {
  mirror: MirrorDb;
  legacyStorage?: StateStorage;
}

/**
 * SQLite-backed persisted per-server, per-room composer drafts (`drafts` table).
 * Debounces writes at `<= 200 ms` (150 ms default), flushes synchronously on blur/background,
 * clears atomically on send/outbox handoff, and supports one-time migration from `AsyncStorage`.
 */
export function createSqliteDraftStore(options: SqliteDraftStoreOptions) {
  const { mirror, legacyStorage, debounceMs = DEFAULT_DRAFT_DEBOUNCE_MS, now = Date.now, timers = globalThis } = options;

  const pendingWrites = new Map<string, { serverId: string; roomId: number; draft: RoomDraft | null }>();
  const pendingTimers = new Map<string, ReturnType<typeof setTimeout>>();

  const entryKey = (serverId: string, roomId: number) => `${serverId}\0${roomId}`;

  function commitEntry(key: string): void {
    const timer = pendingTimers.get(key);
    if (timer !== undefined) {
      timers.clearTimeout(timer);
      pendingTimers.delete(key);
    }
    const pending = pendingWrites.get(key);
    if (!pending) return;
    pendingWrites.delete(key);
    if (pending.draft === null) {
      mirror.deleteDraft(pending.serverId, pending.roomId);
    } else {
      mirror.upsertDraft(pending.serverId, pending.roomId, {
        text: pending.draft.text,
        quotes: pending.draft.quotes,
        attachments: pending.draft.attachments,
        updatedAt: new Date(pending.draft.updatedAt).toISOString(),
      });
    }
  }

  function scheduleWrite(serverId: string, roomId: number, draft: RoomDraft | null): void {
    const key = entryKey(serverId, roomId);
    // Clears commit immediately so a sent draft never resurrects on crash/background.
    if (draft === null || debounceMs <= 0) {
      const timer = pendingTimers.get(key);
      if (timer !== undefined) {
        timers.clearTimeout(timer);
        pendingTimers.delete(key);
      }
      pendingWrites.delete(key);
      if (draft === null) mirror.deleteDraft(serverId, roomId);
      else
        mirror.upsertDraft(serverId, roomId, {
          text: draft.text,
          quotes: draft.quotes,
          attachments: draft.attachments,
          updatedAt: new Date(draft.updatedAt).toISOString(),
        });
      return;
    }

    pendingWrites.set(key, { serverId, roomId, draft });
    const existing = pendingTimers.get(key);
    if (existing !== undefined) {
      timers.clearTimeout(existing);
    }
    const handle = timers.setTimeout(() => {
      pendingTimers.delete(key);
      commitEntry(key);
    }, debounceMs);
    pendingTimers.set(key, handle);
  }

  function flush(): Promise<void> {
    for (const key of [...pendingWrites.keys()]) {
      commitEntry(key);
    }
    return Promise.resolve();
  }

  function cancelServerPending(serverId: string): void {
    const prefix = `${serverId}\0`;
    for (const key of [...pendingWrites.keys()]) {
      if (key.startsWith(prefix)) {
        const timer = pendingTimers.get(key);
        if (timer !== undefined) {
          timers.clearTimeout(timer);
          pendingTimers.delete(key);
        }
        pendingWrites.delete(key);
      }
    }
    for (const row of mirror.listDrafts(serverId)) {
      mirror.deleteDraft(serverId, row.roomId);
    }
  }

  const store = createStore<DraftState>()((set) => ({
    byServer: {},
    ...createDraftActions(set, now, scheduleWrite, cancelServerPending),
  }));

  function hydrateServer(serverId: string): void {
    const scope = normalizeDraftServerKey(serverId);
    const rows = mirror.listDrafts(scope);
    const nextScope: Record<number, RoomDraft> = {};
    for (const row of rows) {
      const parsedTime = Date.parse(row.updatedAt);
      nextScope[row.roomId] = {
        text: row.text,
        quotes: row.quotes,
        attachments: row.attachments,
        updatedAt: Number.isFinite(parsedTime) ? parsedTime : now(),
      };
    }
    for (const entry of pendingWrites.values()) {
      if (entry.serverId !== scope) continue;
      if (entry.draft !== null) {
        nextScope[entry.roomId] = entry.draft;
      } else {
        delete nextScope[entry.roomId];
      }
    }
    store.setState((s) => {
      const nextByServer = { ...s.byServer };
      if (Object.keys(nextScope).length === 0) {
        delete nextByServer[scope];
      } else {
        nextByServer[scope] = nextScope;
      }
      return { byServer: nextByServer };
    });
  }

  async function migrateLegacyAsyncStorage(serverIdMap?: (legacyServerKey: string) => string | null): Promise<number> {
    if (!legacyStorage) return 0;
    const raw = await Promise.resolve(legacyStorage.getItem(DRAFTS_STORAGE_KEY)).catch(() => null);
    if (!raw) return 0;
    let imported = 0;
    try {
      const parsed = JSON.parse(raw) as { state?: { byServer?: Record<string, Record<string, Partial<RoomDraft>>> } };
      const byServer = parsed.state?.byServer;
      if (byServer && typeof byServer === "object") {
        const affectedServers = new Set<string>();
        for (const [legacyKey, rooms] of Object.entries(byServer)) {
          if (!rooms || typeof rooms !== "object") continue;
          const mappedServer = serverIdMap ? serverIdMap(legacyKey) : legacyKey;
          if (!mappedServer) continue;
          const targetServer = normalizeDraftServerKey(mappedServer);
          for (const [roomKey, draft] of Object.entries(rooms)) {
            const roomId = Number(roomKey);
            if (!Number.isFinite(roomId) || !draft) continue;
            const text = typeof draft.text === "string" ? draft.text : "";
            const quotes = Array.isArray(draft.quotes) ? draft.quotes : [];
            const attachments = Array.isArray(draft.attachments) ? draft.attachments : [];
            if (text === "" && quotes.length === 0 && attachments.length === 0) continue;
            const incomingMs = typeof draft.updatedAt === "number" && Number.isFinite(draft.updatedAt) ? draft.updatedAt : now();
            const existing = mirror.getDraft(targetServer, roomId);
            const existingMs = existing ? Date.parse(existing.updatedAt) : Number.NEGATIVE_INFINITY;
            if (!existing || incomingMs > existingMs) {
              mirror.upsertDraft(targetServer, roomId, {
                text,
                quotes,
                attachments,
                updatedAt: new Date(incomingMs).toISOString(),
              });
              imported += 1;
              affectedServers.add(targetServer);
            }
          }
        }
        for (const sid of affectedServers) {
          hydrateServer(sid);
        }
      }
      await Promise.resolve(legacyStorage.removeItem(DRAFTS_STORAGE_KEY)).catch(() => undefined);
    } catch {
      await Promise.resolve(legacyStorage.removeItem(DRAFTS_STORAGE_KEY)).catch(() => undefined);
    }
    return imported;
  }

  return Object.assign(store, {
    flush,
    hydrateServer,
    migrateLegacyAsyncStorage,
  });
}

export type DraftStore = ReturnType<typeof createDraftStore>;
export type SqliteDraftStore = ReturnType<typeof createSqliteDraftStore>;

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

export const selectDraftAttachments =
  (serverKey: string | null, roomId: number) =>
  (state: DraftState): readonly ChatFile[] =>
    state.byServer[normalizeDraftServerKey(serverKey)]?.[roomId]?.attachments ?? EMPTY_DRAFT_ATTACHMENTS;

export const selectDraftPreview =
  (serverKey: string | null, roomId: number, maxLength = 120) =>
  (state: DraftState): string | null =>
    formatDraftPreview(state.byServer[normalizeDraftServerKey(serverKey)]?.[roomId]?.text ?? "", maxLength);
