// License: PolyForm-Noncommercial-1.0.0

import type {
  AddGroupMembersRequest,
  Goal,
  GoalCompass,
  GoalLinkWrite,
  GoalLinks,
  GoalPatch,
  GroupInfoResponse,
  GroupMemberMutationResponse,
  MentionCandidatesResponse,
  NewChannel,
  NewExternalConnection,
  NewThreadGuest,
  Reply,
  RoomUpdateRequest,
  RoomUpdateResponse,
  RosterChange,
  ScopeView,
  SnoozeNudge,
  UpdateGroupMemberRequest,
} from "@opensecond/api-types";
import { ApiError } from "../errors";
import type { OpenSecondHttp } from "../http";
import {
  CHANNELS_PATH,
  externalConnectionPath,
  roomAgentsPath,
  roomExternalPath,
  roomGuestsPath,
  roomInfoPath,
  roomMemberPath,
  roomMembersPath,
  roomMentionCandidatesPath,
  roomPath,
  roomRosterPath,
  roomScopePath,
  roomStarPath,
} from "./chat";

export {
  CHANNELS_PATH,
  externalConnectionPath,
  roomAgentsPath,
  roomExternalPath,
  roomGuestsPath,
  roomInfoPath,
  roomMemberPath,
  roomMembersPath,
  roomMentionCandidatesPath,
  roomPath,
  roomRosterPath,
  roomScopePath,
  roomStarPath,
};

/** Structural HTTP surface required by Scope/Channel, Group Info, and Goals Compass client helpers. */
export type ScopesHttp = Pick<OpenSecondHttp, "get" | "post" | "put" | "patch" | "delete">;

/** User-facing message returned when an older server lacks Channels/Scopes routes. */
export const SCOPES_UNSUPPORTED = "This server doesn't have Channels yet. Update OpenSecond on your computer to use them.";

/** Route for reading the Goals Compass (`GET /api/goals/compass`). */
export const GOALS_COMPASS_PATH = "/api/goals/compass";

/** Path helper for `PATCH /api/goals/{id}`. */
export function goalPath(id: number): string {
  return `/api/goals/${encodeURIComponent(String(id))}`;
}

/** Path helper for `GET` / `PUT` / `POST` / `DELETE /api/goals/{id}/links`. */
export function goalLinksPath(id: number): string {
  return `${goalPath(id)}/links`;
}

/** Path helper for `POST /api/goals/{id}/nudge/snooze`. */
export function goalNudgeSnoozePath(id: number): string {
  return `${goalPath(id)}/nudge/snooze`;
}

/** Returns `true` when an error indicates an older server lacking a Channels/Scopes route (405 or generic 404). */
export function isUnsupportedScopeError(error: unknown): boolean {
  return error instanceof ApiError && (error.status === 405 || (error.status === 404 && /^HTTP 404$|^not found$/i.test(error.message)));
}

async function scoped<T>(request: Promise<T>): Promise<T> {
  try {
    return await request;
  } catch (error) {
    if (isUnsupportedScopeError(error)) {
      throw new ApiError((error as ApiError).status, SCOPES_UNSUPPORTED, (error as ApiError).body);
    }
    throw error;
  }
}

/** Creates a typed client facade bound to `http` covering Scopes/Channels, Group Info, and Goals Compass endpoints. */
export function createScopesClient(http: ScopesHttp) {
  return {
    /** POST /api/channels: creates a public or private Channel with its first Agents. */
    createChannel: (channel: NewChannel): Promise<ScopeView> => scoped(http.post<ScopeView>(CHANNELS_PATH, channel)),
    /** GET /api/rooms/{id}/scope: reads a room as a Scope. */
    getScope: (room: number, signal?: AbortSignal): Promise<ScopeView> =>
      scoped(http.get<ScopeView>(roomScopePath(room), undefined, signal ? { signal } : undefined)),
    /** PUT /api/rooms/{id}/agents: replaces a Scope's Agent roster via the legacy route. */
    setAgents: (room: number, change: RosterChange): Promise<ScopeView> => scoped(http.put<ScopeView>(roomAgentsPath(room), change)),
    /** PUT /api/rooms/{id}/roster: replaces a Scope's Agent roster via the canonical Space-isolated route. */
    setRoster: (room: number, change: RosterChange): Promise<ScopeView> => scoped(http.put<ScopeView>(roomRosterPath(room), change)),
    /** POST /api/rooms/{id}/guests: invites an Agent into a bounded Thread or Task as a `thread_guest`. */
    inviteGuest: (room: number, request: NewThreadGuest): Promise<ScopeView> => scoped(http.post<ScopeView>(roomGuestsPath(room), request)),
    /** PUT /api/rooms/{id}/star: stars a Scope. */
    star: (room: number): Promise<ScopeView> => scoped(http.put<ScopeView>(roomStarPath(room), {})),
    /** DELETE /api/rooms/{id}/star: unstars a Scope. */
    unstar: (room: number): Promise<ScopeView> => scoped(http.delete<ScopeView>(roomStarPath(room))),
    /** POST /api/rooms/{id}/external: adds an external connection to a Scope. */
    addExternal: (room: number, person: NewExternalConnection): Promise<ScopeView> =>
      scoped(http.post<ScopeView>(roomExternalPath(room), person)),
    /** DELETE /api/external/{id}: revokes an external connection. */
    revokeExternal: (id: number): Promise<Reply> => scoped(http.delete<Reply>(externalConnectionPath(id))),
    /** PATCH /api/rooms/{id}: updates room metadata including `groupBrief`, `leadAgentId`, or archive state. */
    patchRoom: (room: number, patch: RoomUpdateRequest): Promise<RoomUpdateResponse> =>
      scoped(http.patch<RoomUpdateResponse>(roomPath(room), patch)),
    /** DELETE /api/rooms/{id}: permanently deletes a channel and its bounded child threads. */
    deleteRoom: (room: number): Promise<Reply> => scoped(http.delete<Reply>(roomPath(room))),
    /** GET /api/rooms/{id}/info: complete Group Info payload for a channel. */
    getGroupInfo: (room: number, signal?: AbortSignal): Promise<GroupInfoResponse> =>
      scoped(http.get<GroupInfoResponse>(roomInfoPath(room), undefined, signal ? { signal } : undefined)),
    /** POST /api/rooms/{id}/members: adds one or more agents to a group channel. */
    addMembers: (room: number, request: AddGroupMembersRequest): Promise<GroupMemberMutationResponse> =>
      scoped(http.post<GroupMemberMutationResponse>(roomMembersPath(room), request)),
    /** PATCH /api/rooms/{id}/members/{agent_id}: updates a group member's mode, lead flag, or history sharing. */
    updateMember: (room: number, agentId: string, request: UpdateGroupMemberRequest): Promise<GroupMemberMutationResponse> =>
      scoped(http.patch<GroupMemberMutationResponse>(roomMemberPath(room, agentId), request)),
    /** DELETE /api/rooms/{id}/members/{agent_id}: removes a member from a group channel. */
    removeMember: (room: number, agentId: string): Promise<GroupMemberMutationResponse> =>
      scoped(http.delete<GroupMemberMutationResponse>(roomMemberPath(room, agentId))),
    /** GET /api/rooms/{id}/mention-candidates: grouped `@mention` candidates for a group channel. */
    getMentionCandidates: (room: number, q?: string, signal?: AbortSignal): Promise<MentionCandidatesResponse> => {
      const trimmed = q?.trim();
      return scoped(
        http.get<MentionCandidatesResponse>(
          roomMentionCandidatesPath(room),
          trimmed ? { q: trimmed } : undefined,
          signal ? { signal } : undefined,
        ),
      );
    },
    /** GET /api/goals/compass: reads the ranked Goals Compass with links, momentum, and drift nudges. */
    getGoalsCompass: (signal?: AbortSignal): Promise<GoalCompass> =>
      http.get<GoalCompass>(GOALS_COMPASS_PATH, undefined, signal ? { signal } : undefined),
    /** PATCH /api/goals/{id}: updates a goal's title, rank, deadline, or snooze. */
    patchGoal: (id: number, patch: GoalPatch): Promise<Goal> => http.patch<Goal>(goalPath(id), patch),
    /** GET /api/goals/{id}/links: reads a goal's linked Spaces, Channels, and task subtrees. */
    getGoalLinks: (id: number, signal?: AbortSignal): Promise<GoalLinks> =>
      http.get<GoalLinks>(goalLinksPath(id), undefined, signal ? { signal } : undefined),
    /** PUT /api/goals/{id}/links: replaces all links for a goal. */
    putGoalLinks: (id: number, links: GoalLinkWrite[]): Promise<GoalLinks> => http.put<GoalLinks>(goalLinksPath(id), { links }),
    /** POST /api/goals/{id}/links: adds a link to a goal. */
    addGoalLink: (id: number, link: GoalLinkWrite): Promise<GoalLinks> => http.post<GoalLinks>(goalLinksPath(id), link),
    /** DELETE /api/goals/{id}/links: removes a goal link identified via query parameters. */
    deleteGoalLink: (id: number, link: GoalLinkWrite): Promise<GoalLinks> =>
      http.delete<GoalLinks>(goalLinksPath(id), { query: { targetKind: link.targetKind, targetId: link.targetId } }),
    /** POST /api/goals/{id}/nudge/snooze: snoozes a goal's drift nudges. */
    snoozeGoalNudge: (id: number, body?: SnoozeNudge): Promise<Goal> => http.post<Goal>(goalNudgeSnoozePath(id), body ?? {}),
  };
}

export type ScopesClient = ReturnType<typeof createScopesClient>;
