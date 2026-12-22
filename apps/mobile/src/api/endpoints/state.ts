import { ApiError, reasonOf } from "../errors";
import type { OpenSecondHttp } from "../http";
import type { OpenSecondState } from "../types";
import { LOOKING_HEADER } from "../wire";

export interface StateRequest {
  room: number;
  /** The app is in front: the server holds this room's pushes for a few seconds. */
  looking: boolean;
  signal?: AbortSignal;
}

/**
 * GET /api/state with its ETag: an unchanged state comes back as 304 with nothing to download or parse, and the same
 * object as before is returned, so nothing re-renders. Tags are kept per room: one room's says nothing about another's.
 */
export function stateEndpoints(http: OpenSecondHttp) {
  const held = new Map<number, { etag: string; state: OpenSecondState }>();
  const latestSeq = new Map<number, number>();
  return {
    async get({ room, looking, signal }: StateRequest): Promise<OpenSecondState> {
      const seq = (latestSeq.get(room) ?? 0) + 1;
      latestSeq.set(room, seq);
      const last = held.get(room);
      const headers: Record<string, string> = {};
      if (last) headers["If-None-Match"] = last.etag;
      if (looking) headers[LOOKING_HEADER] = String(room);
      // The phone's shape: without what it reads elsewhere or words itself. An older server sends the whole state.
      const response = await http.send("/api/state", { query: { room, slim: 1 }, headers, timeoutMs: 30_000, signal });
      if (response.status === 304 && last) return last.state;
      const body = await http.readBody(response);
      if (!response.ok || body === undefined) throw new ApiError(response.status, reasonOf(body) ?? `HTTP ${response.status}`, body);
      const state = body as OpenSecondState;
      const etag = response.headers.get("ETag");
      // Ignore late responses from superseded requests so an older ETag/state never overwrites a newer one.
      if (latestSeq.get(room) === seq) {
        if (etag) held.set(room, { etag, state });
        else held.delete(room);
      }
      return state;
    },
    /** The tag of the state held for `room`, when the server gave one. */
    tagOf(room: number): string | null {
      return held.get(room)?.etag ?? null;
    },
    /** Holds a state kept from an earlier run with its tag: unchanged on the server, it needn't come again. */
    keep(room: number, etag: string, state: OpenSecondState): void {
      if (!held.has(room)) held.set(room, { etag, state });
    },
    /** Forgets the tags, so the next answer is whole (after signing in again). */
    reset(): void {
      held.clear();
      latestSeq.clear();
    },
  };
}
