// License: PolyForm-Noncommercial-1.0.0

import type { RoomNotificationPage, RoomNotificationPatch } from "@opensecond/api-types";
import type { OpenSecondHttp } from "../http";

/** Structural HTTP surface required by the per-room notification preferences client helpers. */
export type RoomNotificationsHttp = Pick<OpenSecondHttp, "get" | "patch">;

/** Path helper for `GET` / `PATCH /api/rooms/{id}/notifications`. */
export function roomNotificationsPath(room: number): string {
  return `/api/rooms/${encodeURIComponent(String(room))}/notifications`;
}

/** Creates a typed client facade bound to `http` covering per-room notification preference endpoints. */
export function createRoomNotificationsClient(http: RoomNotificationsHttp) {
  return {
    /** GET /api/rooms/{id}/notifications: reads per-room notification preferences and effective mode. */
    get: (room: number, signal?: AbortSignal): Promise<RoomNotificationPage> =>
      http.get<RoomNotificationPage>(roomNotificationsPath(room), undefined, signal ? { signal } : undefined),
    /** PATCH /api/rooms/{id}/notifications: updates per-room notification preferences and broadcasts an SSE update. */
    patch: (room: number, patch: RoomNotificationPatch): Promise<RoomNotificationPage> =>
      http.patch<RoomNotificationPage>(roomNotificationsPath(room), patch),
  };
}

export type RoomNotificationsClient = ReturnType<typeof createRoomNotificationsClient>;
