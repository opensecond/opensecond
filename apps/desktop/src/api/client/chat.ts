import { createChatClient } from "@opensecond/client-api/endpoints/chat";
import type { RoomProposalAction } from "@opensecond/ext-tasks/api";
import type { ChatFile, ProposalReply } from "../types.ts";
import { ApiError } from "./errors.ts";
import { toOpenSecondHttp } from "./httpAdapter.ts";
import { loadTasksDomainApi } from "./tasksApiLazy.ts";
import type { ApiTransport } from "./transport.ts";
import { T60 } from "./types.ts";

export function createChatEndpoints(t: ApiTransport) {
  const chat = createChatClient(toOpenSecondHttp(t), {
    liteToken: () => t.getLiteToken(),
  });
  return {
    history: chat.history,
    postTalk: chat.talk,
    steerThread: chat.steerThread,
    branchMessage: chat.branchMessage,
    /** Starts (`start`) or sets aside (`dismiss`) a task the assistant proposed in a room. */
    async settleProposal(roomId: number, proposalId: number, action: RoomProposalAction): Promise<ProposalReply> {
      const api = await loadTasksDomainApi(t);
      return api.settleProposal(roomId, proposalId, action);
    },
    pinMessage: chat.pinMessage,
    unpinMessage: chat.unpinMessage,
    markSeen: chat.seen,
    messageTrace: chat.messageTrace,
    roomCard: chat.roomCard,
    setRoomCard: chat.setRoomCard,
    roomLinks: chat.roomLinks,
    setRoomLink: chat.setRoomLink,
    dropRoomLink: chat.dropRoomLink,

    // ---------------------------------------------------------------------------
    // Channels, rosters, stars and external connections (ADR 0045). A server a phase behind answers 404 here:
    // `isMissingRoute` tells the apps to say so instead of failing quietly.
    // ---------------------------------------------------------------------------

    /** Makes a `#` public or `🔒` private Channel with its first Agents and their modes. */
    createChannel: chat.createChannel,
    /** A room as a Scope: its visibility, roster, star and external connections. */
    roomScope: chat.roomScope,
    /** Replaces a Scope's whole roster of Agents and their modes (and, with `visibility`, makes it `#` or `🔒`). */
    setRoomAgents: chat.setRoomAgents,
    /** Replaces a Scope's roster with strict Space and principal isolation (`PUT /api/rooms/{id}/roster`). */
    setRoomRoster: chat.setRoomRoster,
    /** Invites an Agent into a bounded Thread or Task as an isolated `thread_guest` (`POST /api/rooms/{id}/guests`). */
    inviteRoomGuest: chat.inviteRoomGuest,
    /** Stars (or unstars) a Scope for the person. */
    starRoom: chat.starRoom,
    /** Lets someone from outside the Space into a Scope: a guest in a Thread or a Task, or a member of a Channel. */
    addExternalConnection: chat.addExternalConnection,
    /** Takes an external connection back. */
    removeExternalConnection: chat.removeExternalConnection,
    /** Permanently deletes a channel and its bounded child task threads (`DELETE /api/rooms/{id}`). */
    deleteRoom: chat.deleteRoom,
    /** Updates a room's metadata including editable `groupBrief` and `leadAgentId` (`PATCH /api/rooms/{id}`). */
    patchRoom: chat.patchRoom,
    /** Complete Group Info payload for a channel (`GET /api/rooms/{id}/info`). */
    getGroupInfo: chat.getGroupInfo,
    /** Adds one or more agents (same-Space or isolated cross-Space Guests) to a group (`POST /api/rooms/{id}/members`). */
    addGroupMembers: chat.addGroupMembers,
    /** Updates a group member's canonical mode, Lead flag, and/or history sharing (`PATCH /api/rooms/{id}/members/{agent_id}`). */
    updateGroupMember: chat.updateGroupMember,
    /** Removes an agent member from a group channel (`DELETE /api/rooms/{id}/members/{agent_id}`). */
    removeGroupMember: chat.removeGroupMember,
    /** Grouped `@mention` candidates for a group channel (`GET /api/rooms/{id}/mention-candidates`). */
    getMentionCandidates: chat.getMentionCandidates,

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
