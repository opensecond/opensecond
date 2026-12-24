import { ApiError } from "../errors";
import type { OpenSecondHttp } from "../http";
import type {
  AddGroupMembersRequest,
  GroupInfoResponse,
  GroupMemberMutationResponse,
  MentionCandidatesResponse,
  NewChannel,
  NewExternalConnection,
  Reply,
  RoomPatchRequest,
  RoomPatchResponse,
  RosterChange,
  ScopeView,
  UpdateGroupMemberRequest,
} from "../types";

/** What a server one version behind says to a Channel route it doesn't have yet. */
export const SCOPES_UNSUPPORTED = "This server doesn't have Channels yet. Update OpenSecond on your computer to use them.";

/** A missing route (404 with no reason of the server's own, or 405) reads as an older server, in plain words. */
async function scoped<T>(request: Promise<T>): Promise<T> {
  try {
    return await request;
  } catch (error) {
    if (error instanceof ApiError && (error.status === 405 || (error.status === 404 && /^HTTP 404$|^not found$/i.test(error.message)))) {
      throw new ApiError(error.status, SCOPES_UNSUPPORTED, error.body);
    }
    throw error;
  }
}

/** Channels, their Agents, stars and the people from outside a Space let into them. */
export function scopeEndpoints(http: OpenSecondHttp) {
  return {
    /** POST /api/channels: a new `#` public or lock private Channel with its first Agents. */
    createChannel(channel: NewChannel): Promise<ScopeView> {
      return scoped(http.post<ScopeView>("/api/channels", channel));
    },
    /** GET /api/rooms/{id}/scope: a room as a Scope. */
    get(room: number, signal?: AbortSignal): Promise<ScopeView> {
      return scoped(http.get<ScopeView>(`/api/rooms/${room}/scope`, undefined, { signal }));
    },
    /** PUT /api/rooms/{id}/agents: the whole roster, each Agent with its mode. */
    setRoster(room: number, change: RosterChange): Promise<ScopeView> {
      return scoped(http.put<ScopeView>(`/api/rooms/${room}/agents`, change));
    },
    /** PUT /api/rooms/{id}/star: list it under Starred. */
    star(room: number): Promise<ScopeView> {
      return scoped(http.put<ScopeView>(`/api/rooms/${room}/star`, {}));
    },
    /** DELETE /api/rooms/{id}/star. */
    unstar(room: number): Promise<ScopeView> {
      return scoped(http.delete<ScopeView>(`/api/rooms/${room}/star`));
    },
    /** POST /api/rooms/{id}/external: let someone from outside the Space in (a guest in a Thread or Task by default). */
    addExternal(room: number, person: NewExternalConnection): Promise<ScopeView> {
      return scoped(http.post<ScopeView>(`/api/rooms/${room}/external`, person));
    },
    /** DELETE /api/external/{id}: take an external connection back. */
    revokeExternal(id: number): Promise<Reply> {
      return scoped(http.delete<Reply>(`/api/external/${id}`));
    },
    /** DELETE /api/rooms/{id}: permanently delete a channel and its bounded child threads. */
    deleteRoom(room: number): Promise<Reply> {
      return scoped(http.delete<Reply>(`/api/rooms/${room}`));
    },
    /** PATCH /api/rooms/{id}: update room metadata including editable `groupBrief` and `leadAgentId`. */
    patchRoom(room: number, patch: RoomPatchRequest): Promise<RoomPatchResponse> {
      return scoped(http.patch<RoomPatchResponse>(`/api/rooms/${room}`, patch));
    },
    /** GET /api/rooms/{id}/info: complete Group Info payload for a channel. */
    groupInfo(room: number, signal?: AbortSignal): Promise<GroupInfoResponse> {
      return scoped(http.get<GroupInfoResponse>(`/api/rooms/${room}/info`, undefined, { signal }));
    },
    /** POST /api/rooms/{id}/members: add one or more agents (same-Space or cross-Space Guest). */
    addMembers(room: number, request: AddGroupMembersRequest): Promise<GroupMemberMutationResponse> {
      return scoped(http.post<GroupMemberMutationResponse>(`/api/rooms/${room}/members`, request));
    },
    /** PATCH /api/rooms/{id}/members/{agent_id}: update canonical mode, lead flag, or history sharing. */
    updateMember(room: number, agentId: string, request: UpdateGroupMemberRequest): Promise<GroupMemberMutationResponse> {
      return scoped(http.patch<GroupMemberMutationResponse>(`/api/rooms/${room}/members/${encodeURIComponent(agentId)}`, request));
    },
    /** DELETE /api/rooms/{id}/members/{agent_id}: remove an agent member from a group channel. */
    removeMember(room: number, agentId: string): Promise<GroupMemberMutationResponse> {
      return scoped(http.delete<GroupMemberMutationResponse>(`/api/rooms/${room}/members/${encodeURIComponent(agentId)}`));
    },
    /** GET /api/rooms/{id}/mention-candidates: grouped `@mention` candidates for 1-tap add. */
    mentionCandidates(room: number, q?: string, signal?: AbortSignal): Promise<MentionCandidatesResponse> {
      const trimmed = q?.trim();
      return scoped(
        http.get<MentionCandidatesResponse>(`/api/rooms/${room}/mention-candidates`, trimmed ? { q: trimmed } : undefined, { signal }),
      );
    },
  };
}
