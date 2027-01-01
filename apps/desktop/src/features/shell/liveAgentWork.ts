import { useMemo } from "react";
import type {
  AnchorThread,
  AttentionSurface,
  CanonicalThreadGroup,
  Execution,
  Issue,
  RoomRow,
  RunnerSession,
  SuperviseWorkState,
  TaskLiveEvent,
} from "@/api/types.ts";
import type { DesktopRoute } from "@/app/routes.ts";
import { applyTaskLiveOverlay, hasActiveRun, hasActiveRunner, threadState } from "@/features/chat/sidebar/threadHelpers.ts";
import { TASKS_ROUTE_IDS } from "@/plugins/tasks/tasksRouteIds.ts";
import { useTasksState } from "@/plugins/tasks/tasksStateStore.ts";
import { useWorkspace } from "@/state/WorkspaceContext.tsx";

const EMPTY_ISSUES: readonly Issue[] = [];
const EMPTY_ROOMS: readonly RoomRow[] = [];
const EMPTY_SESSIONS: readonly RunnerSession[] = [];
const EMPTY_THREADS: readonly AnchorThread[] = [];

export type WorkState = "running" | "queued" | "waiting" | "finished";

/**
 * One piece of agent work, wherever it runs (a worker, a coding session, your own session): the one model the sidebar's
 * live pill and each room's island read (ADR 0044). A session working on a task is that task's item, shown once.
 */
export interface LiveAgentWorkItem {
  /** `task:<id>`, or `session:<id>` for a session no task covers. */
  id: string;
  taskId: number | null;
  /** The session doing it, when one is. */
  sessionId: string | null;
  /** The room it belongs to (never a thread room: the room the thread sits in). */
  roomId: number;
  roomName: string;
  title: string;
  /** `guarded`, `coding` or `direct`. */
  policy: string;
  state: WorkState;
  /** Running or queued. */
  running: boolean;
  waiting: boolean;
  /** Just finished (ready for review, or done a moment ago): shown until cleared. */
  finished: boolean;
  planDone: number | null;
  planTotal: number | null;
  /** What it is on now: its plan's step, else its session's live line. */
  step: string | null;
  place: string | null;
  since: string | null;
  updated: string;
  workState?: SuperviseWorkState | null;
  threadGroup?: CanonicalThreadGroup | null;
  surface?: AttentionSurface | null;
  drawerLead?: string | null;
  statusSummary?: string | null;
}

/** A room's island shows the same items as the pill, only its own. */
export type RoomAgentThread = LiveAgentWorkItem;

/** How long a finished thread stays on the island. */
export const FINISHED_SHOWN_MS = 30 * 60_000;

export interface LiveWorkInput {
  issues: readonly Issue[];
  sessions: readonly RunnerSession[];
  rooms: readonly RoomRow[];
  /** The server's own list; older servers send none, and it is built here by the same rules. */
  executions?: readonly Execution[] | null;
  taskThreads?: readonly AnchorThread[] | null;
  taskLiveById?: Record<number, TaskLiveEvent>;
  mainName?: string;
}

const RANK: Record<WorkState, number> = { running: 0, queued: 0, waiting: 1, finished: 2 };

function text(s: string | null | undefined): string | null {
  return s?.trim() || null;
}

/** The room a thread room sits in: up through thread rooms only (every top-level room's parent is Main). */
function hostRoomId(roomId: number, roomsById: Map<number, RoomRow>): number {
  let id = roomId;
  for (let hops = 0; hops < 4; hops += 1) {
    const row = roomsById.get(id);
    if (!row?.task || row.parent == null) return id;
    id = row.parent;
  }
  return id;
}

function mainRoomId(rooms: readonly RoomRow[]): number {
  return rooms.find((r) => r.id === 1)?.id ?? rooms.find((r) => !r.task && r.parent == null)?.id ?? 1;
}

/** The room a task belongs to: the room its thread sits in, else its channel, else its project's room, else the main room. */
export function agentTaskRoomId(
  issue: Pick<Issue, "id" | "pid" | "threadRoom" | "channelId">,
  rooms: readonly RoomRow[],
  taskThreads?: readonly AnchorThread[] | null,
): number {
  const roomsById = new Map(rooms.map((r) => [r.id, r]));
  const threadRoom = issue.threadRoom ?? taskThreads?.find((t) => t.task === issue.id)?.room ?? rooms.find((r) => r.task === issue.id)?.id;
  // A thread room the state knows: the room it sits in. One it doesn't list says nothing about where it lives.
  if (threadRoom != null && roomsById.has(threadRoom)) return hostRoomId(threadRoom, roomsById);
  if (issue.channelId != null && roomsById.has(issue.channelId)) return hostRoomId(issue.channelId, roomsById);
  const main = mainRoomId(rooms);
  if (issue.pid != null) {
    const projectRoom = rooms.find((r) => !r.task && r.id !== main && r.project === issue.pid);
    if (projectRoom) return projectRoom.id;
  }
  return main;
}

function roomName(roomId: number, rooms: readonly RoomRow[], mainName: string): string {
  return rooms.find((r) => r.id === roomId)?.name ?? (roomId === 1 ? mainName : `Room ${roomId}`);
}

function withState(item: Omit<LiveAgentWorkItem, "running" | "waiting" | "finished">): LiveAgentWorkItem {
  const s = item.state;
  return { ...item, running: s === "running" || s === "queued", waiting: s === "waiting", finished: s === "finished" };
}

/** Where a task's work stands, or null when nothing about it is live (never the backlog). */
function taskState(issue: Issue, nowMs: number): WorkState | null {
  if (issue.status === "canceled" || issue.section === "archived") return null;
  const assistant = issue.owner === "assistant";
  const { state, complete } = threadState(issue);
  if (issue.status === "done") {
    const doneAt = Date.parse(issue.doneAt ?? issue.updated);
    return assistant && Number.isFinite(doneAt) && nowMs - doneAt < FINISHED_SHOWN_MS ? "finished" : null;
  }
  if (state === "waiting" || issue.live?.state === "waiting") return assistant ? "waiting" : null;
  if (hasActiveRunner(issue)) return "running";
  if (state === "running") return "running";
  if (issue.live?.state === "queued" && (!complete || hasActiveRun(issue))) return "queued";
  return complete && assistant ? "finished" : null;
}

function runnerStep(issue: Issue): string | null {
  const doing = text(issue.live?.doing);
  if (doing) return doing;
  const watch = issue.live?.watch;
  if (watch) {
    const title = text(watch.title);
    const note = text(watch.note);
    return title ? `Watching: ${title}${note ? ` · ${note}` : ""}` : `Watching #${watch.id}${note ? `: ${note}` : ""}`;
  }
  const runner = text(issue.live?.runner);
  return runner
    ? runner.startsWith("unit:")
      ? `Unit: ${runner.slice(5)}`
      : runner.startsWith("watch:")
        ? `Watching #${runner.slice(6)}`
        : runner
    : null;
}

function sessionState(session: RunnerSession): WorkState | null {
  const s = session.status.toLowerCase();
  if (s === "running" || s === "working" || s === "busy") return "running";
  if (s === "queued") return "queued";
  return s === "waiting" || session.question ? "waiting" : null;
}

function policyOf(session: Pick<RunnerSession, "direct">): string {
  return session.direct ? "direct" : "coding";
}

/** The list built here, by the server's rules, for a server that sends none. */
function buildWork(input: LiveWorkInput, nowMs: number): LiveAgentWorkItem[] {
  const { rooms, taskThreads, taskLiveById = {}, mainName = "Main" } = input;
  const roomsById = new Map(rooms.map((r) => [r.id, r]));
  // A session in both lists counts once, as the first lists it.
  const byId = new Map<string, RunnerSession>();
  for (const s of input.sessions) if (!byId.has(s.id) && sessionState(s)) byId.set(s.id, s);
  const sessions = [...byId.values()];
  const named = new Set(sessions.flatMap((s) => s.tasks));
  const tasks: { item: LiveAgentWorkItem; shown: boolean; parent: number | null }[] = [];
  for (const raw of input.issues) {
    if (raw.kind === "finding") continue;
    const issue = applyTaskLiveOverlay(raw, taskLiveById[raw.id]);
    const state = taskState(issue, nowMs);
    if (!state && !named.has(issue.id)) continue;
    const roomId = agentTaskRoomId(issue, rooms, taskThreads);
    const run = issue.live?.run;
    const total = issue.plan?.total ?? 0;
    const session = run?.session ?? null;
    tasks.push({
      shown: state != null,
      parent: issue.parent ?? null,
      item: withState({
        id: `task:${issue.id}`,
        taskId: issue.id,
        sessionId: session,
        roomId,
        roomName: roomName(roomId, rooms, mainName),
        title: issue.title,
        policy: run?.worker ? "guarded" : session?.startsWith("r-") ? "coding" : issue.owner === "assistant" ? "guarded" : "direct",
        state: state ?? "finished",
        planDone: total > 0 ? (issue.plan?.done ?? 0) : null,
        planTotal: total > 0 ? total : null,
        step:
          hasActiveRunner(issue) && !run
            ? (runnerStep(issue) ?? text(issue.plan?.current?.title))
            : (text(issue.plan?.current?.title) ?? text(issue.live?.doing)),
        place: run?.place ?? null,
        since: issue.live?.since ?? run?.started ?? null,
        updated: issue.updated,
      }),
    });
  }
  // A subtask folds into its listed parent, unless it runs while its parent doesn't.
  const listed = new Map(tasks.filter((t) => t.shown).map((t) => [t.item.taskId, t.item]));
  const kept = tasks.filter((t) => {
    const parent = t.parent == null ? undefined : listed.get(t.parent);
    return !parent || (!parent.running && t.shown && t.item.running);
  });
  const extra: LiveAgentWorkItem[] = [];
  for (const s of sessions) {
    const state = sessionState(s)!;
    const doing = text(s.doing) ?? text(s.statusLine);
    const sessionTasks = s.tasks ?? [];
    const entry = sessionTasks.map((id) => kept.find((t) => t.item.taskId === id)).find(Boolean);
    if (entry) {
      const it = entry.item;
      const live = state === "running" || state === "queued";
      entry.item = withState({
        ...it,
        state: !entry.shown || (live && it.finished) ? state : it.state,
        policy: policyOf(s),
        sessionId: s.id,
        place: text(s.place),
        step: it.step ?? doing,
        since: it.since ?? s.since ?? null,
      });
      entry.shown = true;
      continue;
    }
    const roomId = hostRoomId(s.threadRoom ?? (s.room || mainRoomId(rooms)), roomsById);
    extra.push(
      withState({
        id: `session:${s.id}`,
        taskId: sessionTasks[0] ?? null,
        sessionId: s.id,
        roomId,
        roomName: roomName(roomId, rooms, mainName),
        title: s.title,
        policy: policyOf(s),
        state,
        planDone: null,
        planTotal: null,
        step: doing,
        place: text(s.place),
        since: s.since ?? null,
        updated: s.updatedAt,
      }),
    );
  }
  return [...kept.filter((t) => t.shown).map((t) => t.item), ...extra];
}

/** The server's list, with the newer live word of a task it lists laid over it. */
function fromServer(input: LiveWorkInput, executions: readonly Execution[]): LiveAgentWorkItem[] {
  const { rooms, taskLiveById = {}, mainName = "Main" } = input;
  return executions.map((e) => {
    const evt = e.task != null ? taskLiveById[e.task] : undefined;
    const fresh = evt && !(Date.parse(evt.updatedAt) < Date.parse(e.updated));
    const listed: WorkState = e.state in RANK ? (e.state as WorkState) : "finished";
    const state: WorkState = !fresh
      ? listed
      : evt.status === "waiting"
        ? "waiting"
        : evt.status === "done"
          ? "finished"
          : evt.state === "running"
            ? "running"
            : listed;
    const stateChanged = Boolean(fresh && state !== listed);
    const pick = <T>(incoming: T | null | undefined, prev: T | null | undefined): T | null =>
      fresh && incoming !== undefined ? incoming : stateChanged ? null : (prev ?? null);
    return withState({
      id: e.id,
      taskId: e.task ?? null,
      sessionId: e.session ?? null,
      roomId: e.room,
      roomName: roomName(e.room, rooms, mainName),
      title: e.title,
      policy: e.policy,
      state,
      planDone: e.planTotal ? (e.planDone ?? 0) : null,
      planTotal: e.planTotal || null,
      step: (fresh ? (text(evt.planStep) ?? text(evt.doing)) : null) ?? text(e.step),
      place: text(e.place),
      since: e.since ?? null,
      updated: e.updated,
      workState: pick(evt?.workState, e.workState),
      threadGroup: pick(evt?.threadGroup, e.threadGroup),
      surface: pick(evt?.surface, e.surface),
      drawerLead: text(pick(evt?.drawerLead, e.drawerLead)),
      statusSummary: text(pick(evt?.statusSummary, e.statusSummary)),
    });
  });
}

/** All agent work going on, waiting on you or just finished: under way first, then waiting, then finished; newest first. */
export function collectAgentWork(input: LiveWorkInput, nowMs = Date.now()): LiveAgentWorkItem[] {
  const items = input.executions ? fromServer(input, input.executions) : buildWork(input, nowMs);
  return items.sort((a, b) => RANK[a.state] - RANK[b.state] || b.updated.localeCompare(a.updated));
}

/** Everything running right now, wherever it lives (the sidebar's pill). */
export function collectLiveAgentWork(input: LiveWorkInput, nowMs = Date.now()): LiveAgentWorkItem[] {
  return collectAgentWork(input, nowMs).filter((i) => i.running);
}

/**
 * A room's live agent work, for its island: running, waiting on you, or just finished — never the backlog of unstarted
 * or paused work. Running first, then waiting, then finished; newest first within each.
 */
export function collectRoomAgentThreads(roomId: number, input: LiveWorkInput, limit = 12, nowMs = Date.now()): RoomAgentThread[] {
  return collectAgentWork(input, nowMs)
    .filter((i) => i.roomId === roomId)
    .slice(0, limit);
}

/** A step as the pill shows it: a leading "Running:" adds nothing next to "1 working". */
function pillStep(step: string | null | undefined): string {
  return (step ?? "").replace(/^\s*running:/i, "").trim();
}

/** The label the pill shows: "2 working", or "1 working · <step>" when there is one. */
export function livePillLabel(items: readonly LiveAgentWorkItem[], maxStep = 28): string {
  if (items.length === 0) return "";
  if (items.length === 1) {
    const step = pillStep(items[0]?.step);
    if (step) return `1 working · ${step.length > maxStep ? `${step.slice(0, maxStep - 1).trimEnd()}…` : step}`;
  }
  return `${items.length} working`;
}

export function useLiveWorkInput(): LiveWorkInput {
  const issues = useWorkspace((s) => s.state?.issues ?? EMPTY_ISSUES);
  const sessions = useWorkspace((s) => s.state?.sessions ?? EMPTY_SESSIONS);
  const mySessions = useWorkspace((s) => s.state?.mySessions ?? EMPTY_SESSIONS);
  const executions = useWorkspace((s) => s.state?.executions ?? null);
  const rooms = useWorkspace((s) => s.state?.rooms ?? EMPTY_ROOMS);
  const taskThreads = useWorkspace((s) => s.state?.taskThreads ?? EMPTY_THREADS);
  const taskLiveById = useTasksState((s) => s.taskLiveById);
  const mainName = useWorkspace((s) => s.state?.emberName?.name?.trim() || "Main");
  return useMemo(
    () => ({ issues, sessions: [...sessions, ...mySessions], executions, rooms, taskThreads, taskLiveById, mainName }),
    [executions, issues, mainName, mySessions, rooms, sessions, taskLiveById, taskThreads],
  );
}

/** The agent work running right now, from the workspace state. */
export function useLiveAgentWork(): LiveAgentWorkItem[] {
  const input = useLiveWorkInput();
  return useMemo(() => collectLiveAgentWork(input), [input]);
}

/** A room's own live agent work, from the workspace state. */
export function useRoomAgentThreads(roomId: number): RoomAgentThread[] {
  const input = useLiveWorkInput();
  return useMemo(() => collectRoomAgentThreads(roomId, input), [input, roomId]);
}

/**
 * The room the open page belongs to in the sidebar: an assistant's task thread (or a run on a device) lives in its room;
 * the person's own tasks live in Tasks (null).
 */
export function navRoomOf(route: DesktopRoute, input: LiveWorkInput): number | null {
  if (route.kind === "extension" && route.routeId === TASKS_ROUTE_IDS.taskDetail) {
    const taskId = Number.parseInt(route.params?.taskId ?? "", 10);
    if (!Number.isFinite(taskId)) return null;
    const issue = input.issues.find((i) => i.id === taskId);
    if (!issue || issue.owner === "owner") return null;
    return input.executions?.find((e) => e.task === issue.id)?.room ?? agentTaskRoomId(issue, input.rooms, input.taskThreads);
  }
  if (route.kind === "extension" && route.routeId === TASKS_ROUTE_IDS.session) {
    const sessionId = route.params?.sessionId;
    if (!sessionId) return null;
    const listed = input.executions?.find((e) => e.session === sessionId)?.room;
    if (listed != null) return listed;
    const session = input.sessions.find((s) => s.id === sessionId);
    const room = session?.threadRoom ?? session?.room;
    return room ? hostRoomId(room, new Map(input.rooms.map((r) => [r.id, r]))) : null;
  }
  return null;
}

export function useNavRoom(): number | null {
  const route = useWorkspace((s) => s.route);
  const input = useLiveWorkInput();
  return useMemo(() => navRoomOf(route, input), [input, route]);
}
