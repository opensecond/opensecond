// License: PolyForm-Noncommercial-1.0.0

import type { NoteSave, NoteSaved, NotesPage } from "@opensecond/api-types";
import type { OpenSecondHttp } from "../http";

/** Structural HTTP surface required by the quick notes client helpers. */
export type NotesHttp = Pick<OpenSecondHttp, "get" | "post">;

/** Route for listing or saving quick notes (`GET` / `POST /api/notes`). */
export const NOTES_PATH = "/api/notes";

/** Creates a typed client facade bound to `http` covering quick notes endpoints. */
export function createNotesClient(http: NotesHttp) {
  return {
    /** GET /api/notes: reads every note, newest first, including daily entries. */
    list: (signal?: AbortSignal): Promise<NotesPage> => http.get<NotesPage>(NOTES_PATH, undefined, signal ? { signal } : undefined),
    /** POST /api/notes: idempotently saves a note by `uid`; empty `text` deletes it. */
    save: (note: NoteSave): Promise<NoteSaved> => http.post<NoteSaved>(NOTES_PATH, note),
  };
}

export type NotesClient = ReturnType<typeof createNotesClient>;
