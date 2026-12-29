import type { ChatFile, ChatQuote } from "@opensecond/api-types";
import { MAX_REPLY_QUOTES, REPLY_QUOTE_MAX } from "@opensecond/client-api/wire";
import { createStore, type StateCreator } from "zustand/vanilla";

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

export interface DraftCoreOptions {
  now?: () => number;
  onRoomChange?: (scope: string, roomId: number, draft: RoomDraft | null) => void;
  onServerClear?: (scope: string) => void;
}

export function sameDraftQuotes(a: readonly ChatQuote[], b: readonly ChatQuote[]): boolean {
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

export function sameDraftAttachments(a: readonly ChatFile[], b: readonly ChatFile[]): boolean {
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

function normalizeQuoteExcerpt(text: string): string | null {
  const trimmed = text.trim();
  if (trimmed.length === 0) return null;
  const chars = [...trimmed];
  return chars.length <= REPLY_QUOTE_MAX ? trimmed : chars.slice(0, REPLY_QUOTE_MAX).join("");
}

function quoteKey(q: ChatQuote): string {
  const excerpt = q.quoted ? (normalizeQuoteExcerpt(q.text) ?? "") : "";
  return `${q.id}\0${q.quoted ? "1" : "0"}\0${excerpt}`;
}

/** Appends a quote unless an exact `(id, quoted, excerpt)` duplicate exists or `max` quotes are already attached. */
export function appendDraftQuote(existing: readonly ChatQuote[], next: ChatQuote, max: number = MAX_REPLY_QUOTES): ChatQuote[] {
  const normalized = next.quoted ? { ...next, text: normalizeQuoteExcerpt(next.text) ?? next.text } : next;
  const key = quoteKey(normalized);
  if (existing.some((item) => quoteKey(item) === key)) {
    return [...existing];
  }
  if (existing.length >= max) {
    return [...existing];
  }
  return [...existing, normalized];
}

/** Removes the attached quote at `index` when in bounds. */
export function removeDraftQuote(existing: readonly ChatQuote[], index: number): ChatQuote[] {
  if (index < 0 || index >= existing.length) {
    return [...existing];
  }
  return existing.filter((_, i) => i !== index);
}

/**
 * Pure reducer step for updating a room draft inside `DraftState`, pruning empty rooms and empty servers.
 */
export function applyRoomDraftUpdate(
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
    sameDraftQuotes(prev.quotes, nextQuotes) &&
    sameDraftAttachments(prev.attachments ?? EMPTY_DRAFT_ATTACHMENTS, nextAttachments)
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

/** Pure, storage-agnostic Zustand state creator for per-server, per-room composer drafts. */
export function createDraftsStateCreator(options: DraftCoreOptions = {}): StateCreator<DraftState> {
  const now = options.now ?? Date.now;
  const { onRoomChange, onServerClear } = options;

  return (set) => {
    const updateRoom = (
      serverKey: string | null,
      roomId: number,
      compute: (prev: RoomDraft | undefined) => { text: string; quotes: readonly ChatQuote[]; attachments: readonly ChatFile[] },
    ): boolean => {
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
      return changed;
    };

    return {
      byServer: {},
      setDraftText(serverKey, roomId, change) {
        updateRoom(serverKey, roomId, (prev) => ({
          text: typeof change === "function" ? change(prev?.text ?? "") : change,
          quotes: prev?.quotes ?? EMPTY_DRAFT_QUOTES,
          attachments: prev?.attachments ?? EMPTY_DRAFT_ATTACHMENTS,
        }));
      },
      setDraftQuotes(serverKey, roomId, quotes) {
        updateRoom(serverKey, roomId, (prev) => ({
          text: prev?.text ?? "",
          quotes,
          attachments: prev?.attachments ?? EMPTY_DRAFT_ATTACHMENTS,
        }));
      },
      addDraftQuote(serverKey, roomId, quote) {
        updateRoom(serverKey, roomId, (prev) => ({
          text: prev?.text ?? "",
          quotes: appendDraftQuote(prev?.quotes ?? EMPTY_DRAFT_QUOTES, quote),
          attachments: prev?.attachments ?? EMPTY_DRAFT_ATTACHMENTS,
        }));
      },
      removeDraftQuote(serverKey, roomId, index) {
        updateRoom(serverKey, roomId, (prev) => ({
          text: prev?.text ?? "",
          quotes: prev ? removeDraftQuote(prev.quotes, index) : EMPTY_DRAFT_QUOTES,
          attachments: prev?.attachments ?? EMPTY_DRAFT_ATTACHMENTS,
        }));
      },
      setDraftAttachments(serverKey, roomId, attachments) {
        updateRoom(serverKey, roomId, (prev) => ({
          text: prev?.text ?? "",
          quotes: prev?.quotes ?? EMPTY_DRAFT_QUOTES,
          attachments,
        }));
      },
      addDraftAttachment(serverKey, roomId, attachment) {
        updateRoom(serverKey, roomId, (prev) => {
          const existing = prev?.attachments ?? EMPTY_DRAFT_ATTACHMENTS;
          if (existing.some((f) => f.url === attachment.url)) {
            return { text: prev?.text ?? "", quotes: prev?.quotes ?? EMPTY_DRAFT_QUOTES, attachments: existing };
          }
          return { text: prev?.text ?? "", quotes: prev?.quotes ?? EMPTY_DRAFT_QUOTES, attachments: [...existing, attachment] };
        });
      },
      removeDraftAttachment(serverKey, roomId, urlOrPath) {
        updateRoom(serverKey, roomId, (prev) => ({
          text: prev?.text ?? "",
          quotes: prev?.quotes ?? EMPTY_DRAFT_QUOTES,
          attachments: (prev?.attachments ?? EMPTY_DRAFT_ATTACHMENTS).filter((f) => f.url !== urlOrPath && f.path !== urlOrPath),
        }));
      },
      clearDraft(serverKey, roomId) {
        const scope = normalizeDraftServerKey(serverKey);
        const changed = updateRoom(serverKey, roomId, () => ({
          text: "",
          quotes: EMPTY_DRAFT_QUOTES,
          attachments: EMPTY_DRAFT_ATTACHMENTS,
        }));
        if (!changed) {
          // Always notify clear so any pending debounced write timer is cancelled even if already cleared in memory.
          onRoomChange?.(scope, roomId, null);
        }
      },
      clearServerDrafts(serverKey) {
        const scope = normalizeDraftServerKey(serverKey);
        set((s) => {
          if (!(scope in s.byServer)) return s;
          const nextByServer = { ...s.byServer };
          delete nextByServer[scope];
          return { byServer: nextByServer };
        });
        onServerClear?.(scope);
      },
    };
  };
}

/** Creates a vanilla Zustand store wrapping `createDraftsStateCreator`. */
export function createDraftsStore(options: DraftCoreOptions = {}) {
  return createStore<DraftState>()(createDraftsStateCreator(options));
}

export type DraftsStore = ReturnType<typeof createDraftsStore>;
