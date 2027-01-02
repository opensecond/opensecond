import { useMemo } from "react";
import type { SpaceView } from "@/api/types.ts";
import type { DesktopRoute } from "@/app/routes.ts";
import { TASKS_ROUTE_IDS } from "@/plugins/tasks/tasksRouteIds.ts";
import { useWorkspace } from "@/state/WorkspaceContext.tsx";
import { agentTaskRoomId, navRoomOf, useLiveAgentWork, useLiveWorkInput } from "./liveAgentWork.ts";
import { listSidebarRooms, roomAgent, type AgentRoom } from "./sidebarRooms.ts";

/** Workspace Spaces (`/api/spaces`) and the active Space id (1 = Personal). */
export function useWorkspaceSpaces(): {
  allSpaces: readonly SpaceView[];
  sharedSpaces: SpaceView[];
  activeSpace: SpaceView | null;
  activeSpaceId: number;
} {
  const allSpaces = useWorkspace((s) => s.spaces);
  const activeSpaceId = useWorkspace((s) => s.activeSpaceId);
  return useMemo(() => {
    const sharedSpaces = allSpaces.filter((s) => !s.personal && s.kind !== "agent");
    const activeSpace = allSpaces.find((s) => s.id === activeSpaceId) ?? null;
    return { allSpaces, sharedSpaces, activeSpace, activeSpaceId };
  }, [activeSpaceId, allSpaces]);
}

/** The window's top strip: the macOS window buttons on the left, the room's work tabs above the card. */
export const TOP_STRIP_PX = 36;
/** The far-left Spaces rail, there only while an external agent is configured. */
export const SPACES_RAIL_PX = 46;

/** Your assistant is at work: in its main room, on the open room's turn, or on a task. Agents' work and your own sessions don't count. */
export function useEmberBusy(): boolean {
  const work = useLiveAgentWork();
  return useWorkspace((s) => {
    const rooms = s.state?.rooms ?? [];
    const agents = s.state?.agents;
    return Boolean(
      listSidebarRooms(rooms, agents).mainRoom?.busy ||
      (s.liveTurn && !roomAgent(s.activeRoom, rooms, agents)) ||
      work.some((w) => w.policy !== "direct" && !roomAgent(w.roomId, rooms, agents)),
    );
  });
}

/** An external agent's Space. Everything outside one is Personal. */
export interface Space extends AgentRoom {
  /** What it waits on you for: its rooms' asks or its pending approvals, whichever is more. */
  needs: number;
  /** One of its tasks is blocked or failed. */
  blocked: boolean;
}

export interface Spaces {
  /** One per external agent; none means Personal is the only Space, and there is no rail. */
  spaces: Space[];
  /** The Space a page belongs to (null: Personal). */
  spaceOf: (route: DesktopRoute) => Space | null;
}

/**
 * The Spaces and which one a page is in. The page alone decides it, so deep links, notifications, Spotlight and Back all
 * land in the right Space with nothing extra to keep in step.
 */
export function useSpaces(): Spaces {
  const agents = useWorkspace((s) => s.state?.agents);
  const approvals = useWorkspace((s) => s.state?.approvals);
  const input = useLiveWorkInput();

  return useMemo(() => {
    const { rooms, issues, taskThreads } = input;
    const { agentRooms } = listSidebarRooms(rooms, agents);
    if (agentRooms.length === 0) return { spaces: [], spaceOf: () => null };

    const blocked = new Set(
      issues
        .filter((i) => i.status !== "done" && i.status !== "canceled" && (i.section === "blocked" || i.live?.blocked || i.live?.alarm))
        .map((i) => roomAgent(agentTaskRoomId(i, rooms, taskThreads), rooms, agents)?.id),
    );
    const spaces = agentRooms.map((own) => ({
      ...own,
      needs: Math.max(
        [own.room, ...own.channels].reduce((sum, r) => sum + r.needs, 0),
        own.agent.pendingApprovals ?? 0,
      ),
      blocked: blocked.has(own.agent.id),
    }));

    const agentIdOf = (route: DesktopRoute): string | null | undefined => {
      switch (route.kind) {
        case "newThread":
          return route.agentId;
        case "approvals":
          return route.agentId;
        case "approval":
          return route.agentId ?? approvals?.find((a) => a.id === route.approvalId)?.agent;
        case "room":
        case "nodeDetails":
          return roomAgent(route.roomId, rooms, agents)?.id;
        case "extension":
          if (route.routeId === TASKS_ROUTE_IDS.needsYou && route.params?.agentId) return route.params.agentId;
          return roomAgent(navRoomOf(route, input), rooms, agents)?.id;
        default:
          return roomAgent(navRoomOf(route, input), rooms, agents)?.id;
      }
    };
    return {
      spaces,
      spaceOf: (route) => {
        const id = agentIdOf(route);
        return spaces.find((s) => s.agent.id === id) ?? null;
      },
    };
  }, [agents, approvals, input]);
}
