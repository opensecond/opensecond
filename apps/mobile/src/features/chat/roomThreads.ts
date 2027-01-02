import {
  ASSISTANT,
  type AnchorThread,
  type AttentionSurface,
  type CanonicalThreadGroup,
  type Issue,
  type OpenSecondState,
  type RoomRow,
  type TaskStatus,
} from "@/api";
import { parseInstant } from "@/format/time";
import { visible } from "@/features/approvals/model";
import { resolveIssueAgentId, ringIssueStateOf } from "@/features/team/rings";
import type { CastRole } from "@/theme/warm";
import { castRoleFor } from "@/ui/coreCast";
import { plainText } from "@/ui/markdownParse";
import { hasActiveRunner, isLogArtifact, planComplete, threadState } from "./threadSecondScreen";

const FINISHED_MS = 30 * 60_000;
const SYSTEM_TRACE_RE =
  /^(created\b|plan\b|ticked\b|step\b|started\b|stopped\b|run\b|moved\b|linked\b|branched\b|parked\b|archived\b|reopened\b|renamed\b|re-?checked\b|now (to do|todo|working|waiting|done|canceled|cancelled|archived)\b)/i;

function isSystemMomentText(text: string): boolean {
  const trimmed = text.trim();
  return trimmed === "" || SYSTEM_TRACE_RE.test(trimmed);
}

function hostRoom(roomId: number, roomsById: ReadonlyMap<number, RoomRow>): number {
  let cur = roomId;
  const seen = new Set<number>();
  while (!seen.has(cur)) {
    seen.add(cur);
    const row = roomsById.get(cur);
    if (!row || row.task == null || row.parent == null) break;
    cur = row.parent;
  }
  return cur;
}

function threadRoomOf(issue: Pick<Issue, "id" | "threadRoom">, state: OpenSecondState): number | null {
  if (issue.threadRoom != null) return issue.threadRoom;
  const fromAnchor = state.taskThreads?.find((t) => t.task === issue.id)?.room;
  if (fromAnchor != null) return fromAnchor;
  return state.rooms?.find((r) => r.task === issue.id)?.id ?? null;
}

function taskRoom(issue: Pick<Issue, "id" | "pid" | "channelId" | "threadRoom">, state: OpenSecondState): number | null {
  const rooms = state.rooms ?? [];
  const byId = new Map(rooms.map((r) => [r.id, r]));
  const tr = threadRoomOf(issue, state);
  if (tr != null && byId.has(tr)) return hostRoom(tr, byId);
  if (issue.channelId != null && byId.has(issue.channelId)) return hostRoom(issue.channelId, byId);
  if (issue.pid != null) {
    const proj = rooms.find((r) => r.project === issue.pid && r.task == null);
    if (proj) return proj.id;
  }
  return rooms.find((r) => r.project == null && r.task == null && r.kind !== "direct")?.id ?? rooms[0]?.id ?? null;
}

// A room's threads, as its Threads page lists them: the agent work going on there now (whatever runs it: a worker, a coding
// session on a device, your own session; ADR 0044's one list, only this room's), then every other thread that sits in the
// room, at rest or closed. Never the backlog: a task nobody opened a thread on isn't one.

export interface RoomThread {
  /** `task:<id>`, or `session:<id>` for a session no task covers. */
  id: string;
  /** Its task, when it is one. */
  task: number | null;
  /** The session doing it, when one is. */
  session: string | null;
  key: string;
  title: string;
  status: TaskStatus;
  /** `guarded`, `coding` or `direct`. */
  policy: string;
  /** Running now. */
  running: boolean;
  /** Waiting on you. */
  waiting: boolean;
  /** Just finished: ready for your review, or done in the last half hour. */
  finished: boolean;
  /** What it is on now: the plan's current step, else its session's live line. */
  step: string | null;
  planDone: number | null;
  planTotal: number | null;
  /** The device it runs on, in words. */
  place: string | null;
  /** The thread room to open, when the task has one. */
  threadRoom: number | null;
  lastAt: Date | null;
  threadGroup?: CanonicalThreadGroup | null;
  surface?: AttentionSurface | null;
  drawerLead?: string | null;
  statusSummary?: string | null;
}

/**
 * The live agent work of `room` (its tasks' threads, the tasks of its project, sessions working there): running first,
 * then waiting on you, then just finished, newest first in each.
 */
export function roomThreads(state: OpenSecondState | undefined, room: number, now: Date = new Date()): RoomThread[] {
  if (!state) return [];
  const issues = state.issues ?? [];
  const issueById = new Map(issues.map((i) => [i.id, i]));
  const roomsById = new Map((state.rooms ?? []).map((r) => [r.id, r]));
  const out: RoomThread[] = [];
  const seen = new Set<string>();

  for (const exec of state.executions ?? []) {
    const id = exec.id || (exec.task != null ? `task:${exec.task}` : exec.session ? `session:${exec.session}` : "");
    if (!id || seen.has(id)) continue;
    const targetRoom = exec.threadId != null && roomsById.has(exec.threadId) ? hostRoom(exec.threadId, roomsById) : exec.room;
    if (targetRoom !== room) continue;
    const running = exec.state === "running" || exec.state === "queued";
    const waiting = exec.state === "waiting";
    const updated = parseInstant(exec.updated);
    const finished =
      exec.state === "finished" || (!running && !waiting && updated != null && now.getTime() - updated.getTime() <= FINISHED_MS);
    if (!running && !waiting && !finished) continue;
    seen.add(id);
    const linkedIssue = exec.task != null && id.startsWith("task:") ? issueById.get(exec.task) : undefined;
    out.push({
      id,
      task: exec.task ?? null,
      session: exec.session ?? null,
      key: linkedIssue?.key ?? exec.session ?? id,
      title: exec.title || linkedIssue?.title || "Thread",
      status: linkedIssue?.status ?? (waiting ? "waiting" : "working"),
      policy: exec.policy ?? "guarded",
      running,
      waiting,
      finished,
      step: exec.step ?? null,
      planDone: exec.planDone ?? linkedIssue?.plan?.done ?? null,
      planTotal: exec.planTotal ?? linkedIssue?.plan?.total ?? null,
      place: exec.place ?? exec.machine ?? null,
      threadRoom: exec.threadId && exec.threadId !== room ? exec.threadId : null,
      lastAt: updated,
      threadGroup: exec.threadGroup ?? linkedIssue?.live?.threadGroup ?? null,
      surface: exec.surface ?? linkedIssue?.live?.surface ?? null,
      drawerLead: exec.drawerLead ?? linkedIssue?.live?.drawerLead ?? null,
      statusSummary: exec.statusSummary ?? linkedIssue?.live?.statusSummary ?? null,
    });
  }

  for (const issue of issues) {
    if (issue.kind === "finding") continue;
    const id = `task:${issue.id}`;
    if (seen.has(id)) continue;
    const host = taskRoom(issue, state);
    if (host !== room) continue;
    const tr = threadRoomOf(issue, state);
    const st = threadState(issue);
    const updated = parseInstant(issue.updated);
    const recentDone = issue.status === "done" && updated != null && now.getTime() - updated.getTime() <= FINISHED_MS;
    const finished = recentDone || (planComplete(issue) && issue.status !== "done" && issue.status !== "canceled");
    const running = st === "running";
    const waiting = st === "waiting" && issue.owner === ASSISTANT;
    if (!running && !waiting && !finished) continue;
    seen.add(id);
    out.push({
      id,
      task: issue.id,
      session: issue.live?.run?.session ?? null,
      key: issue.key,
      title: issue.title,
      status: issue.status,
      policy: issue.live?.run?.worker ? "guarded" : "coding",
      running,
      waiting,
      finished,
      step: issue.live?.doing ?? issue.plan?.current?.title ?? null,
      planDone: issue.plan?.done ?? null,
      planTotal: issue.plan?.total ?? null,
      place: issue.live?.run?.machine ?? null,
      threadRoom: tr === room ? null : tr,
      lastAt: updated,
      threadGroup: issue.live?.threadGroup ?? null,
      surface: issue.live?.surface ?? null,
      drawerLead: issue.live?.drawerLead ?? null,
      statusSummary: issue.live?.statusSummary ?? null,
    });
  }

  const rank = (t: RoomThread) => (t.running ? 0 : t.waiting ? 1 : 2);
  return out.sort((a, b) => rank(a) - rank(b) || (b.lastAt?.getTime() ?? 0) - (a.lastAt?.getTime() ?? 0));
}

/**
 * A live thread's conversational line: leads with live/waiting status,
 * omits zeroed 0/N checklist counts, and keeps real progress quiet at the end.
 */
export function roomThreadSummary(
  t: Pick<RoomThread, "planDone" | "planTotal" | "waiting" | "running" | "step" | "status"> &
    Partial<Pick<RoomThread, "place" | "policy" | "statusSummary">>,
): string {
  const canonical = t.statusSummary?.trim();
  if (canonical) return canonical;
  const done = t.planDone ?? 0;
  const progress = t.planTotal && done > 0 ? `${done}/${t.planTotal}` : null;
  const words = t.waiting
    ? "Waiting for your reply"
    : t.running
      ? (t.step ?? "Working")
      : t.status === "done"
        ? "Done"
        : "Ready for review";
  const where = t.place && t.policy && t.policy !== "guarded" ? t.place : null;
  return [words, progress, where].filter(Boolean).join(" · ");
}

/** The sections of the Threads page, in its order. */
export type ThreadGroup = "working" | "waiting" | "paused" | "idle" | "resolved";

export const THREAD_GROUPS: readonly { key: ThreadGroup; label: string; collapsed: boolean }[] = [
  { key: "working", label: "Working", collapsed: false },
  { key: "waiting", label: "Waiting on you", collapsed: false },
  { key: "paused", label: "Paused", collapsed: false },
  { key: "idle", label: "Idle", collapsed: false },
  // What is closed stays out of the way until you ask for it.
  { key: "resolved", label: "Resolved", collapsed: true },
];

/** Section order for the `# issues` All issues tracker: Waiting on you leads. */
export const ISSUES_THREAD_GROUPS: readonly { key: ThreadGroup; label: string; collapsed: boolean }[] = [
  { key: "waiting", label: "Waiting on you", collapsed: false },
  { key: "working", label: "Working", collapsed: false },
  { key: "paused", label: "Paused", collapsed: false },
  { key: "idle", label: "Up next", collapsed: false },
  { key: "resolved", label: "Resolved", collapsed: true },
];

/** A thread as a row of the Threads page. */
export interface ListedThread extends RoomThread {
  group: ThreadGroup;
  /** Its second line: the live step, what it asks of you, or its latest word. */
  line: string;
  /** How many files and links it produced, its run logs left out. */
  artifacts: number;
  /** Optional teammate avatar drawn on the right in `# issues` All issues view. */
  assigneeRole?: CastRole | null;
  assigneeName?: string | null;
}

/** One line of plain words out of a note's markdown; null when nothing is left. */
function oneLine(text: string | null | undefined): string | null {
  const words = plainText((text ?? "").replace(/\s+/g, " "))
    .replace(/^\s*(#{1,6}|[-*>]|\d+\.)\s+/, "")
    .trim();
  return words === "" ? null : words;
}

/** The last thing said on a task, unless it is only the system's own bookkeeping ("Moved to working"). */
function lastWord(issue: Issue | undefined): string | null {
  const last = issue?.last;
  return last && !isSystemMomentText(last) ? oneLine(last) : null;
}

function canonicalGroup(value: string | null | undefined): ThreadGroup | null {
  if (value === "working" || value === "waiting" || value === "paused" || value === "idle" || value === "resolved") return value;
  return null;
}

/**
 * Where a thread stands: trusts the canonical server-computed `threadGroup` when present,
 * falling back to local rules only for older servers.
 */
function groupOf(t: RoomThread, issue: Issue | undefined): ThreadGroup {
  const canonical = canonicalGroup(t.threadGroup) ?? canonicalGroup(issue?.live?.threadGroup);
  if (canonical) return canonical;
  if (t.waiting) return "waiting";
  if (issue ? isClosed(issue) : t.status === "done" || t.status === "canceled") return "resolved";
  if (t.running) return "working";
  // A session with no task has nothing to review: once it ends, it is over.
  return t.finished && t.task === null ? "resolved" : "idle";
}

function isClosed(issue: Issue): boolean {
  return issue.status === "done" || issue.status === "canceled" || issue.section === "archived";
}

function lineOf(t: RoomThread, group: ThreadGroup, issue: Issue | undefined, replies: number): string {
  const canonical = oneLine(t.statusSummary) ?? oneLine(issue?.live?.statusSummary);
  if (canonical) return canonical;
  if (group === "waiting")
    return oneLine(issue?.action) ?? oneLine(issue?.decision?.question) ?? oneLine(t.step) ?? "Waiting for your reply";
  if (group === "working") return roomThreadSummary({ ...t, step: oneLine(t.step) });
  const said = lastWord(issue);
  if (said) return said;
  if (group === "resolved") return t.status === "canceled" ? "Canceled" : issue?.section === "archived" ? "Archived" : "Done";
  if (t.finished || (issue && planComplete(issue))) return "Ready for review";
  if (t.step) return `Next: ${oneLine(t.step) ?? t.step}`;
  return replies > 0 ? `${replies} ${replies === 1 ? "reply" : "replies"}` : "Not started";
}

/** The later of two times, either of them missing. */
function later(a: Date | null, b: Date | null): Date | null {
  return a && b ? (a > b ? a : b) : (a ?? b);
}

/** A thread at rest or closed, from its summary, its task, or both (a task closed long ago leaves the state's list). */
function restingThread(anchor: AnchorThread | undefined, issue: Issue | undefined, threadRoom: number): RoomThread | null {
  const task = anchor?.task ?? issue?.id;
  if (task === undefined) return null;
  const status = issue?.status ?? anchor?.status ?? "todo";
  const complete = issue ? planComplete(issue) : Boolean(anchor?.planTotal) && (anchor?.planDone ?? 0) >= (anchor?.planTotal ?? 0);
  const plan = issue?.plan && issue.plan.total > 0 ? issue.plan : null;
  return {
    id: `task:${task}`,
    task,
    session: null,
    key: issue?.key ?? anchor?.key ?? "",
    title: issue?.title ?? anchor?.title ?? "",
    status,
    policy: "guarded",
    // A sub-thread the live list folds into its parent still says what it is doing.
    running: issue ? threadState(issue) === "running" : anchor?.live === "running" && !complete,
    waiting: status === "waiting" && (issue === undefined || issue.owner === ASSISTANT),
    finished: complete && status !== "done" && status !== "canceled",
    step:
      issue && hasActiveRunner(issue)
        ? (issue.live?.doing ?? plan?.current?.title ?? null)
        : (plan?.current?.title ?? issue?.live?.doing ?? null),
    planDone: plan?.done ?? anchor?.planDone ?? null,
    planTotal: plan?.total ?? (anchor?.planTotal || null),
    place: null,
    threadRoom,
    lastAt: null,
    threadGroup: issue?.live?.threadGroup ?? anchor?.threadGroup ?? null,
    surface: issue?.live?.surface ?? anchor?.surface ?? null,
    drawerLead: issue?.live?.drawerLead ?? null,
    statusSummary: issue?.live?.statusSummary ?? anchor?.statusSummary ?? null,
  };
}

/** Every thread of `room`, the newest first: its live agent work, then the threads at rest and the closed ones. */
export function listedThreads(state: OpenSecondState | undefined, room: number, now: Date = new Date()): ListedThread[] {
  if (!state) return [];
  const issues = new Map((state.issues ?? []).map((t) => [t.id, t]));
  const anchors = new Map((state.taskThreads ?? []).map((t) => [t.task, t]));
  const threads = roomThreads(state, room, now);
  const live = new Set(threads.map((t) => t.id));
  // Each thread room once, with its task: from the threads' own list, else (an older server) from the tasks'.
  const rooms = new Map<number, number>();
  for (const t of anchors.values()) rooms.set(t.task, t.room);
  for (const t of issues.values()) if (t.threadRoom != null && !rooms.has(t.id)) rooms.set(t.id, t.threadRoom);
  const rows = new Map((state.rooms ?? []).map((r) => [r.id, r]));
  for (const [task, threadRoom] of rooms) {
    const issue = issues.get(task);
    if (live.has(`task:${task}`) || issue?.kind === "finding") continue;
    const host = rows.has(threadRoom) ? hostRoom(threadRoom, rows) : issue ? taskRoom(issue, state) : null;
    // A thread opened on the room itself isn't in it.
    if (host !== room || threadRoom === room) continue;
    const thread = restingThread(anchors.get(task), issue, threadRoom);
    if (thread) threads.push(thread);
  }
  return threads
    .map((t): ListedThread => {
      const issue = t.task === null || !t.id.startsWith("task:") ? undefined : issues.get(t.task);
      const anchor = t.task === null ? undefined : anchors.get(t.task);
      const status = issue?.status ?? (t.id.startsWith("task:") ? anchor?.status : undefined) ?? t.status;
      const known = { ...t, status };
      const group = groupOf(known, issue);
      return {
        ...known,
        group,
        line: lineOf(known, group, issue, anchor?.replies ?? 0),
        artifacts: (issue?.artifacts ?? []).filter((a) => !isLogArtifact(a)).length,
        lastAt: later(t.lastAt, later(parseInstant(issue?.updated), parseInstant(anchor?.lastAt))),
      };
    })
    .sort((a, b) => (b.lastAt?.getTime() ?? 0) - (a.lastAt?.getTime() ?? 0));
}

/** A section of the Threads page: never an empty one. */
export interface ThreadSection {
  key: ThreadGroup;
  label: string;
  /** Folded until you open it. */
  collapsed: boolean;
  threads: ListedThread[];
}

/** The threads whose title or line has every word of `query`; all of them for an empty one. */
export function searchThreads(threads: readonly ListedThread[], query: string): ListedThread[] {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  return threads.filter((t) => {
    const text = `${t.title} ${t.line}`.toLowerCase();
    return words.every((w) => text.includes(w));
  });
}

/**
 * Every issue visible in a Space, backing the `All issues` view on the existing Threads page.
 * Reads directly from `state.issues` with zero second store.
 */
export function listedSpaceIssues(state: OpenSecondState | undefined, spaceId: number | null, gone: ReadonlySet<number>): ListedThread[] {
  if (!state) return [];
  const agents = state.agents ?? [];
  const rooms = state.rooms ?? [];
  const pendingApprovalTaskIds = new Set<number>();
  for (const approval of state.approvals ?? []) {
    if (approval.state === "pending" && approval.waitsOnOwner && approval.task != null) {
      pendingApprovalTaskIds.add(approval.task);
    }
  }
  const busyRooms = new Set<number>(rooms.filter((r) => r.busy).map((r) => r.id));
  const liveRunningTaskIds = new Set<number>(
    (state.executions ?? []).filter((e) => e.task != null && (e.state === "running" || e.state === "queued")).map((e) => e.task!),
  );
  const rows: ListedThread[] = [];
  for (const issue of state.issues ?? []) {
    if (issue.kind === "finding") continue;
    if (spaceId !== null && issue.spaceId != null && issue.spaceId !== spaceId) continue;
    const closed = isClosed(issue);
    const threadRoom = threadRoomOf(issue, state);
    const ringState = closed ? null : ringIssueStateOf(issue, gone, pendingApprovalTaskIds, liveRunningTaskIds, busyRooms, threadRoom);
    const group: ThreadGroup = closed
      ? "resolved"
      : ringState === "needs"
        ? "waiting"
        : ringState === "moving"
          ? "working"
          : ringState === "paused"
            ? "paused"
            : "idle";
    const assigneeId = resolveIssueAgentId(issue, agents, rooms, state);
    const assigneeAgent = assigneeId ? agents.find((a) => a.id === assigneeId) : undefined;
    const assigneeName = assigneeAgent ? visible(assigneeAgent.name) : assigneeId === "main" ? "Main" : (issue.agent ?? null);
    const assigneeRole: CastRole | null = assigneeId
      ? assigneeId === "main"
        ? "lead"
        : castRoleFor({ id: assigneeId, name: assigneeName ?? assigneeId })
      : null;
    const pausedNote = issue.live?.waitingOn?.trim()
      ? `waiting on ${issue.live.waitingOn.trim()}`
      : (lastWord(issue) ?? oneLine(issue.live?.idle?.message) ?? "no active run");
    const line =
      group === "waiting"
        ? (oneLine(issue.decision?.question) ?? oneLine(issue.action) ?? `${issue.key} · needs you`)
        : group === "working"
          ? (oneLine(issue.live?.doing) ?? oneLine(issue.plan?.current?.title) ?? `${issue.key} · working`)
          : group === "paused"
            ? `Paused · ${pausedNote}`
            : group === "resolved"
              ? issue.status === "canceled"
                ? "Canceled"
                : issue.section === "archived"
                  ? "Archived"
                  : "Done"
              : (lastWord(issue) ?? oneLine(issue.body) ?? `${issue.key} · up next`);
    rows.push({
      id: `task:${issue.id}`,
      task: issue.id,
      session: null,
      key: issue.key,
      title: issue.title,
      status: issue.status,
      policy: "guarded",
      running: group === "working",
      waiting: group === "waiting",
      finished: group === "resolved",
      step: issue.live?.doing ?? issue.plan?.current?.title ?? null,
      planDone: issue.plan?.done ?? null,
      planTotal: issue.plan?.total ?? null,
      place: null,
      threadRoom,
      lastAt: parseInstant(issue.updated),
      group,
      line,
      artifacts: (issue.artifacts ?? []).filter((a) => !isLogArtifact(a)).length,
      assigneeRole,
      assigneeName,
    });
  }
  return rows.sort((a, b) => (b.lastAt?.getTime() ?? 0) - (a.lastAt?.getTime() ?? 0));
}

/** The threads in the page's sections: Working, Waiting on you, Idle, then Resolved, only those that have any. */
export function threadSections(
  threads: readonly ListedThread[],
  groups: readonly { key: ThreadGroup; label: string; collapsed: boolean }[] = THREAD_GROUPS,
): ThreadSection[] {
  return groups.map((g) => ({ ...g, threads: threads.filter((t) => t.group === g.key) })).filter((g) => g.threads.length > 0);
}

/** The Threads button's dot: amber when a thread waits on you, blue while one works, none at rest. */
export function threadsTone(threads: readonly ListedThread[]): "waiting" | "working" | "idle" {
  if (threads.some((t) => t.group === "waiting")) return "waiting";
  if (threads.some((t) => t.group === "working")) return "working";
  return "idle";
}

/** How long ago a thread last moved, in as little as it takes: "now", "2m", "1h", "2d", "5w", "1y". */
export function threadAge(at: Date | null, now: Date = new Date()): string | null {
  if (!at) return null;
  const minutes = Math.floor((now.getTime() - at.getTime()) / 60_000);
  if (minutes < 1) return "now";
  if (minutes < 60) return `${minutes}m`;
  const hours = Math.floor(minutes / 60);
  if (hours < 24) return `${hours}h`;
  const days = Math.floor(hours / 24);
  if (days < 14) return `${days}d`;
  return days < 365 ? `${Math.floor(days / 7)}w` : `${Math.floor(days / 365)}y`;
}

/** The artifact pill's words. */
export function artifactLabel(count: number): string {
  return `${count} ${count === 1 ? "artifact" : "artifacts"}`;
}
