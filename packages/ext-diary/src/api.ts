import type { NoteSave, NoteSaved, NotesPage } from "@opensecond/api-types";
import type { HostHttpClient } from "@opensecond/client-kernel";

/** Creates a typed, zero-I/O Diary API client backed by the host-injected HTTP port. */
export function createDiaryClient(http: HostHttpClient) {
  return {
    list(signal?: AbortSignal): Promise<NotesPage> {
      return signal ? http.get<NotesPage>("/api/notes", { signal }) : http.get<NotesPage>("/api/notes");
    },
    save(note: NoteSave): Promise<NoteSaved> {
      return http.post<NoteSaved>("/api/notes", note);
    },
  };
}

/** Typed Diary API client returned by [`createDiaryClient`]. */
export type DiaryClient = ReturnType<typeof createDiaryClient>;
