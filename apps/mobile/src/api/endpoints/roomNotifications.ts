import { createRoomNotificationsClient } from "@opensecond/client-api/endpoints/roomNotifications";
import type { OpenSecondHttp } from "../http";

export function roomNotificationEndpoints(http: OpenSecondHttp) {
  const client = createRoomNotificationsClient(http);
  return {
    /** `GET /api/rooms/{id}/notifications`: reads per-room notification preferences and current effective mode. */
    getRoomNotifications: client.get,
    /** `PATCH /api/rooms/{id}/notifications`: updates per-room notification preferences and broadcasts an SSE update. */
    patchRoomNotifications: client.patch,
  };
}
