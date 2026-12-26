import type {
  AgentRow,
  AnchorThread,
  Approval,
  AttentionSurface,
  ChatFile,
  ChatMsg,
  DelegationState,
  Execution,
  Issue,
  MessageBlock,
  OpenSecondState,
  PinnedMessage,
  PlanStep,
  RoomRow,
  RunnerSession,
  TaskLiveEvent,
  TaskPage,
  ThreadAssigneeKind,
  ThreadDetail,
  ThreadSummary,
} from "@/api/types.ts";
import { pausedIssueSummary, resolveIssueAgentId, ringIssueStateOf, ringLiveContextOf } from "@/features/issues/ringsModel.ts";
import { agentTaskRoomId } from "@/features/shell/liveAgentWork.ts";
import { applyTaskLiveOverlay } from "@/features/tasks/taskHierarchy.ts";
import { hasActiveRunner, threadState } from "@/features/tasks/threadState.ts";
import { resolveTaskThreadRoomId } from "./openThread.ts";
import type { RoomPreviewEdits, ThreadFilterMode } from "./roomSidebarStore.ts";

export type ThreadGroupKey = "waiting" | "working" | "paused" | "idle" | "resolved";

export interface ThreadPlanStepView {
  id: string | number;
  title: string;
  state: "done" | "doing" | "todo" | "blocked" | "skipped";
  linkLabel?: string;
  linkUrl?: string;
  note?: string | null;
}

export interface ThreadToolStepView {
  id: string;
  kind: "edit" | "command" | "running" | "info";
  label: string;
  detail?: string;
  added?: number;
  removed?: number;
  durationLabel?: string;
  passed?: boolean;
}

export interface ThreadMilestoneView {
  id: string;
  title: string;
  durationLabel?: string;
  steps: ThreadToolStepView[];
}

export interface ThreadDecisionView {
  question: string;
  context?: string | null;
  refLabel?: string | null;
  options: string[];
  approvalId?: number;
  approvalPayloadHash?: string;
}

export interface ThreadMessageRef {
  label: string;
  kind: "pr" | "file" | "link";
  url?: string;
  external?: boolean;
}

export interface ThreadMessageView {
  id: string;
  messageId?: number;
  mine: boolean;
  author: string;
  authorAgentId?: string | null;
  role?: string | null;
  place?: string | null;
  time: string;
  text: string;
  refs?: ThreadMessageRef[];
  blocks?: readonly MessageBlock[];
  queued?: boolean;
  files?: readonly ChatFile[];
}

export interface ChannelThreadItem {
  id: string;
  kind: "task" | "session" | "discussion";
  group: ThreadGroupKey;
  title: string;
  subtitle: string;
  taskId?: number | null;
  roomId?: number | null;
  sessionId?: string | null;
  parentRoomId: number;
  prNumber?: number | null;
  externalUrl?: string | null;
  planDone?: number | null;
  planTotal?: number | null;
  progressFraction?: number | null;
  unread?: boolean;
  updatedAt?: string | null;
  timeLabel: string;
  repliesCount: number;
  consensusSummary?: string | null;
  workerName?: string | null;
  workerPlace?: string | null;
  surface?: AttentionSurface | null;
  drawerLead?: string | null;
  /** The teammate it belongs to (an Agent id or name), drawn as its character of the cast. */
  teammate?: string | null;
  assigneeKind?: ThreadAssigneeKind | null;
  assigneeAgentId?: string | null;
  fenceToken?: number | null;
  delegationState?: DelegationState | null;
  fanoutGroupId?: string | null;
  budgetAllocatedCents?: number | null;
  budgetSpentCents?: number | null;
  planSteps?: ThreadPlanStepView[];
  planSummaryNote?: string | null;
  planDurationLabel?: string | null;
  milestones?: ThreadMilestoneView[];
  activeHeadline?: string | null;
  activeToolSteps?: ThreadToolStepView[];
  messages?: ThreadMessageView[];
  decision?: ThreadDecisionView | null;
}

export interface ChannelOutputItem {
  id: string;
  kind: "pr" | "image" | "file" | "html";
  title: string;
  url?: string;
  file?: ChatFile;
  updatedAt?: string | null;
  timeLabel: string;
}

export interface CollectThreadsInput {
  roomId: number;
  issues: readonly (Issue & Partial<TaskPage>)[];
  rooms: readonly RoomRow[];
  sessions: readonly RunnerSession[];
  executions?: readonly Execution[] | null;
  taskThreads?: readonly AnchorThread[] | null;
  roomMessages?: readonly ChatMsg[];
  taskLiveById?: Record<number, TaskLiveEvent>;
  extraTasks?: readonly (Issue & Partial<TaskPage>)[];
  extraSessions?: readonly RunnerSession[];
  canonicalThreads?: readonly ThreadSummary[] | null;
  edits?: RoomPreviewEdits;
  nowMs?: number;
}

/** Maps a canonical `ThreadSummary` DTO from `/api/threads` directly onto `ChannelThreadItem`. */
export function threadSummaryToChannelItem(summary: ThreadSummary, nowMs = Date.now()): ChannelThreadItem {
  const work = summary.work ?? null;
  const exec = summary.execution ?? null;
  const kind: ChannelThreadItem["kind"] = work ? "task" : exec?.sessionId ? "session" : "discussion";
  const group = canonicalGroup(summary.threadGroup) ?? statusToGroup(summary.status);
  const planDone = work?.plan?.done ?? work?.progress ?? null;
  const planTotal = work?.plan?.total ?? work?.total ?? null;
  const id = work ? `task:${work.taskId}` : `room:${summary.id}`;
  return {
    id,
    kind,
    group,
    title: summary.title,
    subtitle: summary.statusSummary || summary.lastMessage || summary.statusLabel,
    taskId: work?.taskId ?? null,
    roomId: summary.id,
    sessionId: exec?.sessionId ?? null,
    parentRoomId: summary.channelId,
    prNumber: extractPrNumber(summary.title, summary.statusSummary),
    planDone,
    planTotal,
    progressFraction: planTotal && planTotal > 0 ? Math.min(1, (planDone ?? 0) / planTotal) : null,
    unread: (summary.unread ?? 0) > 0 || summary.status === "needs_you",
    updatedAt: summary.updatedAt,
    timeLabel: formatRelativeShort(summary.updatedAt, nowMs),
    repliesCount: summary.replies ?? 0,
    workerName: exec?.worker ? "Coding Worker" : null,
    workerPlace: exec?.place ?? exec?.machine ?? null,
    surface: summary.surface ?? null,
    drawerLead: summary.drawerLead ?? null,
    teammate: summary.agentId ?? null,
    assigneeKind: summary.assigneeKind ?? null,
    assigneeAgentId: summary.assigneeAgentId ?? null,
    fenceToken: summary.fenceToken ?? null,
    delegationState: summary.delegationState ?? work?.delegationState ?? null,
    fanoutGroupId: summary.fanoutGroupId ?? work?.fanoutGroupId ?? null,
    budgetAllocatedCents: summary.budgetAllocatedCents ?? work?.budgetAllocatedCents ?? null,
    budgetSpentCents: summary.budgetSpentCents ?? work?.budgetSpentCents ?? null,
    decision: work?.decision
      ? {
          question: work.decision.question ?? "Decision needed",
          context: work.decision.context ?? null,
          options: (work.decision.options ?? []).length > 0 ? (work.decision.options ?? []) : ["Approve", "Request changes"],
        }
      : null,
  };
}

const PR_PATTERN = /\b(?:PR\s*)?#(\d{1,6})\b/i;

export function extractPrNumber(...sources: (string | null | undefined)[]): number | null {
  for (const src of sources) {
    if (!src) continue;
    const match = PR_PATTERN.exec(src);
    if (match?.[1]) {
      const n = Number.parseInt(match[1], 10);
      if (Number.isFinite(n) && n > 0) return n;
    }
  }
  return null;
}

export function formatRelativeShort(iso: string | null | undefined, nowMs = Date.now()): string {
  if (!iso) return "";
  const ms = Date.parse(iso);
  if (Number.isNaN(ms)) return "";
  const diffSec = Math.max(0, Math.floor((nowMs - ms) / 1000));
  if (diffSec < 60) return "now";
  const diffMin = Math.floor(diffSec / 60);
  if (diffMin < 60) return `${diffMin}m`;
  const diffHr = Math.floor(diffMin / 60);
  if (diffHr < 24) return `${diffHr}h`;
  return `${Math.floor(diffHr / 24)}d`;
}

export function formatRelativeAgo(iso: string | null | undefined, nowMs = Date.now()): string {
  const short = formatRelativeShort(iso, nowMs);
  if (!short) return "";
  return short === "now" ? "just now" : `${short} ago`;
}

export function normalizePlanStepState(state: string): ThreadPlanStepView["state"] {
  if (state === "done" || state === "doing" || state === "blocked" || state === "skipped") return state;
  return "todo";
}

export function planStepsToViews(steps: readonly PlanStep[] | null | undefined): ThreadPlanStepView[] {
  if (!steps || steps.length === 0) return [];
  return steps
    .filter((s) => s.parent == null)
    .map((s) => ({
      id: s.id,
      title: s.title,
      state: normalizePlanStepState(s.state),
      note: s.note ?? null,
      ...(s.link ? { linkLabel: linkLabelFromUrl(s.link), linkUrl: s.link } : {}),
    }));
}

function linkLabelFromUrl(url: string): string {
  const pr = extractPrNumber(url);
  if (pr != null) return `PR #${pr}`;
  if (/diff/i.test(url)) return "diff";
  if (/test|spec|check/i.test(url)) return "tests";
  const tail = url.split("/").filter(Boolean).pop();
  return tail ? tail.slice(0, 18) : "link";
}

function canonicalGroup(value: string | null | undefined): ThreadGroupKey | null {
  if (value === "waiting" || value === "working" || value === "paused" || value === "idle" || value === "resolved") return value;
  return null;
}

function taskGroup(issue: Issue, exec?: Execution, preferIssueLive = false): ThreadGroupKey {
  const canonical = preferIssueLive
    ? (canonicalGroup(issue.live?.threadGroup) ?? canonicalGroup(exec?.threadGroup))
    : (canonicalGroup(exec?.threadGroup) ?? canonicalGroup(issue.live?.threadGroup));
  if (canonical) return canonical;
  const ts = threadState(issue);
  if (issue.status === "done" || issue.status === "canceled" || issue.section === "done" || issue.section === "archived") {
    return "resolved";
  }
  if (ts.state === "waiting" || issue.status === "waiting" || issue.section === "needs_you" || issue.decision != null) {
    return "waiting";
  }
  if (exec && (exec.state === "running" || exec.state === "queued")) {
    return "working";
  }
  if (ts.state === "running" || (issue.live == null && issue.section === "running")) {
    return "working";
  }
  return "idle";
}

function sessionGroup(session: RunnerSession): ThreadGroupKey {
  const s = (session.status ?? "").toLowerCase();
  if (s === "waiting" || s === "asking") return "waiting";
  if (s === "running" || s === "working" || s === "active" || s === "queued") return "working";
  if (s === "done" || s === "completed" || s === "stopped" || s === "failed" || s === "error") return "resolved";
  return "idle";
}

function anchorGroup(anchor: Pick<AnchorThread, "status" | "live">): ThreadGroupKey {
  if (anchor.status === "waiting") return "waiting";
  if (anchor.status === "done" || anchor.status === "canceled") return "resolved";
  if (anchor.live === "running" || anchor.live === "queued") return "working";
  if (anchor.status === "working") return "paused";
  return "idle";
}

function applyEditsToThread(item: ChannelThreadItem, edits?: RoomPreviewEdits): ChannelThreadItem {
  if (!edits) return item;
  let next = item;
  const localReplies = edits.repliesByThread[item.id];
  if (localReplies?.length) {
    next = {
      ...next,
      repliesCount: next.repliesCount + localReplies.length,
      messages: [...(next.messages ?? []), ...localReplies.map((r) => ({ ...r }))],
    };
  }
  if (edits.stoppedThreadIds.includes(item.id) && next.group === "working") {
    next = { ...next, group: "idle", subtitle: "Stopped" };
  }
  if (edits.answeredDecisions[item.id] && next.group === "waiting") {
    next = { ...next, group: "resolved", decision: null, subtitle: edits.answeredDecisions[item.id]! };
  }
  if (edits.resolvedThreadIds.includes(item.id)) {
    next = { ...next, group: "resolved" };
  } else if (edits.reopenedThreadIds.includes(item.id) && next.group === "resolved") {
    next = { ...next, group: "idle" };
  }
  return next;
}

export function collectChannelThreads(input: CollectThreadsInput): ChannelThreadItem[] {
  const nowMs = input.nowMs ?? Date.now();
  const byId = new Map<string, ChannelThreadItem>();
  const coveredTaskIds = new Set<number>();
  const coveredRoomIds = new Set<number>();

  const execByTaskId = new Map<number, Execution>();
  const execBySessionId = new Map<string, Execution>();
  for (const exec of input.executions ?? []) {
    if (exec.task != null && !execByTaskId.has(exec.task)) execByTaskId.set(exec.task, exec);
    if (exec.session && !execBySessionId.has(exec.session)) execBySessionId.set(exec.session, exec);
  }

  // 0. Canonical threads hydrated from `/api/threads`.
  for (const summary of input.canonicalThreads ?? []) {
    if (summary.channelId !== input.roomId) continue;
    const item = threadSummaryToChannelItem(summary, nowMs);
    if (item.taskId != null) coveredTaskIds.add(item.taskId);
    coveredRoomIds.add(summary.id);
    if (item.sessionId) execBySessionId.delete(item.sessionId);
    byId.set(item.id, item);
  }

  // 1. Issues / tasks attached to this channel.
  const mergedIssues = new Map<number, Issue & Partial<TaskPage>>();
  for (const issue of input.issues) mergedIssues.set(issue.id, issue);
  for (const issue of input.extraTasks ?? []) mergedIssues.set(issue.id, issue);

  for (const raw of mergedIssues.values()) {
    const belongs =
      raw.channelId === input.roomId || (raw.channelId == null && agentTaskRoomId(raw, input.rooms, input.taskThreads) === input.roomId);
    if (!belongs) continue;
    const evt = input.taskLiveById?.[raw.id];
    const issue: Issue & Partial<TaskPage> = evt ? { ...raw, ...applyTaskLiveOverlay(raw, evt) } : raw;
    const exec = execByTaskId.get(issue.id);
    const preferIssueLive = Boolean(evt && exec && !(Date.parse(evt.updatedAt) < Date.parse(exec.updated)));
    const group = taskGroup(issue, exec, preferIssueLive);
    const planDone = issue.plan?.done ?? null;
    const planTotal = issue.plan?.total ?? null;
    const prNumber = extractPrNumber(issue.title, ...(issue.links ?? []).map((l) => `${l.ref} ${l.title ?? ""}`));
    const extLink = (issue.links ?? []).find((l) => /^https?:\/\//i.test(l.ref))?.ref ?? null;
    const activeLine = issue.live?.doing ?? exec?.step ?? null;
    const canonicalSummary = preferIssueLive
      ? issue.live?.statusSummary?.trim() || exec?.statusSummary?.trim() || null
      : exec?.statusSummary?.trim() || issue.live?.statusSummary?.trim() || null;
    const subtitle =
      canonicalSummary ??
      (group === "waiting"
        ? (issue.decision?.question ?? issue.action ?? issue.last ?? "Waiting for your decision")
        : group === "working"
          ? hasActiveRunner(issue) && !issue.live?.run
            ? (activeLine ?? "Working…")
            : planTotal && planTotal > 0 && (planDone ?? 0) >= planTotal
              ? [activeLine ?? "Working…", `${planDone}/${planTotal}`].filter(Boolean).join(" · ")
              : planTotal && planTotal > 0
                ? `Step ${Math.min((planDone ?? 0) + 1, planTotal)} of ${planTotal}${issue.plan?.current?.title ? ` · ${issue.plan.current.title}` : activeLine ? ` · ${activeLine}` : ""}`
                : (activeLine ?? issue.last ?? "Working…")
          : (issue.last ?? issue.action ?? (group === "resolved" ? "Completed" : "Ready")));
    coveredTaskIds.add(issue.id);
    if (issue.threadRoom != null) coveredRoomIds.add(issue.threadRoom);
    byId.set(`task:${issue.id}`, {
      id: `task:${issue.id}`,
      kind: "task",
      group,
      title: issue.title,
      subtitle,
      taskId: issue.id,
      roomId: issue.threadRoom ?? null,
      sessionId: issue.live?.run?.session ?? null,
      parentRoomId: input.roomId,
      prNumber,
      externalUrl: extLink,
      planDone,
      planTotal,
      progressFraction: planTotal && planTotal > 0 ? Math.min(1, (planDone ?? 0) / planTotal) : null,
      unread: group === "waiting",
      updatedAt: issue.updated,
      timeLabel: formatRelativeShort(issue.updated, nowMs),
      repliesCount: (issue.history ?? []).length,
      workerName: issue.live?.run?.worker ? "Coding Worker" : null,
      workerPlace: issue.live?.run?.place ?? issue.live?.run?.machine ?? null,
      surface: (preferIssueLive ? (issue.live?.surface ?? exec?.surface) : (exec?.surface ?? issue.live?.surface)) ?? null,
      drawerLead: (preferIssueLive ? (issue.live?.drawerLead ?? exec?.drawerLead) : (exec?.drawerLead ?? issue.live?.drawerLead)) ?? null,
      decision: issue.decision
        ? {
            question: issue.decision.question ?? "Decision needed",
            context: issue.decision.context ?? null,
            refLabel: prNumber != null ? `PR #${prNumber}` : null,
            options: (issue.decision.options ?? []).length > 0 ? (issue.decision.options ?? []) : ["Approve", "Request changes"],
          }
        : null,
    });
  }

  // 2. Child task threads & message-anchored threads.
  const anchorSources: AnchorThread[] = [...(input.taskThreads ?? [])];
  for (const msg of input.roomMessages ?? []) {
    if (msg.threads?.length) anchorSources.push(...msg.threads);
  }
  for (const t of anchorSources) {
    if (t.task > 0 && coveredTaskIds.has(t.task)) continue;
    if (t.task <= 0 && coveredRoomIds.has(t.room)) continue;
    const id = t.task > 0 ? `task:${t.task}` : `room:${t.room}`;
    if (byId.has(id)) continue;
    const group = canonicalGroup(t.threadGroup) ?? anchorGroup(t);
    const prNumber = extractPrNumber(t.title, t.live ?? null);
    const subtitle =
      t.statusSummary?.trim() ||
      t.live ||
      (t.planTotal && t.planTotal > 0
        ? `Step ${Math.min((t.planDone ?? 0) + 1, t.planTotal)} of ${t.planTotal}`
        : t.replies > 0
          ? `${t.replies} ${t.replies === 1 ? "reply" : "replies"}`
          : "Open thread");
    if (t.task > 0) coveredTaskIds.add(t.task);
    coveredRoomIds.add(t.room);
    byId.set(id, {
      id,
      kind: t.task > 0 ? "task" : "discussion",
      group,
      title: t.title,
      subtitle,
      taskId: t.task > 0 ? t.task : null,
      roomId: t.room,
      parentRoomId: input.roomId,
      prNumber,
      planDone: t.planDone ?? null,
      planTotal: t.planTotal ?? null,
      progressFraction: t.planTotal && t.planTotal > 0 ? Math.min(1, (t.planDone ?? 0) / t.planTotal) : null,
      unread: Boolean((t.unread ?? 0) > 0),
      updatedAt: t.lastAt ?? null,
      timeLabel: formatRelativeShort(t.lastAt ?? null, nowMs),
      repliesCount: t.replies,
      surface: t.surface ?? null,
      planSteps: [],
    });
  }

  // 3. Bounded child discussion rooms with no backing task.
  for (const room of input.rooms) {
    if (room.parent !== input.roomId || room.kind !== "bounded" || room.task != null) continue;
    if (coveredRoomIds.has(room.id)) continue;
    coveredRoomIds.add(room.id);
    byId.set(`room:${room.id}`, {
      id: `room:${room.id}`,
      kind: "discussion",
      group: room.needs > 0 ? "waiting" : room.busy ? "working" : "idle",
      title: room.name,
      subtitle: room.doing?.trim() || "Discussion thread",
      roomId: room.id,
      parentRoomId: input.roomId,
      unread: room.unread > 0,
      updatedAt: room.lastAt ?? null,
      timeLabel: formatRelativeShort(room.lastAt ?? null, nowMs),
      repliesCount: 0,
      planSteps: [],
    });
  }

  // 4. Coding sessions belonging to this room not already covered by a task.
  const allSessions = new Map<string, RunnerSession>();
  for (const s of [...input.sessions, ...(input.extraSessions ?? [])]) allSessions.set(s.id, s);
  for (const s of allSessions.values()) {
    const belongs = s.room === input.roomId || (s.threadRoom != null && coveredRoomIds.has(s.threadRoom));
    if (!belongs) continue;
    if ((s.tasks ?? []).some((taskId) => coveredTaskIds.has(taskId))) continue;
    const id = `session:${s.id}`;
    if (byId.has(id)) continue;
    const exec = execBySessionId.get(s.id);
    const group = canonicalGroup(exec?.threadGroup) ?? sessionGroup(s);
    const prNumber = extractPrNumber(s.title, s.branch ?? null);
    const updated = s.updatedAt ?? s.since ?? null;
    byId.set(id, {
      id,
      kind: "session",
      group,
      title: s.title?.trim() || s.branch?.trim() || "Coding session",
      subtitle:
        exec?.statusSummary?.trim() ||
        s.last?.trim() ||
        s.doing?.trim() ||
        (group === "working" ? "Running on device" : group === "waiting" ? "Waiting for input" : "Session"),
      sessionId: s.id,
      roomId: s.threadRoom ?? s.room ?? null,
      parentRoomId: input.roomId,
      prNumber,
      unread: group === "waiting",
      updatedAt: updated,
      timeLabel: formatRelativeShort(updated, nowMs),
      repliesCount: 0,
      workerName: "Coding Worker",
      workerPlace: s.place || s.machine || null,
      surface: exec?.surface ?? null,
      drawerLead: exec?.drawerLead ?? null,
    });
  }

  // 5. Optimistically created preview threads.
  for (const created of input.edits?.createdThreads ?? []) {
    byId.set(created.id, {
      id: created.id,
      kind: "discussion",
      group: "idle",
      title: created.title,
      subtitle: created.body || "New thread",
      parentRoomId: input.roomId,
      unread: false,
      updatedAt: created.createdAt,
      timeLabel: "now",
      repliesCount: created.body ? 1 : 0,
      planSteps: [],
      messages: created.body ? [{ id: `${created.id}-m1`, mine: true, author: "You", time: "now", text: created.body }] : [],
    });
  }

  return Array.from(byId.values()).map((item) => applyEditsToThread(item, input.edits));
}

export interface GroupedThreads {
  waiting: ChannelThreadItem[];
  working: ChannelThreadItem[];
  paused: ChannelThreadItem[];
  idle: ChannelThreadItem[];
  resolved: ChannelThreadItem[];
  activeCount: number;
  totalCount: number;
}

export function filterAndGroupThreads(items: readonly ChannelThreadItem[], query: string, filterMode: ThreadFilterMode): GroupedThreads {
  const q = query.trim().toLowerCase();
  const filtered = items.filter((item) => {
    if (filterMode !== "all" && item.group !== filterMode) return false;
    if (!q) return true;
    const prText = item.prNumber != null ? `pr ${item.prNumber} #${item.prNumber}` : "";
    return `${item.title} ${item.subtitle} ${prText} ${item.workerName ?? ""}`.toLowerCase().includes(q);
  });
  const waiting: ChannelThreadItem[] = [];
  const working: ChannelThreadItem[] = [];
  const paused: ChannelThreadItem[] = [];
  const idle: ChannelThreadItem[] = [];
  const resolved: ChannelThreadItem[] = [];
  for (const item of filtered) {
    if (item.group === "waiting") waiting.push(item);
    else if (item.group === "working") working.push(item);
    else if (item.group === "paused") paused.push(item);
    else if (item.group === "resolved") resolved.push(item);
    else idle.push(item);
  }
  const totalActive = items.filter((i) => i.group === "waiting" || i.group === "working").length;
  return {
    waiting,
    working,
    paused,
    idle,
    resolved,
    activeCount: totalActive,
    totalCount: items.length,
  };
}

export function collectChannelOutputs(
  messages: readonly ChatMsg[],
  pinned: readonly PinnedMessage[],
  issues: readonly Issue[],
  threads: readonly ChannelThreadItem[],
  sortMode: "edited" | "name",
  nowMs = Date.now(),
): ChannelOutputItem[] {
  const map = new Map<string, ChannelOutputItem>();

  for (const t of threads) {
    if (t.prNumber != null) {
      const key = `pr:${t.prNumber}`;
      if (!map.has(key)) {
        map.set(key, {
          id: key,
          kind: "pr",
          title: `PR #${t.prNumber} · ${t.title}`,
          url: t.externalUrl ?? undefined,
          updatedAt: t.updatedAt ?? null,
          timeLabel: formatRelativeAgo(t.updatedAt, nowMs),
        });
      }
    }
  }

  for (const msg of messages) {
    for (const file of msg.files ?? []) {
      const key = `file:${file.url || file.name}`;
      if (!map.has(key)) {
        const lower = file.name.toLowerCase();
        const kind: ChannelOutputItem["kind"] =
          lower.endsWith(".html") || lower.endsWith(".htm") ? "html" : file.kind === "image" ? "image" : "file";
        map.set(key, {
          id: key,
          kind,
          title: file.name,
          url: file.url,
          file,
          updatedAt: msg.at ?? null,
          timeLabel: formatRelativeAgo(msg.at, nowMs),
        });
      }
    }
    for (const ref of msg.refs ?? []) {
      if (ref.kind === "report" || ref.kind === "file" || ref.kind === "pr") {
        const key = `${ref.kind}:${ref.url || ref.label}`;
        if (!map.has(key)) {
          const isHtml = (ref.url ?? ref.label).toLowerCase().endsWith(".html");
          map.set(key, {
            id: key,
            kind: ref.kind === "pr" ? "pr" : isHtml ? "html" : "file",
            title: ref.title ?? ref.label,
            url: ref.url ?? undefined,
            updatedAt: msg.at ?? null,
            timeLabel: formatRelativeAgo(msg.at, nowMs),
          });
        }
      }
    }
  }

  for (const pin of pinned) {
    if (!pin.file) continue;
    const key = `file:${pin.file.url || pin.file.name}`;
    if (!map.has(key)) {
      map.set(key, {
        id: key,
        kind: pin.file.kind === "image" ? "image" : pin.file.name.toLowerCase().endsWith(".html") ? "html" : "file",
        title: pin.file.name,
        url: pin.file.url,
        file: pin.file,
        updatedAt: pin.pinnedAt,
        timeLabel: formatRelativeAgo(pin.pinnedAt, nowMs),
      });
    }
  }

  for (const issue of issues) {
    for (const art of issue.artifacts ?? []) {
      const key = `art:${art.id}`;
      if (!map.has(key)) {
        const lower = art.name.toLowerCase();
        const kind: ChannelOutputItem["kind"] =
          art.kind === "html" || lower.endsWith(".html") ? "html" : art.kind === "image" ? "image" : "file";
        map.set(key, {
          id: key,
          kind,
          title: art.name,
          url: art.url,
          file: { name: art.name, url: art.url, kind: kind === "image" ? "image" : "file" },
          updatedAt: art.at,
          timeLabel: formatRelativeAgo(art.at, nowMs),
        });
      }
    }
  }

  const list = Array.from(map.values());
  if (sortMode === "name") {
    return list.sort((a, b) => a.title.localeCompare(b.title));
  }
  return list.sort((a, b) => {
    const am = a.updatedAt ? Date.parse(a.updatedAt) : 0;
    const bm = b.updatedAt ? Date.parse(b.updatedAt) : 0;
    return bm - am;
  });
}

function statusToGroup(raw: string | null | undefined): ThreadGroupKey {
  const s = (raw ?? "").toLowerCase();
  if (s === "waiting" || s === "asking") return "waiting";
  if (s === "working" || s === "running" || s === "queued") return "working";
  if (s === "done" || s === "completed" || s === "canceled" || s === "stopped" || s === "failed") return "resolved";
  return "idle";
}

/** Synthesizes a minimal `ChannelThreadItem` stub so cross-room or archived threads mount and hydrate in `ThreadPane`. */
export function synthesizeActiveThread(
  threadId: string,
  hostRoomId: number,
  state: OpenSecondState | null | undefined,
): ChannelThreadItem | null {
  const base = { id: threadId, parentRoomId: hostRoomId, timeLabel: "", repliesCount: 0, planSteps: [] as ThreadPlanStepView[] };
  if (threadId.startsWith("task:")) {
    const taskId = Number.parseInt(threadId.slice(5), 10);
    if (!Number.isFinite(taskId) || taskId <= 0) return null;
    const issue = state?.issues?.find((i) => i.id === taskId);
    return {
      ...base,
      kind: "task",
      group: statusToGroup(issue?.status),
      title: issue?.title ?? `Thread #${taskId}`,
      subtitle: issue?.action ?? issue?.last ?? "",
      taskId,
      roomId: resolveTaskThreadRoomId(state, taskId),
      sessionId: issue?.live?.run?.session ?? null,
      planDone: issue?.plan?.done ?? null,
      planTotal: issue?.plan?.total ?? null,
      updatedAt: issue?.updated ?? null,
    };
  }
  if (threadId.startsWith("session:")) {
    const sessionId = threadId.slice(8).trim();
    if (!sessionId) return null;
    const session = [...(state?.sessions ?? []), ...(state?.mySessions ?? [])].find((s) => s.id === sessionId);
    return {
      ...base,
      kind: "session",
      group: statusToGroup(session?.status),
      title: session?.title?.trim() || session?.branch?.trim() || `Session ${sessionId}`,
      subtitle: session?.doing ?? session?.last ?? "",
      sessionId,
      roomId: session?.threadRoom ?? session?.room ?? hostRoomId,
      updatedAt: session?.updatedAt ?? null,
      workerName: "Coding Worker",
      workerPlace: session?.place ?? session?.machine ?? null,
    };
  }
  if (threadId.startsWith("room:") || threadId.startsWith("thread-")) {
    const raw = threadId.startsWith("room:") ? threadId.slice(5) : threadId.slice(7);
    const roomId = Number.parseInt(raw, 10);
    if (!Number.isFinite(roomId) || roomId <= 0) return null;
    const room = state?.rooms?.find((r) => r.id === roomId);
    return {
      ...base,
      kind: "discussion",
      group: room?.needs ? "waiting" : room?.busy ? "working" : "idle",
      title: room?.name ?? `Thread #${roomId}`,
      subtitle: room?.doing ?? "",
      roomId,
      updatedAt: room?.lastAt ?? null,
    };
  }
  return null;
}

/** Projects a canonical `ThreadDetail` payload onto the legacy `TaskPage` shape during the compat window. */
export function threadDetailToTaskPage(d: ThreadDetail): TaskPage | null {
  const w = d?.work;
  if (!w) return null;
  const x = d.execution;
  return {
    ...w,
    id: w.taskId,
    title: d.title,
    body: w.brief ?? null,
    status: w.taskStatus,
    priority: w.priority ?? 0,
    pid: w.project ?? null,
    project: null,
    today: !!w.today,
    updated: d.updatedAt,
    spaceId: d.spaceId,
    threadRoom: d.id,
    channelId: d.channelId,
    artifacts: d.artifacts ?? [],
    links: d.links ?? [],
    runs: d.runs ?? [],
    history: d.history ?? [],
    fullPlan: d.plan ?? undefined,
    subtasks: [],
    live: x
      ? {
          state: d.threadState,
          alarm: false,
          doing: x.doing ?? null,
          runner: x.runner ?? null,
          since: x.since ?? null,
          run: x.machine
            ? {
                machine: x.machine,
                place: x.place ?? null,
                thread: x.sessionId ?? d.handle,
                worker: !!x.worker,
                session: x.sessionId ?? null,
              }
            : null,
          workState: d.workState ?? null,
          threadState: d.threadState,
          threadGroup: d.threadGroup,
          surface: d.surface,
          drawerLead: d.drawerLead ?? null,
          statusLabel: d.statusLabel,
          statusSummary: d.statusSummary,
          threadStatus: d.status,
          executionActivity: d.activity,
        }
      : null,
  };
}

/** Collects every non-finding issue across the active Space for the Threads "All issues" tracker view. */
export function collectSpaceIssues(input: {
  spaceId: number | null;
  hasSharedSpaces: boolean;
  issues: readonly (Issue & Partial<TaskPage>)[];
  rooms: readonly RoomRow[];
  agents: readonly AgentRow[] | null | undefined;
  executions?: readonly Execution[] | null;
  approvals?: readonly Approval[] | null;
  taskLiveById?: Record<number, TaskLiveEvent>;
  nowMs?: number;
}): ChannelThreadItem[] {
  const nowMs = input.nowMs ?? Date.now();
  const agents = input.agents ?? [];
  const { pendingApprovalTaskIds, busyRooms, liveRunningTaskIds } = ringLiveContextOf(input);
  const items: ChannelThreadItem[] = [];

  for (const raw of input.issues) {
    if (raw.kind === "finding") continue;
    if (input.hasSharedSpaces && input.spaceId !== null && raw.spaceId != null && raw.spaceId !== input.spaceId) continue;
    const evt = input.taskLiveById?.[raw.id];
    const issue: Issue & Partial<TaskPage> = evt ? { ...raw, ...applyTaskLiveOverlay(raw, evt) } : raw;
    const ringState = ringIssueStateOf(issue, pendingApprovalTaskIds, liveRunningTaskIds, busyRooms, issue.threadRoom ?? null);
    const group: ThreadGroupKey =
      ringState === "needs"
        ? "waiting"
        : ringState === "moving"
          ? "working"
          : ringState === "paused"
            ? "paused"
            : ringState === "waiting"
              ? "idle"
              : "resolved";
    const resolvedAgentId = resolveIssueAgentId(issue, agents, input.rooms) ?? "main";
    const detail =
      group === "waiting"
        ? issue.decision?.question?.trim() || issue.action?.trim() || issue.body?.trim() || "Waiting for your decision"
        : group === "working"
          ? issue.live?.doing?.trim() || issue.plan?.current?.title?.trim() || issue.body?.trim() || "Working…"
          : group === "paused"
            ? pausedIssueSummary(issue)
            : group === "resolved"
              ? issue.last?.trim() || "Resolved"
              : issue.body?.trim() || issue.last?.trim() || "Up next";
    const subtitle = `${issue.key} · ${detail}`;
    items.push({
      id: `task:${issue.id}`,
      kind: "task",
      group,
      title: issue.title,
      subtitle,
      taskId: issue.id,
      roomId: issue.threadRoom ?? null,
      sessionId: issue.live?.run?.session ?? null,
      parentRoomId: issue.channelId ?? 1,
      prNumber: null,
      planDone: issue.plan?.done ?? null,
      planTotal: issue.plan?.total ?? null,
      progressFraction: issue.plan && issue.plan.total > 0 ? Math.min(1, issue.plan.done / issue.plan.total) : null,
      unread: group === "waiting",
      updatedAt: issue.updated,
      timeLabel: formatRelativeShort(issue.updated, nowMs),
      repliesCount: (issue.history ?? []).length,
      teammate: resolvedAgentId,
      assigneeAgentId: resolvedAgentId,
      decision: issue.decision
        ? {
            question: issue.decision.question ?? "Decision needed",
            context: issue.decision.context ?? null,
            options: (issue.decision.options ?? []).length > 0 ? (issue.decision.options ?? []) : ["Approve", "Request changes"],
          }
        : null,
    });
  }

  return items;
}
