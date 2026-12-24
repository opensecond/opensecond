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
  RoomPatchRequest,
  RoomPatchResponse,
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
} from "../types.ts";
import { ApiError } from "./errors.ts";
import type { ApiTransport } from "./transport.ts";
import { T30, T60, enc, filesFor } from "./types.ts";

export function createChatEndpoints(t: ApiTransport) {
  return {
    history(room: number, page: { before: number } | { after: number }, signal?: AbortSignal): Promise<ChatPage> {
      return t.get<ChatPage>("history", { room, ...page }, { signal, ...T30 });
    },

    postTalk(body: TalkRequest): Promise<TalkResult> {
      const liteToken = t.getLiteToken();
      return t.jsonRequest<TalkResult>("talk", {
        method: "POST",
        ...T30,
        body: JSON.stringify({ ...body, files: filesFor(body.files) }),
        ...(liteToken ? { headers: { "X-Ember-Lite-Token": liteToken } } : {}),
      });
    },

    steerThread(roomId: number, request: ThreadSteerRequest): Promise<ThreadSteerReply> {
      return t.post<ThreadSteerReply>(`rooms/${roomId}/steer`, { ...request, files: filesFor(request.files) }, T30);
    },

    branchMessage(messageId: number, request: BranchTaskRequest): Promise<BranchTaskReply> {
      return t.post<BranchTaskReply>(`messages/${messageId}/branch`, request, T30);
    },

    /** Starts (`start`) or sets aside (`dismiss`) a task the assistant proposed in a room. */
    settleProposal(roomId: number, proposalId: number, action: "start" | "dismiss"): Promise<ProposalReply> {
      return t.post<ProposalReply>(`rooms/${roomId}/proposals/${proposalId}/${action}`, {}, T30);
    },

    pinMessage(messageId: number): Promise<PinMessageReply> {
      return t.post<PinMessageReply>(`messages/${messageId}/pin`, {});
    },

    unpinMessage(messageId: number): Promise<PinMessageReply> {
      return t.del<PinMessageReply>(`messages/${messageId}/pin`);
    },

    markSeen(room: number): Promise<Reply> {
      return t.post<Reply>("seen", { room });
    },

    messageTrace(messageId: number, signal?: AbortSignal): Promise<MessageTrace> {
      return t.get<MessageTrace>(`messages/${messageId}/trace`, undefined, { signal });
    },

    roomCard(room: number): Promise<NodeCardResponse> {
      return t.get<NodeCardResponse>(`rooms/${room}/card`);
    },

    setRoomCard(room: number, request: SetNodeCardRequest): Promise<NodeCard> {
      return t.put<NodeCard>(`rooms/${room}/card`, request);
    },

    roomLinks(room: number): Promise<NodeLinksResponse> {
      return t.get<NodeLinksResponse>(`rooms/${room}/links`);
    },

    setRoomLink(room: number, request: SetNodeLinkRequest): Promise<SetNodeLinkReply> {
      return t.post<SetNodeLinkReply>(`rooms/${room}/links`, request);
    },

    dropRoomLink(room: number, linkId: number): Promise<DropNodeLinkReply> {
      return t.del<DropNodeLinkReply>(`rooms/${room}/links/${linkId}`);
    },

    // ---------------------------------------------------------------------------
    // Channels, rosters, stars and external connections (ADR 0045). A server a phase behind answers 404 here:
    // `isMissingRoute` tells the apps to say so instead of failing quietly.
    // ---------------------------------------------------------------------------

    /** Makes a `#` public or `🔒` private Channel with its first Agents and their modes. */
    createChannel(request: NewChannel): Promise<ScopeView> {
      return t.post<ScopeView>("channels", request);
    },

    /** A room as a Scope: its visibility, roster, star and external connections. */
    roomScope(room: number, signal?: AbortSignal): Promise<ScopeView> {
      return t.get<ScopeView>(`rooms/${room}/scope`, undefined, { signal });
    },

    /** Replaces a Scope's whole roster of Agents and their modes (and, with `visibility`, makes it `#` or `🔒`). */
    setRoomAgents(room: number, change: RosterChange): Promise<ScopeView> {
      return t.put<ScopeView>(`rooms/${room}/agents`, change);
    },

    /** Replaces a Scope's roster with strict Space and principal isolation (`PUT /api/rooms/{id}/roster`). */
    setRoomRoster(room: number, change: RosterChange): Promise<ScopeView> {
      return t.put<ScopeView>(`rooms/${room}/roster`, change);
    },

    /** Invites an Agent into a bounded Thread or Task as an isolated `thread_guest` (`POST /api/rooms/{id}/guests`). */
    inviteRoomGuest(room: number, request: NewThreadGuest): Promise<ScopeView> {
      return t.post<ScopeView>(`rooms/${room}/guests`, request);
    },

    /** Stars (or unstars) a Scope for the person. */
    starRoom(room: number, starred: boolean): Promise<ScopeView> {
      return starred ? t.put<ScopeView>(`rooms/${room}/star`, {}) : t.del<ScopeView>(`rooms/${room}/star`);
    },

    /** Lets someone from outside the Space into a Scope: a guest in a Thread or a Task, or a member of a Channel. */
    addExternalConnection(room: number, request: NewExternalConnection): Promise<ScopeView> {
      return t.post<ScopeView>(`rooms/${room}/external`, request);
    },

    /** Takes an external connection back. */
    removeExternalConnection(id: number): Promise<Reply> {
      return t.del<Reply>(`external/${id}`);
    },

    /** Permanently deletes a channel and its bounded child task threads (`DELETE /api/rooms/{id}`). */
    deleteRoom(room: number): Promise<Reply> {
      return t.del<Reply>(`rooms/${room}`);
    },

    /** Updates a room's metadata including editable `groupBrief` and `leadAgentId` (`PATCH /api/rooms/{id}`). */
    patchRoom(room: number, patch: RoomPatchRequest): Promise<RoomPatchResponse> {
      return t.patch<RoomPatchResponse>(`rooms/${room}`, patch);
    },

    /** Complete Group Info payload for a channel (`GET /api/rooms/{id}/info`). */
    getGroupInfo(room: number, signal?: AbortSignal): Promise<GroupInfoResponse> {
      return t.get<GroupInfoResponse>(`rooms/${room}/info`, undefined, { signal });
    },

    /** Adds one or more agents (same-Space or isolated cross-Space Guests) to a group (`POST /api/rooms/{id}/members`). */
    addGroupMembers(room: number, request: AddGroupMembersRequest): Promise<GroupMemberMutationResponse> {
      return t.post<GroupMemberMutationResponse>(`rooms/${room}/members`, request);
    },

    /** Updates a group member's canonical mode, Lead flag, and/or history sharing (`PATCH /api/rooms/{id}/members/{agent_id}`). */
    updateGroupMember(room: number, agentId: string, request: UpdateGroupMemberRequest): Promise<GroupMemberMutationResponse> {
      return t.patch<GroupMemberMutationResponse>(`rooms/${room}/members/${enc(agentId)}`, request);
    },

    /** Removes an agent member from a group channel (`DELETE /api/rooms/{id}/members/{agent_id}`). */
    removeGroupMember(room: number, agentId: string): Promise<GroupMemberMutationResponse> {
      return t.del<GroupMemberMutationResponse>(`rooms/${room}/members/${enc(agentId)}`);
    },

    /** Grouped `@mention` candidates for a group channel (`GET /api/rooms/{id}/mention-candidates`). */
    getMentionCandidates(room: number, q?: string, signal?: AbortSignal): Promise<MentionCandidatesResponse> {
      const trimmed = q?.trim();
      return t.get<MentionCandidatesResponse>(`rooms/${room}/mention-candidates`, trimmed ? { q: trimmed } : undefined, { signal });
    },

    async uploadFile(data: Blob | Uint8Array | ArrayBuffer, name: string, contentType = "application/octet-stream"): Promise<ChatFile> {
      const body = data instanceof Uint8Array ? new Uint8Array(data).buffer : data;
      const res = await t.request("/api/uploads", {
        method: "POST",
        query: { name },
        headers: {
          Accept: "application/json",
          "Content-Type": contentType,
        },
        body: body as BodyInit,
        timeoutMs: 600_000,
      });
      if (!res.ok) throw await t.readError(res);
      const reply = (await res.json()) as { ok?: boolean; file?: ChatFile };
      if (!reply.file) throw new ApiError(200, "Upload not stored");
      return reply.file;
    },

    async transcribeAudio(data: Blob | Uint8Array | ArrayBuffer, name: string, words: string[] = []): Promise<string> {
      const MAX_AUDIO_BYTES = 25 * 1024 * 1024;
      const size = data instanceof Blob ? data.size : data.byteLength;
      if (size > MAX_AUDIO_BYTES) {
        throw new Error("Voice recording exceeds the 25 MB limit.");
      }

      const lower = name.toLowerCase();
      const inferredMime = lower.endsWith(".wav")
        ? "audio/wav"
        : lower.endsWith(".mp3")
          ? "audio/mpeg"
          : lower.endsWith(".m4a")
            ? "audio/mp4"
            : lower.endsWith(".ogg")
              ? "audio/ogg"
              : "audio/webm";
      const contentType = data instanceof Blob && data.type ? data.type : inferredMime;
      const body = data instanceof Uint8Array ? new Uint8Array(data).buffer : data;
      const res = await t.request("/api/transcribe", {
        method: "POST",
        query: { name, ...(words.length > 0 ? { words: words.join(", ") } : {}) },
        headers: {
          Accept: "application/json",
          "Content-Type": contentType,
        },
        body: body as BodyInit,
        ...T60,
      });
      if (!res.ok) throw await t.readError(res);
      const reply = (await res.json()) as { text?: string };
      return reply.text ?? "";
    },

    fetchBytes(path: string, signal?: AbortSignal): Promise<ArrayBuffer> {
      return t.fetchBytes(path, signal);
    },

    fetchText(path: string, signal?: AbortSignal): Promise<string> {
      return t.fetchText(path, signal);
    },
  };
}

export type ChatEndpoints = ReturnType<typeof createChatEndpoints>;
