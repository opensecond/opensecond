import { useMemo } from "react";
import { apiErrorCode, isMissingRoute, type OpenSecondApiClient } from "@/api/client.ts";
import type { ChannelVisibility, NewChannel, NewExternalConnection, NewThreadGuest, RosterAgent, ScopeView } from "@/api/types.ts";
import { useToast } from "@/design-system/index.ts";
import { usePhase3Client } from "@/features/phase3Data.ts";
import { useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { isStarred, scopeViewOf } from "./channels.ts";

const OLDER_SERVER = "This server doesn't keep Channels yet. The change shows here until it updates.";

/**
 * Star, roster, new-Channel and external-people changes: sent to the server and folded into the state from its answer. In
 * the preview, and on a server a phase behind (its routes answer 404), the change is made here only and says so.
 */
export function useScopeActions() {
  const store = useWorkspaceStoreApi();
  const client = usePhase3Client();
  const { pushToast } = useToast();

  return useMemo(() => {
    const local = (roomId: number, patch: (view: ScopeView) => ScopeView): ScopeView | null => {
      const state = store.getState().state;
      const room = state?.rooms?.find((r) => r.id === roomId);
      if (!room) return null;
      return patch(scopeViewOf(room, state));
    };

    async function run(
      title: string,
      remote: (c: OpenSecondApiClient) => Promise<ScopeView>,
      fallback: () => ScopeView | null,
    ): Promise<ScopeView | null> {
      const apply = (view: ScopeView | null) => {
        if (view) store.getState().applyScope(view);
        return view;
      };
      if (!client) return apply(fallback());
      try {
        return apply(await remote(client));
      } catch (err) {
        if (isMissingRoute(err)) {
          pushToast({ tone: "warn", title, description: OLDER_SERVER });
          return apply(fallback());
        }
        const code = apiErrorCode(err);
        const description =
          code === "cross_space_agent_forbidden"
            ? "That agent belongs to another Space. Invite it as a guest inside a Thread or Task instead."
            : code === "external_principal_channel_forbidden"
              ? "External-principal agents cannot join this Channel outside their owning Space."
              : code === "guest_in_channel"
                ? "Guests can only be invited to bounded Threads or Tasks, not ongoing Channels."
                : err instanceof Error
                  ? err.message
                  : "Request failed";
        pushToast({ tone: "danger", title, description });
        return null;
      }
    }

    return {
      toggleStar: (roomId: number) => {
        const next = !isStarred(store.getState().state, roomId);
        return run(
          next ? "Could not star" : "Could not unstar",
          (c) => c.starRoom(roomId, next),
          () => local(roomId, (v) => ({ ...v, starred: next })),
        );
      },

      setRoster: (roomId: number, agents: RosterAgent[], visibility?: ChannelVisibility) =>
        run(
          "Could not change the Agents",
          async (c) => {
            const payload = { agents, ...(visibility ? { visibility } : {}) };
            if (typeof c.setRoomRoster === "function") {
              try {
                return await c.setRoomRoster(roomId, payload);
              } catch (err) {
                if (isMissingRoute(err) && typeof c.setRoomAgents === "function") {
                  return c.setRoomAgents(roomId, payload);
                }
                throw err;
              }
            }
            return c.setRoomAgents(roomId, payload);
          },
          () =>
            local(roomId, (v) => ({
              ...v,
              ...(visibility ? { visibility } : {}),
              agents: agents.map((a) => {
                const was = v.agents.find((x) => x.agent === a.agent);
                return {
                  agent: a.agent,
                  name: was?.name ?? null,
                  mode: a.mode ?? "active",
                  lanePolicy: a.lanePolicy ?? "per_channel",
                  role: a.role ?? was?.role ?? "member",
                  homeSpace: was?.homeSpace ?? null,
                  principalKind: was?.principalKind ?? null,
                };
              }),
            })),
        ),

      inviteGuest: (roomId: number, request: NewThreadGuest) =>
        run(
          "Could not invite guest agent",
          (c) => c.inviteRoomGuest(roomId, request),
          () =>
            local(roomId, (v) => {
              if (v.agents.some((a) => a.agent === request.agent)) return v;
              const known = store.getState().state?.agents?.find((a) => a.id === request.agent);
              return {
                ...v,
                agents: [
                  ...v.agents,
                  {
                    agent: request.agent,
                    name: known?.name ?? null,
                    mode: request.mode ?? "mention",
                    lanePolicy: "per_channel",
                    role: "thread_guest",
                    homeSpace: known?.homeSpace ?? null,
                    principalKind: known?.principalKind ?? null,
                  },
                ],
              };
            }),
        ),

      createChannel: (request: NewChannel) =>
        run(
          "Could not make the Channel",
          (c) => c.createChannel(request),
          () => {
            const rooms = store.getState().state?.rooms ?? [];
            const id = Math.max(100, ...rooms.map((r) => r.id)) + 1;
            return {
              room: id,
              name: request.name,
              space: request.spaceId ?? 1,
              visibility: request.visibility ?? "private",
              kind: "ongoing",
              starred: false,
              agents: ((request.agents ?? []).length > 0 ? (request.agents ?? []) : [{ agent: "main" }]).map((a) => ({
                agent: a.agent,
                mode: a.mode ?? "active",
                lanePolicy: a.lanePolicy ?? "per_channel",
                role: "member",
              })),
              externalConnections: [],
            };
          },
        ),

      addExternal: (roomId: number, request: NewExternalConnection) =>
        run(
          "Could not add them",
          (c) => c.addExternalConnection(roomId, request),
          () =>
            local(roomId, (v) => ({
              ...v,
              externalConnections: [
                ...v.externalConnections,
                {
                  id: Date.now(),
                  room: roomId,
                  address: request.address,
                  name: request.name ?? null,
                  role: request.role ?? "thread_guest",
                  createdAt: new Date().toISOString(),
                },
              ],
            })),
        ),

      removeExternal: (roomId: number, connectionId: number) =>
        run(
          "Could not remove them",
          async (c) => {
            await c.removeExternalConnection(connectionId);
            return c.roomScope(roomId);
          },
          () => local(roomId, (v) => ({ ...v, externalConnections: v.externalConnections.filter((x) => x.id !== connectionId) })),
        ),

      deleteChannel: async (roomId: number): Promise<boolean> => {
        if (!client) {
          store.getState().removeRoomLocally(roomId);
          pushToast({ tone: "success", title: "Channel deleted" });
          return true;
        }
        try {
          await client.deleteRoom(roomId);
          client.resetStateCache();
          store.getState().removeRoomLocally(roomId);
          store
            .getState()
            .refreshRoomState()
            .catch(() => undefined);
          pushToast({ tone: "success", title: "Channel deleted" });
          return true;
        } catch (err) {
          pushToast({
            tone: "danger",
            title: "Could not delete channel",
            description: err instanceof Error ? err.message : "Request failed",
          });
          return false;
        }
      },
    };
  }, [client, pushToast, store]);
}
