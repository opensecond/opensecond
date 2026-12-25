import type { OpenSecondHttp } from "../http";
import type {
  BranchTaskReply,
  BranchTaskRequest,
  ChatFile,
  ChatPage,
  DropNodeLinkReply,
  MessageTrace,
  NodeCard,
  NodeCardResponse,
  NodeLinksResponse,
  PinMessageReply,
  ProposalReply,
  Reply,
  SetNodeCardRequest,
  SetNodeLinkReply,
  SetNodeLinkRequest,
  TalkRequest,
  TalkResult,
  ThreadSteerReply,
  ThreadSteerRequest,
} from "../types";
import { LITE_TOKEN_HEADER } from "../wire";

export function chatEndpoints(http: OpenSecondHttp, liteToken?: () => string | null) {
  return {
    /** The 60 messages before `before`, or the newest 60 after `after` (0: the newest page). */
    history(room: number, page: { before: number } | { after: number }, signal?: AbortSignal): Promise<ChatPage> {
      return http.get<ChatPage>("/api/history", { room, ...page }, signal ? { signal } : undefined);
    },
    /** The whole file objects go back: the server only accepts files from its uploads folder. */
    talk(request: TalkRequest): Promise<TalkResult> {
      let token: string | null = null;
      if (liteToken) {
        try {
          token = liteToken();
        } catch {
          token = null;
        }
      }
      const headers = token ? { [LITE_TOKEN_HEADER]: token } : undefined;
      return http.post<TalkResult>(
        "/api/talk",
        { ...request, files: (request.files ?? []).map(fileForSend) },
        { timeoutMs: 30_000, headers },
      );
    },
    /** POST /api/messages/{id}/branch: branch a room message into a task and its anchored thread. */
    branchMessage(messageId: number, request: BranchTaskRequest): Promise<BranchTaskReply> {
      return http.post<BranchTaskReply>(`/api/messages/${messageId}/branch`, request, { timeoutMs: 30_000 });
    },
    /** POST /api/rooms/{id}/proposals/{proposalId}/start or /dismiss: answer a task the assistant proposed. */
    settleProposal(roomId: number, proposalId: number, action: "start" | "dismiss"): Promise<ProposalReply> {
      return http.post<ProposalReply>(`/api/rooms/${roomId}/proposals/${proposalId}/${action}`, {}, { timeoutMs: 30_000 });
    },
    /** POST /api/rooms/{id}/steer: send a steering message from a task thread's composer. */
    steerThread(roomId: number, request: ThreadSteerRequest): Promise<ThreadSteerReply> {
      return http.post<ThreadSteerReply>(
        `/api/rooms/${roomId}/steer`,
        { ...request, files: (request.files ?? []).map(fileForSend) },
        { timeoutMs: 30_000 },
      );
    },
    seen(room: number): Promise<Reply> {
      return http.post<Reply>("/api/seen", { room });
    },
    /** Starts or stops recording a call on the desktop app's machine; the transcript comes to `room`. */
    recordCall(action: "start" | "stop", room: number): Promise<Reply> {
      return http.post<Reply>("/api/calls/record", { action, room }, { timeoutMs: 40_000 });
    },
    /** GET /api/messages/{id}/trace: the full tool/step trace of assistant message `id`. */
    messageTrace(id: number, signal?: AbortSignal): Promise<MessageTrace> {
      return http.get<MessageTrace>(`/api/messages/${id}/trace`, undefined, { signal });
    },
    /** GET /api/rooms/{id}/card: distilled node card for a room or task thread. */
    roomCard(room: number): Promise<NodeCardResponse> {
      return http.get<NodeCardResponse>(`/api/rooms/${room}/card`);
    },
    /** PUT /api/rooms/{id}/card: save or replace a room's distilled node card. */
    setRoomCard(room: number, request: SetNodeCardRequest): Promise<NodeCard> {
      return http.put<NodeCard>(`/api/rooms/${room}/card`, request);
    },
    /** GET /api/rooms/{id}/links: sideways links touching a room or task thread. */
    roomLinks(room: number): Promise<NodeLinksResponse> {
      return http.get<NodeLinksResponse>(`/api/rooms/${room}/links`);
    },
    /** POST /api/rooms/{id}/links: create or update a sideways link from a room. */
    setRoomLink(room: number, request: SetNodeLinkRequest): Promise<SetNodeLinkReply> {
      return http.post<SetNodeLinkReply>(`/api/rooms/${room}/links`, request);
    },
    /** DELETE /api/rooms/{id}/links/{linkId}: remove a sideways link touching a room. */
    dropRoomLink(room: number, linkId: number): Promise<DropNodeLinkReply> {
      return http.delete<DropNodeLinkReply>(`/api/rooms/${room}/links/${linkId}`);
    },
    /** POST /api/messages/{id}/pin: pin a non-event message in its room. */
    pinMessage(messageId: number): Promise<PinMessageReply> {
      return http.post<PinMessageReply>(`/api/messages/${messageId}/pin`, {});
    },
    /** DELETE /api/messages/{id}/pin: unpin a message from its room. */
    unpinMessage(messageId: number): Promise<PinMessageReply> {
      return http.delete<PinMessageReply>(`/api/messages/${messageId}/pin`);
    },
  };
}

/** A file as every send endpoint takes it back, preserving optional image dimensions and ThumbHash metadata. */
export function fileForSend(
  file: ChatFile,
): Required<Pick<ChatFile, "name" | "url" | "kind" | "path">> & Pick<ChatFile, "width" | "height" | "thumbhash"> {
  return {
    name: file.name,
    url: file.url,
    kind: file.kind,
    path: file.path ?? "",
    ...(typeof file.width === "number" && Number.isFinite(file.width) && file.width > 0 ? { width: file.width } : {}),
    ...(typeof file.height === "number" && Number.isFinite(file.height) && file.height > 0 ? { height: file.height } : {}),
    ...(typeof file.thumbhash === "string" && file.thumbhash.length > 0 ? { thumbhash: file.thumbhash } : {}),
  };
}
