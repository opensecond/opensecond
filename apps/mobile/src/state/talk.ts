import { createStore } from "zustand/vanilla";
import type { ChatFile, ChatMsg, ChatQuote, OpenSecondApi } from "@/api";
import { ApiError, isUnsupportedThreadRoute } from "@/api";
import { MAX_REPLY_QUOTES, quotesToWire } from "@/features/chat/quoteSelection";

/** Your message on its way, until the room's chat has it, with the line under it. */
export interface Pending {
  text: string;
  files: ChatFile[];
  reply: ChatQuote | null;
  quotes: ChatQuote[];
  /** The newest message held when you sent it: only a newer one of yours can be its copy. */
  after: number;
  /** Under the bubble: null while OpenSecond takes it, else what happened. */
  note: string | null;
  /** Not sent: a tap sends it again. */
  failed: boolean;
  /** Sent from a Task's or Thread's Scope (kept with a retry). */
  isThread?: boolean;
}

export interface Draft {
  text: string;
  files: ChatFile[];
  reply?: ChatQuote | null;
  quotes?: readonly ChatQuote[];
  /** True when sending from a Task's or Thread's Scope; it goes the same way as a Channel's (`/api/talk`). */
  isThread?: boolean;
}

export interface TalkState {
  pending: Record<number, Pending | undefined>;
  send: (room: number, draft: Draft) => Promise<void>;
  retry: (room: number) => Promise<void>;
  /** The stop button: what you sent in the room is no longer waited on. */
  forget: (room: number) => void;
}

export interface TalkDeps {
  api: OpenSecondApi;
  /** The room's chat as held now. */
  chat: (room: number) => readonly ChatMsg[];
  /** The send is done: the state is fetched again, so the answer and the end of the pending line come together. */
  onSent: (room: number) => void;
  /** Optional check returning true when the device has no internet connection. */
  isDeviceOffline?: () => boolean;
  /** A send can vanish without an error: after this long without its copy, you're told and can send it again. */
  lostMs?: number;
}

export const lostNote = "Not sent: OpenSecond never got it · tap to send again";

/** The room's chat has your message: from then on its own copy shows. */
export function delivered(pending: Pending, chat: readonly ChatMsg[]): boolean {
  return chat.some((m) => m.mine && m.id > pending.after && m.text === pending.text);
}

export function createTalkStore({ api, chat, onSent, isDeviceOffline = () => false, lostMs = 45_000 }: TalkDeps) {
  const store = createStore<TalkState>()((set, get) => {
    const update = (room: number, sent: Pending, change: Partial<Pending> | null) =>
      set((s) =>
        s.pending[room] !== sent ? s : { pending: { ...s.pending, [room]: change === null ? undefined : { ...sent, ...change } } },
      );

    return {
      pending: {},

      async send(room, draft) {
        const text = draft.text.trim();
        if (text === "" && draft.files.length === 0) return;
        const quotes = (draft.quotes && draft.quotes.length > 0 ? [...draft.quotes] : draft.reply ? [draft.reply] : []).slice(
          0,
          MAX_REPLY_QUOTES,
        );
        const sent: Pending = {
          text,
          files: draft.files,
          reply: quotes[0] ?? null,
          quotes,
          after: chat(room).at(-1)?.id ?? 0,
          note: null,
          failed: false,
          isThread: draft.isThread,
        };
        set((s) => ({ pending: { ...s.pending, [room]: sent } }));
        // Never resent by itself: a copy that did arrive late would reach OpenSecond twice.
        setTimeout(() => {
          const now = get().pending[room];
          if (now === sent && !delivered(sent, chat(room))) update(room, sent, { note: lostNote, failed: true });
        }, lostMs);
        try {
          const quoteWire = quotesToWire(sent.quotes);
          // A Task's or Thread's Scope goes through `/api/threads/{id}/messages` so the server routes
          // room turn vs active worker vs runner session seamlessly; falls back to `/api/talk` on older servers.
          let started = false;
          if (draft.isThread && typeof api.threads?.sendMessage === "function") {
            try {
              const threadReply = await api.threads.sendMessage(room, { text, files: sent.files, ...quoteWire });
              started = Boolean(threadReply.started) && !threadReply.queued;
            } catch (cause) {
              if (!isUnsupportedThreadRoute(cause)) throw cause;
              const reply = await api.chat.talk({ text, files: sent.files, room, ...quoteWire });
              started = Boolean(reply.started) && reply.queued == null;
            }
          } else {
            const reply = await api.chat.talk({ text, files: sent.files, room, ...quoteWire });
            // Queued behind the running turn, it shows in the tray, not as a bubble, until its turn starts.
            started = Boolean(reply.started) && reply.queued == null;
          }
          if (!started) update(room, sent, null);
        } catch (cause) {
          const unreachable = !(cause instanceof ApiError) || cause.unreachable;
          if (unreachable && isDeviceOffline()) {
            update(room, sent, { note: "Waiting for internet…", failed: true });
          } else {
            const reason = cause instanceof ApiError && !cause.unreachable ? cause.message : "can't reach OpenSecond";
            update(room, sent, { note: `Not sent: ${reason}`, failed: true });
          }
        }
        onSent(room);
      },

      async retry(room) {
        const last = get().pending[room];
        if (last?.failed) {
          await get().send(room, {
            text: last.text,
            files: last.files,
            reply: last.reply,
            quotes: last.quotes,
            isThread: last.isThread,
          });
        }
      },

      forget(room) {
        if (get().pending[room]) set((s) => ({ pending: { ...s.pending, [room]: undefined } }));
      },
    };
  });
  return store;
}
