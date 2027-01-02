import { createChatClient, fileForSend } from "@opensecond/client-api/endpoints/chat";
import { adaptClientHttpToTasksHttp, settleProposal, type RoomProposalAction } from "@opensecond/ext-tasks/api";
import type { OpenSecondHttp } from "../http";
import type { Reply } from "../types";

export { fileForSend };

export function chatEndpoints(http: OpenSecondHttp, liteToken?: () => string | null) {
  const client = createChatClient(http, liteToken ? { liteToken } : undefined);
  const tasksHttp = adaptClientHttpToTasksHttp(http);
  return {
    /** The 60 messages before `before`, or the newest 60 after `after` (0: the newest page). */
    history: client.history,
    /** The whole file objects go back: the server only accepts files from its uploads folder. */
    talk: client.talk,
    /** POST /api/messages/{id}/branch: branch a room message into a task and its anchored thread. */
    branchMessage: client.branchMessage,
    /** POST /api/rooms/{id}/proposals/{proposalId}/start or /dismiss: answer a task the assistant proposed. */
    settleProposal: (roomId: number, proposalId: number, action: RoomProposalAction) =>
      settleProposal(tasksHttp, roomId, proposalId, action),
    /** POST /api/rooms/{id}/steer: send a steering message from a task thread's composer. */
    steerThread: client.steerThread,
    seen: client.seen,
    /** Starts or stops recording a call on the desktop app's machine; the transcript comes to `room`. */
    recordCall(action: "start" | "stop", room: number): Promise<Reply> {
      return http.post<Reply>("/api/calls/record", { action, room }, { timeoutMs: 40_000 });
    },
    /** GET /api/messages/{id}/trace: the full tool/step trace of assistant message `id`. */
    messageTrace: client.messageTrace,
    /** GET /api/rooms/{id}/card: distilled node card for a room or task thread. */
    roomCard: client.roomCard,
    /** PUT /api/rooms/{id}/card: save or replace a room's distilled node card. */
    setRoomCard: client.setRoomCard,
    /** GET /api/rooms/{id}/links: sideways links touching a room or task thread. */
    roomLinks: client.roomLinks,
    /** POST /api/rooms/{id}/links: create or update a sideways link from a room. */
    setRoomLink: client.setRoomLink,
    /** DELETE /api/rooms/{id}/links/{linkId}: remove a sideways link touching a room. */
    dropRoomLink: client.dropRoomLink,
    /** POST /api/messages/{id}/pin: pin a non-event message in its room. */
    pinMessage: client.pinMessage,
    /** DELETE /api/messages/{id}/pin: unpin a message from its room. */
    unpinMessage: client.unpinMessage,
  };
}
