import { storyLine } from "@opensecond/content-core/storyText";
import type { AgentRow, Approval, Execution, Issue, RoomRow, TaskArtifact, TaskLive, TaskLiveEvent, TaskState } from "@/api/types.ts";
import { agentDmRoomId, MAIN_AGENT_ID } from "@/features/shell/sidebarRooms.ts";

/** Bounded thread lifecycle state shared across Desktop thread UI. */
export type ThreadState = "running" | "waiting" | "ready" | "done" | "failed";

/** Quiet pill phases for bounded thread rows. */
export type ThreadPhaseKind = "running" | "waiting" | "ci" | "merging" | "blocked" | "ready" | "done";

export interface ThreadPhase {
  kind: ThreadPhaseKind;
  label: string;
  /** Optional progress fraction (0..1) for `In CI · 5/7`. */
  progress?: number;
}

export interface ThreadStatus {
  state: ThreadState;
  label: string;
  planDone: number;
  planTotal: number;
  complete: boolean;
}

export type ThreadRingState = "needs" | "moving" | "paused" | "waiting";

const FAILED_LIVE = new Set(["failed", "error", "crashed"]);

/** Classifies a bounded thread into one quiet phase pill. */
export function resolveThreadPhase(input: {
  group?: "waiting" | "working" | "paused" | "idle" | "resolved";
  state?: ThreadState;
  subtitle?: string | null;
  statusLabel?: string | null;
  progressFraction?: number | null;
}): ThreadPhase {
  const text = [input.statusLabel, input.subtitle].filter(Boolean).join(" ").trim();
  if (input.group === "resolved" || input.state === "done") {
    return { kind: "done", label: "Done" };
  }
  if (input.group === "waiting" || input.state === "waiting") {
    return { kind: "waiting", label: "Waiting for you" };
  }
  if (input.group === "paused") {
    return { kind: "ready", label: "Paused" };
  }
  if (input.state === "failed" || /\b(blocked|blocker|failed|failing|error|crashed)\b/i.test(text)) {
    return { kind: "blocked", label: "Blocked" };
  }
  if (/\bmerg(e|ing)\b/i.test(text)) {
    return { kind: "merging", label: "Merging…" };
  }
  if (/\bci\b|\bchecks?\b/i.test(text)) {
    const m = /(\d+)\s*\/\s*(\d+)/.exec(text);
    if (m) {
      const done = Number(m[1]);
      const total = Number(m[2]);
      const progress = total > 0 ? Math.max(0, Math.min(1, done / total)) : undefined;
      return { kind: "ci", label: `In CI · ${done}/${total}`, progress };
    }
    return { kind: "ci", label: "In CI", progress: input.progressFraction ?? undefined };
  }
  if (input.group === "working" || input.state === "running") {
    return { kind: "running", label: "Running" };
  }
  return { kind: "ready", label: input.statusLabel?.trim() || "Idle" };
}

/** Whether a work record currently has an attached live session or worker run. */
export function hasActiveRun(record: Pick<Issue, "live">): boolean {
  return Boolean(record.live?.run);
}

/** Whether a working record is actively carried by a watch or detached unit runner. */
export function hasActiveRunner(record: Pick<Issue, "status" | "live">): boolean {
  if (record.status !== "working") return false;
  if (record.live?.watch) return true;
  const r = record.live?.runner ?? "";
  if (r.startsWith("unit:") && r.length > 5) return true;
  return r.startsWith("watch:") && r.length > 6 && (record.live?.state === "running" || record.live?.state === "scheduled");
}

function canonicalThreadState(value: string | null | undefined): ThreadState | null {
  if (value === "running" || value === "waiting" || value === "ready" || value === "done" || value === "failed") return value;
  return null;
}

/** Derives canonical thread state from a bounded thread's live projection and status fields. */
export function threadState(record: Pick<Issue, "status" | "live" | "plan" | "section">): ThreadStatus {
  const planTotal = record.plan?.total ?? 0;
  const planDone = Math.min(record.plan?.done ?? 0, planTotal || Infinity);
  const complete = planTotal > 0 && planDone >= planTotal;
  const canonical = canonicalThreadState(record.live?.threadState);
  const liveState = record.live?.state ?? "";
  const open = record.status === "todo" || record.status === "working";
  const activeRun = hasActiveRun(record);
  const activeRunner = hasActiveRunner(record);

  let state: ThreadState;
  if (canonical) state = canonical;
  else if (record.status === "done") state = "done";
  else if (record.status === "canceled" || record.section === "archived") state = "done";
  else if (record.status === "waiting") state = "waiting";
  else if (activeRunner) state = "running";
  else if (open && (liveState === "running" || liveState === "queued") && (!complete || activeRun)) state = "running";
  else if (FAILED_LIVE.has(liveState)) state = "failed";
  else state = "ready";

  const canonicalLabel = record.live?.statusLabel?.trim();
  const label =
    canonicalLabel ||
    (state === "running"
      ? "Working"
      : state === "waiting"
        ? "Needs you"
        : state === "done"
          ? record.status === "canceled" || record.section === "archived"
            ? "Archived"
            : "Done"
          : state === "failed"
            ? "Failed"
            : complete
              ? "Ready for review"
              : "Not running");
  return { state, label, planDone, planTotal, complete };
}

function sectionFromLiveEvent(issue: Issue, evt: TaskLiveEvent, nextLive: TaskLive): TaskState {
  if (evt.status === "done") return "done";
  if (evt.status === "canceled") return "archived";
  if (evt.status === "waiting") return issue.agent ? "waiting_others" : "needs_you";
  if (evt.state === "running" || evt.state === "queued") return "running";
  if (evt.state === "holding" || evt.state === "held" || evt.state === "parked" || evt.state === "scheduled") {
    return "waiting_others";
  }
  if (nextLive.blocked || issue.plan?.blocker) return "blocked";
  if (evt.state === "stalled" || nextLive.idle) return "idle";
  return "not_started";
}

/** Applies a real-time live event overlay onto an issue snapshot, guarding against stale timestamps. */
export function applyTaskLiveOverlay(issue: Issue, evt?: TaskLiveEvent | null): Issue {
  if (!evt || evt.taskId !== issue.id) return issue;
  const issueUpdated = Date.parse(issue.updated);
  const evtUpdated = Date.parse(evt.updatedAt);
  if (Number.isFinite(issueUpdated) && Number.isFinite(evtUpdated) && issueUpdated > evtUpdated) {
    return issue;
  }

  const prevLive = issue.live;
  const isRunning = evt.state === "running";
  const stateChanged = evt.status !== issue.status || evt.state !== prevLive?.state;
  const pickCanonical = <T>(incoming: T | null | undefined, prev: T | null | undefined): T | null =>
    incoming !== undefined ? incoming : stateChanged ? null : (prev ?? null);
  const nextLive: TaskLive = {
    ...(prevLive ?? { alarm: false }),
    state: evt.state,
    alarm: prevLive?.alarm ?? false,
    doing: evt.doing !== undefined ? evt.doing : isRunning ? (prevLive?.doing ?? null) : null,
    idle: evt.idle !== undefined ? evt.idle : isRunning ? null : (prevLive?.idle ?? null),
    workState: pickCanonical(evt.workState, prevLive?.workState),
    threadState: pickCanonical(evt.threadState, prevLive?.threadState),
    threadGroup: pickCanonical(evt.threadGroup, prevLive?.threadGroup),
    surface: pickCanonical(evt.surface, prevLive?.surface),
    drawerLead: pickCanonical(evt.drawerLead, prevLive?.drawerLead),
    statusLabel: pickCanonical(evt.statusLabel, prevLive?.statusLabel),
    statusSummary: pickCanonical(evt.statusSummary, prevLive?.statusSummary),
  };

  const nextPlan =
    evt.planStep !== undefined
      ? evt.planStep
        ? {
            ...(issue.plan ?? { done: 0, total: 1 }),
            current: {
              id: issue.plan?.current?.id ?? 0,
              title: evt.planStep,
              state: "doing" as const,
            },
          }
        : issue.plan
          ? { ...issue.plan, current: null }
          : issue.plan
      : issue.plan;

  const updatedIssue: Issue = {
    ...issue,
    status: evt.status,
    live: nextLive,
    ...(nextPlan !== undefined ? { plan: nextPlan } : {}),
  };
  return {
    ...updatedIssue,
    section: sectionFromLiveEvent(updatedIssue, evt, nextLive),
  };
}

/** A run's log rather than an output: a "Browser log" note, a page capture, or a `.log` file. */
export function isLogArtifact(art: Pick<TaskArtifact, "name" | "caption">): boolean {
  const caption = art.caption ?? "";
  return (
    /\b(browser )?log\b/i.test(caption) ||
    /^opened https?:\/\//i.test(caption) ||
    /\.log$/i.test(art.name) ||
    /^[a-z]{1,5}-\d+\.md$/i.test(art.name)
  );
}

const IMAGE_NAME = /\.(png|jpe?g|gif|webp|svg|avif|heic)$/i;
const VIDEO_NAME = /\.(mp4|mov|webm|m4v)$/i;

/** Returns whether an output artifact is an image, video, or neither. */
export function mediaKind(art: Pick<TaskArtifact, "kind" | "name">): "image" | "video" | null {
  const kind = art.kind.toLowerCase();
  if (kind === "video" || kind.startsWith("video/") || VIDEO_NAME.test(art.name)) return "video";
  if (kind === "image" || kind.startsWith("image/") || IMAGE_NAME.test(art.name)) return "image";
  return null;
}

/** Splits bounded thread artifacts into HTML preview, media gallery items, files, X posts, and logs. */
export function splitOutputs(artifacts: readonly TaskArtifact[] | null | undefined) {
  const html: TaskArtifact[] = [];
  const media: TaskArtifact[] = [];
  const files: TaskArtifact[] = [];
  const x: TaskArtifact[] = [];
  const logs: TaskArtifact[] = [];
  for (const art of artifacts ?? []) {
    if (art.x) x.push(art);
    else if (isLogArtifact(art)) logs.push(art);
    else if (art.kind === "html" || /\.html?$/i.test(art.name)) html.push(art);
    else if (mediaKind(art)) media.push(art);
    else files.push(art);
  }
  return { preview: html[0] ?? null, media, files: [...html.slice(1), ...files], x, logs };
}

function isSystemStartFailure(issue: Issue): boolean {
  const action = issue.action?.toLowerCase() ?? "";
  const ctx = issue.decision?.context?.toLowerCase() ?? "";
  return action.includes("failed to start") || ctx.includes("worker start failed");
}

function planComplete(issue: Pick<Issue, "plan">): boolean {
  const total = issue.plan?.total ?? 0;
  return total > 0 && (issue.plan?.done ?? 0) >= total;
}

function hostRoom(roomId: number, byId: ReadonlyMap<number, RoomRow>): number {
  let id = roomId;
  for (let hops = 0; hops < 4; hops += 1) {
    const row = byId.get(id);
    if (!row?.task || row.parent == null) return id;
    id = row.parent;
  }
  return id;
}

/** Collects live execution, busy thread room, and pending approval sets for thread state classification. */
export function threadLiveContextOf(input: {
  rooms?: readonly RoomRow[] | null;
  executions?: readonly Execution[] | null;
  approvals?: readonly Approval[] | null;
}): { pendingApprovalTaskIds: Set<number>; busyRooms: Set<number>; liveRunningTaskIds: Set<number> } {
  const pendingApprovalTaskIds = new Set<number>();
  for (const a of input.approvals ?? []) {
    if (a.state === "pending" && a.waitsOnOwner && a.task != null) pendingApprovalTaskIds.add(a.task);
  }
  const busyRooms = new Set<number>();
  for (const r of input.rooms ?? []) if (r.busy) busyRooms.add(r.id);
  const liveRunningTaskIds = new Set<number>();
  for (const e of input.executions ?? []) {
    if (e.task != null && (e.state === "running" || e.state === "queued")) liveRunningTaskIds.add(e.task);
  }
  return { pendingApprovalTaskIds, busyRooms, liveRunningTaskIds };
}

/** Classifies a thread work item into active ring state for sidebar grouping. */
export function threadRingStateOf(
  issue: Issue,
  pendingApprovalTaskIds: ReadonlySet<number> = new Set(),
  liveRunningTaskIds?: ReadonlySet<number>,
  busyRooms?: ReadonlySet<number>,
  resolvedThreadRoom?: number | null,
): ThreadRingState | null {
  if (issue.kind === "finding" || issue.status === "done" || issue.status === "canceled" || issue.section === "archived") {
    return null;
  }
  if (
    !isSystemStartFailure(issue) &&
    (issue.status === "waiting" || issue.live?.state === "waiting" || pendingApprovalTaskIds.has(issue.id))
  ) {
    return "needs";
  }
  const threadRoom = resolvedThreadRoom ?? issue.threadRoom ?? null;
  const isRunning =
    (threadRoom != null && busyRooms?.has(threadRoom)) ||
    Boolean(liveRunningTaskIds?.has(issue.id)) ||
    hasActiveRunner(issue) ||
    (issue.live?.threadGroup != null
      ? issue.live.threadGroup === "working"
      : issue.live?.threadState != null
        ? issue.live.threadState === "running"
        : issue.live?.state === "running" || issue.live?.state === "queued"
          ? !planComplete(issue) || Boolean(issue.live?.run)
          : issue.live == null && issue.section === "running");
  if (isRunning) return "moving";
  if (issue.status === "working") return "paused";
  return "waiting";
}

/** Resolves the accountable agent id for a thread item. */
export function resolveThreadAgentId(issue: Issue, agents: readonly AgentRow[], rooms: readonly RoomRow[]): string | null {
  const explicit = issue.assigneeAgentId?.trim();
  if (explicit) return explicit;
  const agentHint = issue.agent?.trim().toLowerCase();
  if (agentHint) {
    const matched = agents.find((a) => a.id.toLowerCase() === agentHint || a.name.toLowerCase() === agentHint);
    if (matched) return matched.id;
  }
  const byId = new Map(rooms.map((r) => [r.id, r]));
  const candidateRoom =
    issue.threadRoom != null && byId.has(issue.threadRoom)
      ? hostRoom(issue.threadRoom, byId)
      : issue.channelId != null
        ? hostRoom(issue.channelId, byId)
        : null;
  if (candidateRoom != null) {
    const dmOwner = agents.find((a) => agentDmRoomId(a) === candidateRoom);
    if (dmOwner) return dmOwner.id;
  }
  return issue.owner === "assistant" ? MAIN_AGENT_ID : null;
}

/** Formats a calm subtitle for a paused thread with no active run. */
export function pausedThreadSummary(issue: Pick<Issue, "last" | "live">): string {
  return storyLine("paused", {
    waitingOn: issue.live?.waitingOn,
    last: issue.last,
    idleMessage: issue.live?.idle?.message,
  }).text;
}
