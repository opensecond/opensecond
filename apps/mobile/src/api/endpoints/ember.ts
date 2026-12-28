import { createChatClient } from "@opensecond/client-api/endpoints/chat";
import { createSettingsClient } from "@opensecond/client-api/endpoints/settings";
import type { OpenSecondHttp } from "../http";

export function emberEndpoints(http: OpenSecondHttp) {
  const settings = createSettingsClient(http);
  const chat = createChatClient(http);
  return {
    /** GET /api/ember/name: what you call your ember, or "Your ember" (`custom: false`). */
    name: settings.getEmberName,
    /** POST /api/ember/name: renames it (null or blank: back to "Your ember"); a name it doesn't take is a 400. */
    rename: settings.renameEmber,
    /** GET /api/rooms/{id}/target: the room's own target, what it runs on now, the huts, and incompatible models. */
    roomTarget: settings.getRoomTarget,
    /** POST /api/rooms/{id}/target: sets the room's target, or answers waiting turns on the server this once. */
    setRoomTarget: settings.setRoomTarget,
    /** POST /api/rooms/{id}/session/reset: clears the room's kept session and context window so the next turn starts afresh. */
    resetRoomSession: chat.resetRoomSession,
  };
}
