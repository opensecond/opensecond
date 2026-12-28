// License: PolyForm-Noncommercial-1.0.0

import type {
  AddGroupMembersRequest,
  BranchTaskReply,
  BranchTaskRequest,
  ChatFile,
  ChatPage,
  DropNodeLinkReply,
  GroupInfoResponse,
  GroupMemberMutationResponse,
  MentionCandidatesResponse,
  MessageTrace,
  NewChannel,
  NewExternalConnection,
  NewThreadGuest,
  NodeCard,
  NodeCardResponse,
  NodeLinksResponse,
  PinMessageReply,
  ProposalReply,
  Reply,
  RoomUpdateRequest,
  RoomUpdateResponse,
  RosterChange,
  ScopeView,
  SetNodeCardRequest,
  SetNodeLinkReply,
  SetNodeLinkRequest,
  TalkRequest,
  TalkResult,
  ThreadSteerReply,
  ThreadSteerRequest,
  UpdateGroupMemberRequest,
} from "@opensecond/api-types";
import type { OpenSecondHttp, RequestOptions } from "../http";
import { LITE_TOKEN_HEADER } from "../wire";

/** Structural HTTP surface required by the chat, room, message, and scope client helpers. */
export type ChatHttp = Pick<OpenSecondHttp, "get" | "post" | "put" | "patch" | "delete">;

/** Pagination cursor accepted by `GET /api/history`. */
export type ChatHistoryPageParam = { before: number } | { after: number };

/** Action supported when settling an assistant-proposed task in a room. */
export type ProposalAction = "start" | "dismiss";

/** Normalized attachment shape sent back to server message endpoints. */
export type SendChatFile = Required<Pick<ChatFile, "name" | "url" | "kind" | "path">> & Pick<ChatFile, "width" | "height" | "thumbhash">;

/** Optional configuration for `createChatClient`. */
export interface ChatClientOptions {
  /** Synchronous peek of the account's Ember Lite token sent on `POST /api/talk`. */
  liteToken?: () => string | null;
}

/** Route for fetching paginated room message history (`GET /api/history`). */
export const CHAT_HISTORY_PATH = "/api/history";

/** Route for posting a message to a room (`POST /api/talk`). */
export const CHAT_TALK_PATH = "/api/talk";

/** Route for marking a room's messages as seen (`POST /api/seen`). */
export const CHAT_SEEN_PATH = "/api/seen";

/** Route for creating a public or private Channel (`POST /api/channels`). */
export const CHANNELS_PATH = "/api/channels";

/** Timeout used for chat history, send, branch, proposal, and steering requests. */
export const CHAT_REQUEST_TIMEOUT_MS = 30_000;

/** Normalizes a `ChatFile` for send endpoints, preserving valid image dimensions and ThumbHash metadata. */
export function fileForSend(file: ChatFile): SendChatFile {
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

/** Path helper for `POST` / `DELETE /api/messages/{id}/pin`. */
export function messagePinPath(messageId: number): string {
  return `/api/messages/${encodeURIComponent(String(messageId))}/pin`;
}

/** Path helper for `GET /api/messages/{id}/trace`. */
export function messageTracePath(messageId: number): string {
  return `/api/messages/${encodeURIComponent(String(messageId))}/trace`;
}

/** Path helper for `POST /api/messages/{id}/branch`. */
export function messageBranchPath(messageId: number): string {
  return `/api/messages/${encodeURIComponent(String(messageId))}/branch`;
}

/** Path helper for `PATCH` / `DELETE /api/rooms/{id}`. */
export function roomPath(room: number): string {
  return `/api/rooms/${encodeURIComponent(String(room))}`;
}

/** Path helper for `GET /api/rooms/{id}/info`. */
export function roomInfoPath(room: number): string {
  return `${roomPath(room)}/info`;
}

/** Path helper for `POST /api/rooms/{id}/members`. */
export function roomMembersPath(room: number): string {
  return `${roomPath(room)}/members`;
}

/** Path helper for `PATCH` / `DELETE /api/rooms/{id}/members/{agent_id}`. */
export function roomMemberPath(room: number, agentId: string): string {
  return `${roomMembersPath(room)}/${encodeURIComponent(agentId)}`;
}

/** Path helper for `GET /api/rooms/{id}/mention-candidates`. */
export function roomMentionCandidatesPath(room: number): string {
  return `${roomPath(room)}/mention-candidates`;
}

/** Path helper for `POST /api/rooms/{id}/proposals/{proposal_id}/{action}`. */
export function roomProposalPath(roomId: number, proposalId: number, action: ProposalAction): string {
  return `${roomPath(roomId)}/proposals/${encodeURIComponent(String(proposalId))}/${action}`;
}

/** Path helper for `POST /api/rooms/{id}/steer`. */
export function roomSteerPath(roomId: number): string {
  return `${roomPath(roomId)}/steer`;
}

/** Path helper for `GET` / `PUT /api/rooms/{id}/card`. */
export function roomCardPath(room: number): string {
  return `${roomPath(room)}/card`;
}

/** Path helper for `GET` / `POST /api/rooms/{id}/links`. */
export function roomLinksPath(room: number): string {
  return `${roomPath(room)}/links`;
}

/** Path helper for `DELETE /api/rooms/{id}/links/{link_id}`. */
export function roomLinkPath(room: number, linkId: number): string {
  return `${roomLinksPath(room)}/${encodeURIComponent(String(linkId))}`;
}

/** Path helper for `GET /api/rooms/{id}/scope`. */
export function roomScopePath(room: number): string {
  return `${roomPath(room)}/scope`;
}

/** Path helper for `PUT /api/rooms/{id}/agents`. */
export function roomAgentsPath(room: number): string {
  return `${roomPath(room)}/agents`;
}

/** Path helper for `PUT /api/rooms/{id}/roster`. */
export function roomRosterPath(room: number): string {
  return `${roomPath(room)}/roster`;
}

/** Path helper for `POST /api/rooms/{id}/guests`. */
export function roomGuestsPath(room: number): string {
  return `${roomPath(room)}/guests`;
}

/** Path helper for `PUT` / `DELETE /api/rooms/{id}/star`. */
export function roomStarPath(room: number): string {
  return `${roomPath(room)}/star`;
}

/** Path helper for `POST /api/rooms/{id}/external`. */
export function roomExternalPath(room: number): string {
  return `${roomPath(room)}/external`;
}

/** Path helper for `POST /api/rooms/{id}/session/reset`. */
export function roomSessionResetPath(room: number): string {
  return `${roomPath(room)}/session/reset`;
}

/** Path helper for `DELETE /api/external/{id}`. */
export function externalConnectionPath(id: number): string {
  return `/api/external/${encodeURIComponent(String(id))}`;
}

function readLiteToken(options?: ChatClientOptions): string | null {
  if (!options?.liteToken) return null;
  try {
    return options.liteToken();
  } catch {
    return null;
  }
}

/** Creates a typed client facade bound to `http` covering chat, room, message, group, node, and scope endpoints. */
export function createChatClient(http: ChatHttp, options?: ChatClientOptions) {
  return {
    /** GET /api/history: fetches a page of room messages before or after a cursor id. */
    history: (room: number, page: ChatHistoryPageParam, signal?: AbortSignal): Promise<ChatPage> =>
      http.get<ChatPage>(
        CHAT_HISTORY_PATH,
        { room, ...page },
        signal ? { signal, timeoutMs: CHAT_REQUEST_TIMEOUT_MS } : { timeoutMs: CHAT_REQUEST_TIMEOUT_MS },
      ),
    /** POST /api/talk: sends a message (and normalized uploaded files) to a room. */
    talk: (request: TalkRequest, signal?: AbortSignal): Promise<TalkResult> => {
      const token = readLiteToken(options);
      const reqOptions: Omit<RequestOptions, "json"> = {
        timeoutMs: CHAT_REQUEST_TIMEOUT_MS,
        ...(signal ? { signal } : {}),
        ...(token ? { headers: { [LITE_TOKEN_HEADER]: token } } : {}),
      };
      return http.post<TalkResult>(CHAT_TALK_PATH, { ...request, files: (request.files ?? []).map(fileForSend) }, reqOptions);
    },
    /** POST /api/seen: marks the room's messages as seen. */
    seen: (room: number): Promise<Reply> => http.post<Reply>(CHAT_SEEN_PATH, { room }),
    /** POST /api/messages/{id}/pin: pins a non-event message in its room. */
    pinMessage: (messageId: number): Promise<PinMessageReply> => http.post<PinMessageReply>(messagePinPath(messageId), {}),
    /** DELETE /api/messages/{id}/pin: unpins a message from its room. */
    unpinMessage: (messageId: number): Promise<PinMessageReply> => http.delete<PinMessageReply>(messagePinPath(messageId)),
    /** GET /api/messages/{id}/trace: reads the full tool/step trace of assistant message `id`. */
    messageTrace: (messageId: number, signal?: AbortSignal): Promise<MessageTrace> =>
      http.get<MessageTrace>(messageTracePath(messageId), undefined, signal ? { signal } : undefined),
    /** POST /api/messages/{id}/branch: branches a room message into a task and its anchored thread. */
    branchMessage: (messageId: number, request: BranchTaskRequest): Promise<BranchTaskReply> =>
      http.post<BranchTaskReply>(messageBranchPath(messageId), request, { timeoutMs: CHAT_REQUEST_TIMEOUT_MS }),
    /** POST /api/rooms/{id}/proposals/{proposal_id}/start or /dismiss: answers a task the assistant proposed. */
    settleProposal: (roomId: number, proposalId: number, action: ProposalAction): Promise<ProposalReply> =>
      http.post<ProposalReply>(roomProposalPath(roomId, proposalId, action), {}, { timeoutMs: CHAT_REQUEST_TIMEOUT_MS }),
    /** POST /api/rooms/{id}/steer: sends a steering message from a task thread's composer. */
    steerThread: (roomId: number, request: ThreadSteerRequest): Promise<ThreadSteerReply> =>
      http.post<ThreadSteerReply>(
        roomSteerPath(roomId),
        { ...request, files: (request.files ?? []).map(fileForSend) },
        { timeoutMs: CHAT_REQUEST_TIMEOUT_MS },
      ),
    /** PATCH /api/rooms/{id}: updates a room's metadata including editable `groupBrief` and `leadAgentId`. */
    patchRoom: (room: number, patch: RoomUpdateRequest): Promise<RoomUpdateResponse> =>
      http.patch<RoomUpdateResponse>(roomPath(room), patch),
    /** DELETE /api/rooms/{id}: permanently deletes a channel and its bounded child task threads. */
    deleteRoom: (room: number): Promise<Reply> => http.delete<Reply>(roomPath(room)),
    /** GET /api/rooms/{id}/info: complete Group Info payload for a channel. */
    getGroupInfo: (room: number, signal?: AbortSignal): Promise<GroupInfoResponse> =>
      http.get<GroupInfoResponse>(roomInfoPath(room), undefined, signal ? { signal } : undefined),
    /** POST /api/rooms/{id}/members: adds one or more same-Space or cross-Space Guest agents to a group channel. */
    addGroupMembers: (room: number, request: AddGroupMembersRequest): Promise<GroupMemberMutationResponse> =>
      http.post<GroupMemberMutationResponse>(roomMembersPath(room), request),
    /** PATCH /api/rooms/{id}/members/{agent_id}: updates a group member's mode, Lead flag, or history sharing. */
    updateGroupMember: (room: number, agentId: string, request: UpdateGroupMemberRequest): Promise<GroupMemberMutationResponse> =>
      http.patch<GroupMemberMutationResponse>(roomMemberPath(room, agentId), request),
    /** DELETE /api/rooms/{id}/members/{agent_id}: removes an agent member from a group channel. */
    removeGroupMember: (room: number, agentId: string): Promise<GroupMemberMutationResponse> =>
      http.delete<GroupMemberMutationResponse>(roomMemberPath(room, agentId)),
    /** GET /api/rooms/{id}/mention-candidates: grouped `@mention` candidates for a group channel. */
    getMentionCandidates: (room: number, q?: string, signal?: AbortSignal): Promise<MentionCandidatesResponse> => {
      const trimmed = q?.trim();
      return http.get<MentionCandidatesResponse>(
        roomMentionCandidatesPath(room),
        trimmed ? { q: trimmed } : undefined,
        signal ? { signal } : undefined,
      );
    },
    /** GET /api/rooms/{id}/card: distilled node card for a room or task thread. */
    roomCard: (room: number, signal?: AbortSignal): Promise<NodeCardResponse> =>
      http.get<NodeCardResponse>(roomCardPath(room), undefined, signal ? { signal } : undefined),
    /** PUT /api/rooms/{id}/card: saves or replaces a room's distilled node card. */
    setRoomCard: (room: number, request: SetNodeCardRequest): Promise<NodeCard> => http.put<NodeCard>(roomCardPath(room), request),
    /** GET /api/rooms/{id}/links: sideways links touching a room or task thread. */
    roomLinks: (room: number, signal?: AbortSignal): Promise<NodeLinksResponse> =>
      http.get<NodeLinksResponse>(roomLinksPath(room), undefined, signal ? { signal } : undefined),
    /** POST /api/rooms/{id}/links: creates or updates a sideways link from a room. */
    setRoomLink: (room: number, request: SetNodeLinkRequest): Promise<SetNodeLinkReply> =>
      http.post<SetNodeLinkReply>(roomLinksPath(room), request),
    /** DELETE /api/rooms/{id}/links/{link_id}: removes a sideways link touching a room. */
    dropRoomLink: (room: number, linkId: number): Promise<DropNodeLinkReply> => http.delete<DropNodeLinkReply>(roomLinkPath(room, linkId)),
    /** POST /api/channels: creates a public or private Channel with its first Agents. */
    createChannel: (request: NewChannel): Promise<ScopeView> => http.post<ScopeView>(CHANNELS_PATH, request),
    /** GET /api/rooms/{id}/scope: reads a room as a Scope. */
    roomScope: (room: number, signal?: AbortSignal): Promise<ScopeView> =>
      http.get<ScopeView>(roomScopePath(room), undefined, signal ? { signal } : undefined),
    /** PUT /api/rooms/{id}/agents: replaces a Scope's roster of Agents and their modes. */
    setRoomAgents: (room: number, change: RosterChange): Promise<ScopeView> => http.put<ScopeView>(roomAgentsPath(room), change),
    /** PUT /api/rooms/{id}/roster: replaces a Scope's roster with strict Space and principal isolation. */
    setRoomRoster: (room: number, change: RosterChange): Promise<ScopeView> => http.put<ScopeView>(roomRosterPath(room), change),
    /** POST /api/rooms/{id}/guests: invites an Agent into a bounded Thread or Task as a `thread_guest`. */
    inviteRoomGuest: (room: number, request: NewThreadGuest): Promise<ScopeView> => http.post<ScopeView>(roomGuestsPath(room), request),
    /** PUT / DELETE /api/rooms/{id}/star: stars or unstars a Scope. */
    starRoom: (room: number, starred: boolean): Promise<ScopeView> =>
      starred ? http.put<ScopeView>(roomStarPath(room), {}) : http.delete<ScopeView>(roomStarPath(room)),
    /** POST /api/rooms/{id}/external: adds an external connection to a Scope. */
    addExternalConnection: (room: number, request: NewExternalConnection): Promise<ScopeView> =>
      http.post<ScopeView>(roomExternalPath(room), request),
    /** DELETE /api/external/{id}: removes an external connection. */
    removeExternalConnection: (id: number): Promise<Reply> => http.delete<Reply>(externalConnectionPath(id)),
    /** POST /api/rooms/{id}/session/reset: clears a room's kept session and context window. */
    resetRoomSession: async (room: number): Promise<void> => {
      await http.post<unknown>(roomSessionResetPath(room), {});
    },
  };
}

export type ChatClient = ReturnType<typeof createChatClient>;
