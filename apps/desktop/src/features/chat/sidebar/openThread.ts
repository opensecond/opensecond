import { parseDeepLink, type DesktopRoute } from "@/app/routes.ts";
import type { OpenSecondState, RoomRow } from "@/api/types.ts";
import { agentTaskRoomId } from "@/features/shell/liveAgentWork.ts";
import { TASKS_ROUTE_IDS } from "@/plugins/tasks/tasksRouteIds.ts";
import { openRoomSidebarThread, setRoomSidebarExpanded } from "./roomSidebarStore.ts";

export interface ThreadStoreLike {
  getState(): {
    route: DesktopRoute;
    activeRoom: number;
    state: OpenSecondState | null;
    navigate: (route: DesktopRoute) => void;
  };
}

export type OpenThreadTarget =
  | { kind: "task"; taskId: number; roomId?: number; expanded?: boolean }
  | { kind: "session"; sessionId: string; roomId?: number; expanded?: boolean }
  | { kind: "threadRoom"; threadRoomId: number; hostRoomId?: number; expanded?: boolean }
  | { kind: "thread"; threadId: string; roomId: number; expanded?: boolean };

function walkHostRoom(roomId: number, rooms: readonly RoomRow[]): number {
  let id = roomId;
  for (let hops = 0; hops < 4; hops += 1) {
    const row = rooms.find((r) => r.id === id);
    if (!row || (!row.task && row.kind !== "bounded") || row.parent == null) return id;
    id = row.parent;
  }
  return id;
}

/** Resolves a task's backing bounded thread room id when present in cached state. */
export function resolveTaskThreadRoomId(state: OpenSecondState | null | undefined, taskId: number): number | null {
  if (!state) return null;
  const fromIssue = state.issues?.find((t) => t.id === taskId)?.threadRoom;
  if (fromIssue != null) return fromIssue;
  const fromAnchor = state.taskThreads?.find((t) => t.task === taskId)?.room;
  if (fromAnchor != null) return fromAnchor;
  const fromRoom = state.rooms?.find((r) => r.task === taskId)?.id;
  return fromRoom ?? null;
}

/** Resolves the parent Channel room hosting a task's unified ThreadPane. */
export function resolveTaskHostRoomId(state: OpenSecondState | null | undefined, taskId: number, fallbackRoomId = 1): number {
  if (!state) return fallbackRoomId;
  const rooms = state.rooms ?? [];
  const issue = state.issues?.find((t) => t.id === taskId);
  if (issue) return agentTaskRoomId(issue, rooms, state.taskThreads);
  const anchor = state.taskThreads?.find((t) => t.task === taskId);
  if (anchor && rooms.some((r) => r.id === anchor.room)) return walkHostRoom(anchor.room, rooms);
  const childRoom = rooms.find((r) => r.task === taskId);
  return childRoom ? walkHostRoom(childRoom.id, rooms) : fallbackRoomId;
}

/** Resolves a session id to its linked task thread when one exists, else its standalone session thread. */
export function resolveSessionTarget(
  state: OpenSecondState | null | undefined,
  sessionId: string,
  fallbackRoomId = 1,
): { hostRoomId: number; threadId: string; taskId: number | null } {
  const matched = [...(state?.sessions ?? []), ...(state?.mySessions ?? [])].find((s) => s.id === sessionId);
  const rooms = state?.rooms ?? [];

  const execMatch = state?.executions?.find((e) => e.session === sessionId);
  const linkedTask = matched?.tasks?.[0] ?? execMatch?.task ?? state?.issues?.find((i) => i.live?.run?.session === sessionId)?.id ?? null;

  if (linkedTask != null) {
    return {
      hostRoomId: resolveTaskHostRoomId(state, linkedTask, matched?.room ?? fallbackRoomId),
      threadId: `task:${linkedTask}`,
      taskId: linkedTask,
    };
  }

  const candidateRoom = execMatch?.threadId ?? matched?.threadRoom ?? matched?.room ?? fallbackRoomId;
  return {
    hostRoomId: rooms.some((r) => r.id === candidateRoom) ? walkHostRoom(candidateRoom, rooms) : candidateRoom,
    threadId: execMatch?.threadId != null ? `room:${execMatch.threadId}` : `session:${sessionId}`,
    taskId: null,
  };
}

/** Returns a ThreadPane target if `targetRoomId` represents a bounded thread room, else null for ongoing channels. */
export function resolveRoomThreadTarget(
  state: OpenSecondState | null | undefined,
  targetRoomId: number,
  fallbackRoomId = 1,
): { hostRoomId: number; threadId: string } | null {
  if (!state) return null;
  const rooms = state.rooms ?? [];
  const room = rooms.find((r) => r.id === targetRoomId);
  const anchor = state.taskThreads?.find((t) => t.room === targetRoomId);
  const issue = state.issues?.find((t) => t.threadRoom === targetRoomId);
  const taskId = issue?.id ?? (anchor && anchor.task > 0 ? anchor.task : null) ?? room?.task ?? null;
  if (taskId == null && room?.kind !== "bounded" && !anchor) return null;
  const hostRoomId = room
    ? walkHostRoom(room.id, rooms)
    : taskId != null
      ? resolveTaskHostRoomId(state, taskId, fallbackRoomId)
      : fallbackRoomId;
  return { hostRoomId, threadId: taskId != null ? `task:${taskId}` : `room:${targetRoomId}` };
}

/**
 * Opens any work item (task, session, bounded thread room, or explicit thread id) inside the
 * unified right split-pane `ThreadPane`, navigating to its host Channel only when needed.
 */
export function openThreadInPane(store: ThreadStoreLike, target: OpenThreadTarget): { hostRoomId: number; threadId: string } {
  const s = store.getState();
  const fallbackRoom = s.activeRoom || 1;
  let hostRoomId: number;
  let threadId: string;

  if (target.kind === "task") {
    hostRoomId = resolveTaskHostRoomId(s.state, target.taskId, target.roomId ?? fallbackRoom);
    threadId = `task:${target.taskId}`;
  } else if (target.kind === "session") {
    const resolved = resolveSessionTarget(s.state, target.sessionId, target.roomId ?? fallbackRoom);
    hostRoomId = resolved.hostRoomId;
    threadId = resolved.threadId;
  } else if (target.kind === "threadRoom") {
    const resolved = resolveRoomThreadTarget(s.state, target.threadRoomId, target.hostRoomId ?? fallbackRoom);
    hostRoomId = resolved?.hostRoomId ?? target.hostRoomId ?? fallbackRoom;
    threadId = resolved?.threadId ?? `room:${target.threadRoomId}`;
  } else {
    hostRoomId = target.roomId;
    threadId = target.threadId;
  }

  openRoomSidebarThread(hostRoomId, threadId);
  if (target.expanded !== undefined) {
    setRoomSidebarExpanded(target.expanded);
  }
  if (s.route.kind !== "room" || s.route.roomId !== hostRoomId) {
    s.navigate({ kind: "room", roomId: hostRoomId });
  }
  return { hostRoomId, threadId };
}

/** Routes an `opensecond://` deep link into the unified ThreadPane when it points at a task, session, or bounded thread. */
export function openOpensecondHref(
  store: {
    getState(): ReturnType<ThreadStoreLike["getState"]> & {
      handleDeepLink?: (url: string) => unknown;
      setDraft?: (roomId: number, text: string) => void;
    };
  },
  href: string,
  roomId: number | undefined,
  onNavigate: (route: DesktopRoute) => void,
): void {
  const hostOpt = roomId != null ? { roomId } : {};
  // Handle inline bounded-thread task/session links directly so Core ThreadPane works even before kernel boot or when tasks plugin is disabled.
  const directTaskMatch = /^opensecond:\/\/task\/(?:T-)?(\d+)(?:[/?#].*)?$/i.exec(href.trim());
  if (directTaskMatch?.[1]) {
    const parsedId = Number.parseInt(directTaskMatch[1], 10);
    if (Number.isSafeInteger(parsedId) && parsedId > 0) {
      openThreadInPane(store, { kind: "task", taskId: parsedId, ...hostOpt });
      return;
    }
  }
  const directSessionMatch = /^opensecond:\/\/session\/([^/?#]+)(?:[/?#].*)?$/i.exec(href.trim());
  if (directSessionMatch?.[1]) {
    openThreadInPane(store, { kind: "session", sessionId: decodeURIComponent(directSessionMatch[1]), ...hostOpt });
    return;
  }

  const parsed = parseDeepLink(href);
  if (!parsed) return;
  if (parsed.importTeammate) {
    store.getState().handleDeepLink?.(href);
    return;
  }
  if (parsed.route.kind === "extension" && parsed.route.routeId === TASKS_ROUTE_IDS.taskDetail) {
    const rawId = parsed.route.params?.taskId ?? "";
    const parsedId = Number.parseInt(rawId.replace(/^T-/i, ""), 10);
    if (Number.isSafeInteger(parsedId) && parsedId > 0) {
      openThreadInPane(store, { kind: "task", taskId: parsedId, ...hostOpt });
      return;
    }
  }
  if (parsed.route.kind === "extension" && parsed.route.routeId === TASKS_ROUTE_IDS.session && parsed.route.params?.sessionId) {
    openThreadInPane(store, { kind: "session", sessionId: parsed.route.params.sessionId, ...hostOpt });
    return;
  }
  if (parsed.route.kind === "room") {
    const threadTarget = resolveRoomThreadTarget(store.getState().state, parsed.route.roomId, roomId ?? 1);
    if (threadTarget) {
      openThreadInPane(store, { kind: "thread", roomId: threadTarget.hostRoomId, threadId: threadTarget.threadId });
      return;
    }
  }
  onNavigate(parsed.route);
  if (parsed.route.kind === "room" && parsed.draftText) {
    store.getState().setDraft?.(parsed.route.roomId, parsed.draftText);
  }
}
