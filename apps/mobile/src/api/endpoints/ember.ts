import type { OpenSecondHttp } from "../http";
import type { EmberName, EmberNameReply, RoomTargetChange, RoomTargetPage } from "../types";

export function emberEndpoints(http: OpenSecondHttp) {
  return {
    /** GET /api/ember/name: what you call your ember, or "Your ember" (`custom: false`). */
    name(signal?: AbortSignal): Promise<EmberName> {
      return http.get<EmberName>("/api/ember/name", undefined, { signal });
    },
    /** POST /api/ember/name: renames it (null or blank: back to "Your ember"); a name it doesn't take is a 400. */
    rename(name: string | null): Promise<EmberNameReply> {
      return http.post<EmberNameReply>("/api/ember/name", { name });
    },
    /** GET /api/rooms/{id}/target: the room's own target, what it runs on now, the huts, and incompatible models. */
    roomTarget(room: number, signal?: AbortSignal): Promise<RoomTargetPage> {
      return http.get<RoomTargetPage>(`/api/rooms/${room}/target`, undefined, { signal });
    },
    /** POST /api/rooms/{id}/target: sets the room's target, or answers waiting turns on the server this once. */
    setRoomTarget(room: number, change: RoomTargetChange): Promise<RoomTargetPage> {
      return http.post<RoomTargetPage>(`/api/rooms/${room}/target`, change);
    },
    /** POST /api/rooms/{id}/session/reset: clears the room's kept session and context window so the next turn starts afresh. */
    async resetRoomSession(room: number): Promise<void> {
      await http.post<unknown>(`/api/rooms/${room}/session/reset`);
    },
  };
}
