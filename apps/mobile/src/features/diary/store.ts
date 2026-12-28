/**
 * The diary and the quick note on this phone: your notes by day, kept in its storage with the changes the server hasn't
 * taken yet, so a note is saved at once and works offline. As the desktop app does it: changes are sent one by one, each
 * by its uid, when the server can be reached (at once after a save, then every 30 s while some wait); then the diary is
 * read again as the server has it. Opening the diary or a quick note reads it too.
 *
 * A server on older code, without the diary, answers 404: nothing is lost, the notes wait on this phone and the diary says
 * the server's next update brings it.
 */

import { createJSONStorage, persist, type StateStorage } from "zustand/middleware";
import { createStore } from "zustand/vanilla";
import { ApiError, type Note, type NoteSave, type NoteSaved, type NotesPage } from "@/api";
import {
  emptyDiaryBook,
  hasUnsent,
  markDiaryNoteRefused,
  markDiaryNoteSent,
  notSaved,
  saveDiaryNote,
  setDraft,
  takeDiaryNotes,
  toSend,
  type DiaryBook,
} from "@opensecond/ext-diary/model";

/** How long to wait before sending again what the server couldn't take. */
export const RETRY_MS = 30_000;

/** What became of a note sent to the server. */
export type Outcome =
  /** It took it, keeping this copy (null for a deletion). */
  | { kind: "taken"; note: Note | null }
  /** It refused it for good (it never will take that note), saying why. */
  | { kind: "refused"; why: string }
  /** It couldn't be asked, or may take it later: it is tried again. `older`: a server without the diary. */
  | { kind: "later"; older: boolean };

/** Whether `error` says the server has no diary: a 404 from a server on older code. */
export const isOlderServer = (error: unknown): boolean => error instanceof ApiError && error.status === 404;

/**
 * What a failed send means for the note. A timeout and too many requests are worth trying again, and so is a sign-in
 * that lapsed; a 404 is a server without the diary yet; any other 4xx (and an `ok: false` answer) is a refusal for good.
 */
export function outcomeOf(error: unknown): Outcome {
  if (!(error instanceof ApiError)) return { kind: "later", older: false };
  const { status } = error;
  if (status === 404) return { kind: "later", older: true };
  const refusal = (status >= 400 && status < 500 && status !== 401 && status !== 408 && status !== 429) || (status >= 200 && status < 300);
  return refusal ? { kind: "refused", why: error.message || `HTTP ${status}` } : { kind: "later", older: false };
}

export interface DiaryDeps {
  notes: { list: (signal?: AbortSignal) => Promise<NotesPage>; save: (note: NoteSave) => Promise<NoteSaved> };
  storage: StateStorage;
  /** A new note's uid: a random UUID. */
  newId: () => string;
  now?: () => Date;
  retryMs?: number;
  /** Timers, the test's own in the tests. */
  setTimer?: (run: () => void, ms: number) => unknown;
  clearTimer?: (handle: unknown) => void;
  /** Optional mirror hook invoked whenever an unsent diary note is added or updated in the local outbox. */
  onOutboxUpsert?: (note: Note) => void;
  /** Optional mirror hook invoked whenever a diary note leaves the local outbox (sent or permanently refused). */
  onOutboxRemove?: (uid: string) => void;
}

export interface DiaryState {
  book: DiaryBook;
  /** Why the server refused the last note it refused, until that note is saved again or the problem is put away. */
  problem: string | null;
  /** The server answered 404: it is on older code, without the diary. */
  older: boolean;
  /**
   * Saves a quick note (`editing` null) or the changes to one (empty text deletes it): on this phone at once, then to the
   * server. Whether anything changed.
   */
  save: (text: string, editing?: string | null) => boolean;
  /** Deletes your note `uid`. */
  remove: (uid: string) => void;
  /** Keeps what the quick note had when it closed unsaved, for the next one ("" once saved). */
  keepDraft: (draft: string) => void;
  dismissProblem: () => void;
  /** Sends what waits, then reads the diary again; answers the server's page, or throws why it couldn't be read. */
  sync: () => Promise<NotesPage>;
  /** Sends what waits and reads the diary again, nobody waiting on it. */
  kick: () => void;
  /** Forgets the server's copy (signed out): your own unsent notes and the draft stay on this phone. */
  forgetServer: () => void;
}

export type DiaryStore = ReturnType<typeof createDiaryStore>;

export function createDiaryStore(deps: DiaryDeps) {
  const now = deps.now ?? (() => new Date());
  const retryMs = deps.retryMs ?? RETRY_MS;
  const setTimer = deps.setTimer ?? ((run: () => void, ms: number) => setTimeout(run, ms));
  const clearTimer = deps.clearTimer ?? ((handle: unknown) => clearTimeout(handle as ReturnType<typeof setTimeout>));
  let running: Promise<NotesPage> | null = null;
  let again = false;
  let timer: unknown = null;

  return createStore<DiaryState>()(
    persist(
      (set, get) => {
        const mirrorOutboxDiff = (prevOutbox: Record<string, Note>, nextOutbox: Record<string, Note>) => {
          if ((!deps.onOutboxUpsert && !deps.onOutboxRemove) || prevOutbox === nextOutbox) return;
          for (const [uid, note] of Object.entries(nextOutbox)) {
            if (prevOutbox[uid] !== note) {
              deps.onOutboxUpsert?.(note);
            }
          }
          for (const uid of Object.keys(prevOutbox)) {
            if (!(uid in nextOutbox)) {
              deps.onOutboxRemove?.(uid);
            }
          }
        };

        const change = (next: DiaryBook | null): boolean => {
          if (next === null) return false;
          const prevOutbox = get().book.outbox;
          set({ book: next });
          mirrorOutboxDiff(prevOutbox, next.outbox);
          return true;
        };

        /** One pass: the changes one by one (the rest wait once the server is out of reach), then the diary read. */
        const pass = async (): Promise<NotesPage> => {
          for (const send of toSend(get().book)) {
            let outcome: Outcome;
            let failure: unknown = null;
            try {
              const saved = await deps.notes.save(send);
              outcome = { kind: "taken", note: saved.note ?? null };
            } catch (cause) {
              failure = cause;
              outcome = outcomeOf(cause);
            }
            if (outcome.kind === "later") {
              if (outcome.older) set({ older: true });
              // Out of reach, or a server without the diary: reading it would fail too.
              if (outcome.older || (failure instanceof ApiError && failure.unreachable)) throw failure;
              break;
            }
            if (outcome.kind === "taken") change(markDiaryNoteSent(get().book, send, outcome.note));
            else if (change(markDiaryNoteRefused(get().book, send, outcome.why))) set({ problem: notSaved(outcome.why) });
          }
          try {
            const page = await deps.notes.list();
            change(takeDiaryNotes(get().book, page.notes));
            set({ older: false });
            return page;
          } catch (cause) {
            if (isOlderServer(cause)) set({ older: true });
            throw cause;
          }
        };

        const schedule = () => {
          if (timer !== null) clearTimer(timer);
          timer = hasUnsent(get().book) ? setTimer(() => ((timer = null), get().kick()), retryMs) : null;
        };

        return {
          book: emptyDiaryBook,
          problem: null,
          older: false,
          save: (text, editing = null) => {
            if (!change(saveDiaryNote(get().book, text, editing, { uid: deps.newId(), now: now() }))) return false;
            set({ problem: null });
            get().kick();
            return true;
          },
          remove: (uid) => void get().save("", uid),
          keepDraft: (draft) => void change(setDraft(get().book, draft)),
          dismissProblem: () => set({ problem: null }),
          sync: () => {
            if (running) {
              // A change made while a pass runs goes in another pass right after it.
              again = true;
              return running;
            }
            const run = async (): Promise<NotesPage> => {
              try {
                let page: NotesPage;
                do {
                  again = false;
                  page = await pass();
                } while (again);
                return page;
              } finally {
                running = null;
                schedule();
              }
            };
            running = run();
            return running;
          },
          kick: () =>
            void get()
              .sync()
              .catch(() => undefined),
          forgetServer: () => {
            const { book } = get();
            set({ book: { ...book, notes: [] }, problem: null, older: false });
          },
        };
      },
      {
        name: "opensecond.diary",
        version: 1,
        storage: createJSONStorage(() => deps.storage),
        partialize: ({ book }) => ({ book }),
        // A save from before a field was kept fills it with its default.
        merge: (kept, current) => ({
          ...current,
          book: { ...emptyDiaryBook, ...(kept as { book?: Partial<DiaryBook> } | undefined)?.book },
        }),
        onRehydrateStorage: () => (state, error) => {
          if (error || !state || !deps.onOutboxUpsert) return;
          for (const note of Object.values(state.book.outbox)) {
            deps.onOutboxUpsert(note);
          }
        },
      },
    ),
  );
}
