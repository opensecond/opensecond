import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  ApiError,
  type AddAgentToGroupRequest,
  type AddGroupMembersRequest,
  type AgentInfoResponse,
  type AgentInfoUpdateRequest,
  type ChatMsg,
  type GroupInfoResponse,
  type GroupMemberMutationResponse,
  type MentionCandidatesResponse,
  type RoomPatchRequest,
  type UpdateGroupMemberRequest,
} from "@/api";
import { inBackground } from "@/log";
import { api, chatStore, syncEngine } from "@/services";
import { useSession } from "./hooks";
import { METADATA_GC_TIME_MS, METADATA_STALE_TIME_MS } from "./metadataCache";
import { queryKeys } from "./query";

function foldMutationEvents(room: number, events: readonly ChatMsg[] | undefined) {
  if (!events || events.length === 0) return;
  chatStore.getState().hold(room, events);
}

/** `GET /api/rooms/{id}/info`: complete Group Info payload for a channel (0 ms seeded from SQLite mirror). */
export function useGroupInfo(room: number | null | undefined, enabled = true) {
  const ready = useSession((s) => s.status !== "starting" && s.serverUrl !== null);
  return useQuery<GroupInfoResponse>({
    queryKey: queryKeys.groupInfo(room ?? -1),
    enabled: ready && enabled && room != null && room > 0,
    initialData: () => (room != null && room > 0 ? syncEngine?.seedGroupInfo?.(room) : undefined),
    queryFn: async ({ signal }) => {
      const info = await api.scopes.groupInfo(room!, signal);
      const sid = syncEngine?.getActiveServerId?.();
      if (sid) syncEngine.ingestGroupInfo(sid, info);
      return info;
    },
    staleTime: METADATA_STALE_TIME_MS,
    gcTime: METADATA_GC_TIME_MS,
  });
}

/** `PATCH /api/rooms/{id}`: updates editable `groupBrief`, `leadAgentId`, or room metadata with 409 conflict handling. */
export function usePatchRoom(room: number) {
  const client = useQueryClient();
  return useMutation({
    mutationFn: async (patch: RoomPatchRequest) => {
      try {
        return await api.scopes.patchRoom(room, patch);
      } catch (error) {
        if (error instanceof ApiError && error.status === 409) {
          const refreshed = await api.scopes.groupInfo(room).catch(() => null);
          const sid = syncEngine?.getActiveServerId?.();
          if (refreshed) {
            if (sid) syncEngine.ingestGroupInfo(sid, refreshed);
            client.setQueryData(queryKeys.groupInfo(room), refreshed);
            syncEngine?.recordGroupBriefConflict?.({
              serverId: sid ?? "",
              roomId: room,
              localBrief: typeof patch.groupBrief === "string" ? patch.groupBrief : null,
              serverBrief: refreshed.groupBrief ?? null,
              serverVersion: refreshed.groupBriefVersion ?? 0,
              updatedBy: refreshed.groupBriefUpdatedBy ?? null,
              message: "Group brief was updated elsewhere. Showing the latest version.",
              at: new Date().toISOString(),
            });
          }
          throw new ApiError(409, "Group brief was updated elsewhere. Showing the latest version.", error.body);
        }
        throw error;
      }
    },
    onSuccess: (updated) => {
      client.setQueryData<GroupInfoResponse>(queryKeys.groupInfo(room), (prev) =>
        prev
          ? {
              ...prev,
              name: updated.name,
              groupBrief: updated.groupBrief ?? null,
              groupBriefVersion: updated.groupBriefVersion ?? prev.groupBriefVersion,
              groupBriefUpdatedBy: updated.groupBriefUpdatedBy ?? prev.groupBriefUpdatedBy,
              leadAgentId: updated.leadAgentId ?? null,
              archived: updated.archived,
            }
          : prev,
      );
      inBackground(client.invalidateQueries({ queryKey: queryKeys.groupInfo(room) }), "w13Queries: patchRoom info");
      inBackground(client.invalidateQueries({ queryKey: queryKeys.allStates }), "w13Queries: patchRoom states");
    },
  });
}

function invalidateAfterGroupMutation(
  client: ReturnType<typeof useQueryClient>,
  room: number,
  result: GroupMemberMutationResponse,
  affectedAgentId?: string,
) {
  foldMutationEvents(room, result.events);
  client.setQueryData<GroupInfoResponse>(queryKeys.groupInfo(room), result.group);
  inBackground(client.invalidateQueries({ queryKey: queryKeys.allMentionCandidates(room) }), "w13Queries: mention candidates");
  inBackground(client.invalidateQueries({ queryKey: queryKeys.allStates }), "w13Queries: states");
  if (affectedAgentId) {
    inBackground(client.invalidateQueries({ queryKey: queryKeys.agentInfo(affectedAgentId) }), "w13Queries: agent info");
  }
}

/** `POST /api/rooms/{id}/members`: adds same-Space or cross-Space Guest agents and folds emitted pills. */
export function useAddGroupMembers(room: number) {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (request: AddGroupMembersRequest) => api.scopes.addMembers(room, request),
    onSuccess: (result, vars) => {
      invalidateAfterGroupMutation(client, room, result, vars.agentId ?? undefined);
      for (const m of vars.members ?? []) {
        inBackground(client.invalidateQueries({ queryKey: queryKeys.agentInfo(m.agentId) }), "w13Queries: added agent info");
      }
    },
  });
}

/** `PATCH /api/rooms/{id}/members/{agent_id}`: updates canonical mode, Lead flag, or history sharing. */
export function useUpdateGroupMember(room: number) {
  const client = useQueryClient();
  return useMutation({
    mutationFn: ({ agentId, request }: { agentId: string; request: UpdateGroupMemberRequest }) =>
      api.scopes.updateMember(room, agentId, request),
    onSuccess: (result, vars) => {
      invalidateAfterGroupMutation(client, room, result, vars.agentId);
    },
  });
}

/** `DELETE /api/rooms/{id}/members/{agent_id}`: removes a member and folds emitted pill. */
export function useRemoveGroupMember(room: number) {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (agentId: string) => api.scopes.removeMember(room, agentId),
    onSuccess: (result, agentId) => {
      invalidateAfterGroupMutation(client, room, result, agentId);
    },
  });
}

/** `GET /api/rooms/{id}/mention-candidates?q=`: grouped `@mention` suggestions for 1-tap add. */
export function useMentionCandidates(room: number | null | undefined, q: string, enabled = true) {
  const ready = useSession((s) => s.status !== "starting" && s.serverUrl !== null);
  return useQuery<MentionCandidatesResponse>({
    queryKey: queryKeys.mentionCandidates(room ?? -1, q),
    enabled: ready && enabled && room != null && room > 0,
    queryFn: ({ signal }) => api.scopes.mentionCandidates(room!, q, signal),
    staleTime: 10_000,
  });
}

/** `GET /api/agents/{id}/info`: complete Agent Info payload (0 ms seeded from SQLite mirror). */
export function useAgentInfo(id: string | null | undefined, enabled = true) {
  const ready = useSession((s) => s.status !== "starting" && s.serverUrl !== null);
  return useQuery<AgentInfoResponse>({
    queryKey: queryKeys.agentInfo(id ?? ""),
    enabled: ready && enabled && Boolean(id),
    initialData: () => (id ? syncEngine?.seedAgentInfo?.(id) : undefined),
    queryFn: async ({ signal }) => {
      const info = await api.agents.info(id!, signal);
      const sid = syncEngine?.getActiveServerId?.();
      if (sid) syncEngine.ingestAgentInfo(sid, info);
      return info;
    },
    staleTime: METADATA_STALE_TIME_MS,
    gcTime: METADATA_GC_TIME_MS,
  });
}

/** `PATCH /api/agents/{id}/info`: partial update for Agent Info controls. */
export function useUpdateAgentInfo(id: string) {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (request: AgentInfoUpdateRequest) => api.agents.updateInfo(id, request),
    onSuccess: (updated) => {
      client.setQueryData<AgentInfoResponse>(queryKeys.agentInfo(id), updated);
      inBackground(client.invalidateQueries({ queryKey: queryKeys.agent(id) }), "w13Queries: agent detail");
      inBackground(client.invalidateQueries({ queryKey: queryKeys.agents }), "w13Queries: agents list");
      inBackground(client.invalidateQueries({ queryKey: queryKeys.allStates }), "w13Queries: states");
    },
  });
}

/** `POST /api/agents/{id}/groups`: adds an agent to a group channel from Agent Info. */
export function useAddAgentToGroup(id: string) {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (request: AddAgentToGroupRequest) => api.agents.addToGroup(id, request),
    onSuccess: (updated, vars) => {
      client.setQueryData<AgentInfoResponse>(queryKeys.agentInfo(id), updated);
      inBackground(client.invalidateQueries({ queryKey: queryKeys.groupInfo(vars.room) }), "w13Queries: group info");
      inBackground(client.invalidateQueries({ queryKey: queryKeys.allMentionCandidates(vars.room) }), "w13Queries: mention candidates");
      inBackground(client.invalidateQueries({ queryKey: queryKeys.allStates }), "w13Queries: states");
    },
  });
}
