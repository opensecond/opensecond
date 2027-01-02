import { OWNER, type AgentRow, type Decision, type Issue, type OpenSecondState, type RoomRow } from "@/api";
import { fitStoryLine, selectStoryTextSource, storyTitle } from "@opensecond/content-core/storyText";
import { assistantName } from "@/features/chat/channels";
import { isTaskThread, mainRoomOf, splitAgentRooms } from "@/features/chat/rooms";
import { hasActiveRunner, planComplete } from "@/features/chat/threadSecondScreen";
import { visible } from "@/features/approvals/model";
import type { CastRole } from "@/theme/warm";
import { castRoleFor } from "@/ui/coreCast";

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

/** Ordered issue state displayed as ring segments around each teammate's face. */
export type RingIssueState = "needs" | "moving" | "paused" | "waiting";

export const RING_STATE_ORDER: readonly RingIssueState[] = ["needs", "moving", "paused", "waiting"];

/** Issue states supported by the story viewer (includes `done` for confirmation/finished stories). */
export type StoryIssueState = RingIssueState | "done";

const STORY_STATE_ORDER: readonly StoryIssueState[] = ["needs", "moving", "paused", "waiting", "done"];

export const MAX_RING_SEGMENTS = 12;

export interface StoryOption {
  label: string;
  choiceValue: string;
  recommended: boolean;
}

export interface StoryIssue {
  taskId: number;
  key: string;
  title: string;
  body: string;
  /** Full cleaned, non-brief candidate line so the story modal can re-fit it for the live font scale. */
  bodySource?: string;
  /** True when the cleaned source text exceeded the standard story line budget. */
  bodyCut?: boolean;
  state: StoryIssueState;
  teammateId: string;
  teammateName: string;
  role: CastRole;
  threadRoom: number | null;
  chatRoom: number;
  decision: Decision | null;
  options: readonly StoryOption[];
}

export interface IssueRingSummary {
  issues: readonly StoryIssue[];
  needsCount: number;
  movingCount: number;
  pausedCount: number;
  waitingCount: number;
  signature: string;
  spokenLabel: string;
}

export interface TeammateRingSummary extends IssueRingSummary {
  agentId: string;
  name: string;
  role: CastRole;
  room: number;
}

export interface GroupRingSummary extends IssueRingSummary {
  room: number;
  name: string;
  isIssues: boolean;
}

export interface RingArcSegment {
  state: RingIssueState;
  dashArray: string;
  dashOffset: number;
}

function isSystemStartFailure(issue: Issue): boolean {
  const action = issue.action?.toLowerCase() ?? "";
  const ctx = issue.decision?.context?.toLowerCase() ?? "";
  return action.includes("failed to start") || ctx.includes("worker start failed");
}

function optionListFor(issue: Issue): StoryOption[] {
  const decision = issue.decision;
  if (!decision) {
    return issue.status === "waiting" ? [{ label: "Done", choiceValue: "Done", recommended: true }] : [];
  }
  const rich = decision.choices ?? [];
  if (rich.length > 0) {
    return rich.map((choice, idx) => ({
      label: choice.title?.trim() || choice.label,
      choiceValue: choice.label,
      recommended: decision.recommend === idx,
    }));
  }
  const options = decision.options ?? [];
  if (options.length > 0) {
    return options.map((opt, idx) => ({
      label: opt,
      choiceValue: opt,
      recommended: decision.recommend === idx || (decision.recommend == null && idx === 0),
    }));
  }
  return [{ label: "Done", choiceValue: "Done", recommended: true }];
}

/**
 * Returns `true` only when an open issue genuinely has a live active run right now
 * (active runner session, worker, watch, detached unit, live execution, or busy thread room).
 * Never treats bare DB `status === "working"` as running.
 */
export function isIssueLiveRunning(
  issue: Pick<Issue, "id" | "status" | "live" | "plan" | "section" | "threadRoom">,
  liveRunningTaskIds?: ReadonlySet<number>,
  busyRooms?: ReadonlySet<number>,
  resolvedThreadRoom?: number | null,
): boolean {
  if (issue.status === "done" || issue.status === "canceled" || issue.section === "archived" || issue.status === "waiting") {
    return false;
  }
  const threadRoom = resolvedThreadRoom ?? issue.threadRoom ?? null;
  if (threadRoom != null && busyRooms?.has(threadRoom)) return true;
  if (liveRunningTaskIds?.has(issue.id)) return true;
  if (hasActiveRunner(issue)) return true;
  const live = issue.live;
  if (live?.threadGroup != null) return live.threadGroup === "working";
  if (live?.threadState != null) return live.threadState === "running";
  const liveState = live?.state;
  if (liveState === "running" || liveState === "queued") {
    return !planComplete(issue) || Boolean(live?.run);
  }
  if (live == null && issue.section === "running") return true;
  return false;
}

/**
 * Classifies an open, non-finding issue into a ring state, or `null` when it is closed,
 * archived, or excluded from rings.
 */
export function ringIssueStateOf(
  issue: Issue,
  gone: ReadonlySet<number>,
  pendingApprovalTaskIds: ReadonlySet<number> = new Set(),
  liveRunningTaskIds?: ReadonlySet<number>,
  busyRooms?: ReadonlySet<number>,
  resolvedThreadRoom?: number | null,
): RingIssueState | null {
  if (issue.kind === "finding" || issue.status === "done" || issue.status === "canceled" || issue.section === "archived") {
    return null;
  }
  if (
    !gone.has(issue.id) &&
    !isSystemStartFailure(issue) &&
    (issue.status === "waiting" || issue.live?.state === "waiting" || pendingApprovalTaskIds.has(issue.id))
  ) {
    return "needs";
  }
  if (isIssueLiveRunning(issue, liveRunningTaskIds, busyRooms, resolvedThreadRoom)) {
    return "moving";
  }
  if (issue.status === "working") {
    return "paused";
  }
  return "waiting";
}

/**
 * Attributes an issue to its accountable agent id:
 * 1. Explicit `issue.assigneeAgentId`
 * 2. Matching `issue.agent` to a configured agent by id or display name
 * 3. Hosting room / channel matching an agent's DM room
 * 4. Fallback to `"main"` for assistant-owned work.
 */
export function resolveIssueAgentId(
  issue: Issue,
  agents: readonly AgentRow[],
  rooms: readonly RoomRow[],
  state?: OpenSecondState,
): string | null {
  const explicit = issue.assigneeAgentId?.trim();
  if (explicit) return explicit;

  const agentHint = issue.agent?.trim().toLowerCase();
  if (agentHint) {
    const matched = agents.find((a) => a.id.toLowerCase() === agentHint || visible(a.name).toLowerCase() === agentHint);
    if (matched) return matched.id;
  }

  const byId = new Map(rooms.map((r) => [r.id, r]));
  const threadRoom = state ? threadRoomOf(issue, state) : (issue.threadRoom ?? null);
  const candidateRoom =
    threadRoom != null && byId.has(threadRoom)
      ? hostRoom(threadRoom, byId)
      : issue.channelId != null
        ? hostRoom(issue.channelId, byId)
        : null;
  if (candidateRoom != null) {
    const dmOwner = agents.find((a) => (a.dmRoomId ?? a.room) === candidateRoom);
    if (dmOwner) return dmOwner.id;
  }

  return issue.owner === "assistant" ? "main" : null;
}

/** Human-readable status summary shared by teammate and group ring accessibility labels. */
export function ringStatusText(counts: { needs: number; moving: number; paused?: number; waiting: number }): string {
  const parts: string[] = [];
  if (counts.needs > 0) parts.push(`${counts.needs} needs you`);
  if (counts.moving > 0) parts.push(`${counts.moving} working`);
  if ((counts.paused ?? 0) > 0) parts.push(`${counts.paused} paused`);
  if (counts.waiting > 0) parts.push(`${counts.waiting} up next`);
  return parts.length === 0 ? "no open issues" : parts.join(", ");
}

/** Spoken label for screen readers so ring status never relies on color alone. */
export function ringAccessibilityLabel(name: string, counts: { needs: number; moving: number; paused?: number; waiting: number }): string {
  return `${name}, ${ringStatusText(counts)}`;
}

/** Caps ring segments at `MAX_RING_SEGMENTS` while preserving at least one segment per active state. */
export function compressRingStates(states: readonly RingIssueState[], max = MAX_RING_SEGMENTS): RingIssueState[] {
  const sorted = [...states].sort((a, b) => RING_STATE_ORDER.indexOf(a) - RING_STATE_ORDER.indexOf(b));
  if (sorted.length <= max) return sorted;

  const counts: Record<RingIssueState, number> = { needs: 0, moving: 0, paused: 0, waiting: 0 };
  for (const s of sorted) counts[s] += 1;

  const present = RING_STATE_ORDER.filter((s) => counts[s] > 0);
  const alloc: Record<RingIssueState, number> = { needs: 0, moving: 0, paused: 0, waiting: 0 };
  let remaining = max;
  for (const s of present) {
    alloc[s] = 1;
    remaining -= 1;
  }
  const extraTotal = present.reduce((sum, s) => sum + Math.max(0, counts[s] - 1), 0);
  if (extraTotal > 0 && remaining > 0) {
    let distributed = 0;
    for (const s of present) {
      const share = Math.floor(((counts[s] - 1) / extraTotal) * remaining);
      alloc[s] += share;
      distributed += share;
    }
    let leftover = remaining - distributed;
    for (const s of present) {
      while (leftover > 0 && alloc[s] < counts[s]) {
        alloc[s] += 1;
        leftover -= 1;
      }
    }
  }
  const result: RingIssueState[] = [];
  for (const s of present) {
    for (let i = 0; i < alloc[s]; i += 1) result.push(s);
  }
  return result;
}

/** Computes SVG circle `strokeDasharray` and `strokeDashoffset` segments for the avatar ring. */
export function ringArcSegments(states: readonly RingIssueState[], radius: number): RingArcSegment[] {
  const shown = compressRingStates(states);
  const count = shown.length;
  if (count === 0) return [];
  const circumference = 2 * Math.PI * radius;
  if (count === 1) {
    return [{ state: shown[0]!, dashArray: `${circumference} ${circumference}`, dashOffset: 0 }];
  }
  const slice = circumference / count;
  const gap = Math.min(radius * 0.27, slice * 0.35);
  const dashLen = Math.max(2, slice - gap);
  return shown.map((state, index) => ({
    state,
    dashArray: `${dashLen} ${circumference}`,
    dashOffset: -(index * slice + gap / 2),
  }));
}

interface RingContext {
  rooms: readonly RoomRow[];
  roomsById: Map<number, RoomRow>;
  agents: readonly AgentRow[];
  mainRoom: number;
  pendingApprovalTaskIds: Set<number>;
  busyRooms: Set<number>;
  liveRunningTaskIds: Set<number>;
  meta: Map<string, { name: string; role: CastRole; room: number }>;
}

function collectRingContext(state: OpenSecondState): RingContext {
  const rooms = state.rooms ?? [];
  const roomsById = new Map(rooms.map((r) => [r.id, r]));
  const agents = state.agents ?? [];
  const mainRoom = mainRoomOf(rooms, agents) ?? 1;
  const leadName = assistantName(state);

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

  const meta = new Map<string, { name: string; role: CastRole; room: number }>();
  meta.set("main", { name: leadName, role: "lead", room: mainRoom });
  for (const agent of agents) {
    if (agent.id === "main") continue;
    const agentRoom = agent.dmRoomId ?? agent.room;
    if (agentRoom == null) continue;
    meta.set(agent.id, {
      name: visible(agent.name),
      role: castRoleFor({ id: agent.id, name: agent.name }),
      room: agentRoom,
    });
  }

  return { rooms, roomsById, agents, mainRoom, pendingApprovalTaskIds, busyRooms, liveRunningTaskIds, meta };
}

function toStoryIssue(
  issue: Issue,
  ringState: RingIssueState,
  bucketKey: string,
  info: { name: string; role: CastRole; room: number },
  threadRoom: number | null,
  fallbackRoom?: number | null,
): StoryIssue {
  const bodySource = selectStoryTextSource(ringState, {
    question: issue.decision?.question,
    action: issue.action,
    planCurrentTitle: issue.plan?.current?.title,
    waitingOn: issue.live?.waitingOn,
    statusSummary: issue.live?.statusSummary,
    idleMessage: issue.live?.idle?.message,
    last: issue.last,
    body: issue.body,
    isPersonal: issue.owner === OWNER,
  });
  const fitted = fitStoryLine(ringState, bodySource, 1);
  return {
    taskId: issue.id,
    key: issue.key,
    title: storyTitle(issue.title),
    body: fitted.text,
    bodySource,
    bodyCut: fitted.cut,
    state: ringState,
    teammateId: bucketKey,
    teammateName: info.name,
    role: info.role,
    threadRoom,
    chatRoom: threadRoom ?? issue.channelId ?? fallbackRoom ?? info.room,
    decision: issue.decision ?? null,
    options: ringState === "needs" ? optionListFor(issue) : [],
  };
}

function finalizeRingIssues(name: string, rawIssues: readonly StoryIssue[]): IssueRingSummary {
  const issues = [...rawIssues].sort((a, b) => STORY_STATE_ORDER.indexOf(a.state) - STORY_STATE_ORDER.indexOf(b.state));
  const needsCount = issues.filter((i) => i.state === "needs").length;
  const movingCount = issues.filter((i) => i.state === "moving").length;
  const pausedCount = issues.filter((i) => i.state === "paused").length;
  const waitingCount = issues.filter((i) => i.state === "waiting").length;
  const signature = issues.map((i) => `${i.taskId}:${i.state}`).join("|");
  return {
    issues,
    needsCount,
    movingCount,
    pausedCount,
    waitingCount,
    signature,
    spokenLabel: ringAccessibilityLabel(name, {
      needs: needsCount,
      moving: movingCount,
      paused: pausedCount,
      waiting: waitingCount,
    }),
  };
}

function isIssuesChannelRoom(room: Pick<RoomRow, "name" | "task" | "kind">): boolean {
  if (room.task != null || room.kind === "direct") return false;
  return room.name.trim().toLowerCase() === "issues";
}

/**
 * Builds per-teammate ring summaries from existing `state.issues`, `state.agents`, and
 * `state.approvals` — zero duplicate client store.
 */
export function buildTeammateRings(
  state: OpenSecondState | undefined,
  gone: ReadonlySet<number>,
  space: number | null = null,
): Map<string, TeammateRingSummary> {
  const result = new Map<string, TeammateRingSummary>();
  if (!state) return result;

  const ctx = collectRingContext(state);
  const buckets = new Map<string, StoryIssue[]>();
  for (const id of ctx.meta.keys()) buckets.set(id, []);

  for (const issue of state.issues ?? []) {
    if (space !== null && issue.spaceId != null && issue.spaceId !== space) continue;
    const threadRoom = threadRoomOf(issue, state);
    const ringState = ringIssueStateOf(issue, gone, ctx.pendingApprovalTaskIds, ctx.liveRunningTaskIds, ctx.busyRooms, threadRoom);
    if (!ringState) continue;
    const agentId = resolveIssueAgentId(issue, ctx.agents, ctx.rooms, state);
    if (!agentId) continue;
    const info = ctx.meta.get(agentId) ?? ctx.meta.get("main")!;
    const bucketKey = ctx.meta.has(agentId) ? agentId : "main";
    buckets.get(bucketKey)!.push(toStoryIssue(issue, ringState, bucketKey, info, threadRoom));
  }

  for (const [agentId, info] of ctx.meta) {
    result.set(agentId, {
      agentId,
      name: info.name,
      role: info.role,
      room: info.room,
      ...finalizeRingIssues(info.name, buckets.get(agentId) ?? []),
    });
  }

  return result;
}

/**
 * Builds per-group ring summaries from existing `state.issues`, attributing each open issue to its
 * hosting group room (via thread room, `channelId`, or matching project `pid`) and aggregating
 * Space-scoped open issues onto each Space's `# issues` tracker channel.
 */
export function buildGroupRings(
  state: OpenSecondState | undefined,
  gone: ReadonlySet<number>,
  space: number | null = null,
): Map<number, GroupRingSummary> {
  const result = new Map<number, GroupRingSummary>();
  if (!state) return result;

  const ctx = collectRingContext(state);
  const split = splitAgentRooms(ctx.rooms, ctx.agents);
  const groupRooms = split.rooms.filter((r) => r.id !== ctx.mainRoom && !isTaskThread(r));

  const buckets = new Map<number, StoryIssue[]>();
  const issuesRooms: RoomRow[] = [];
  for (const room of groupRooms) {
    buckets.set(room.id, []);
    if (isIssuesChannelRoom(room)) issuesRooms.push(room);
  }

  const projectRoomByPid = new Map<number, number>();
  for (const room of groupRooms) {
    if (room.project != null && !projectRoomByPid.has(room.project)) {
      projectRoomByPid.set(room.project, room.id);
    }
  }

  for (const issue of state.issues ?? []) {
    const threadRoom = threadRoomOf(issue, state);
    const issueHostRoom =
      threadRoom != null && ctx.roomsById.has(threadRoom)
        ? hostRoom(threadRoom, ctx.roomsById)
        : issue.channelId != null
          ? ctx.roomsById.has(issue.channelId)
            ? hostRoom(issue.channelId, ctx.roomsById)
            : issue.channelId
          : issue.pid != null
            ? (projectRoomByPid.get(issue.pid) ?? null)
            : null;
    const issueSpace = issue.spaceId ?? (issueHostRoom != null ? (ctx.roomsById.get(issueHostRoom)?.space ?? null) : null);
    if (space !== null && issueSpace != null && issueSpace !== space) continue;

    const ringState = ringIssueStateOf(issue, gone, ctx.pendingApprovalTaskIds, ctx.liveRunningTaskIds, ctx.busyRooms, threadRoom);
    if (!ringState) continue;

    const agentId = resolveIssueAgentId(issue, ctx.agents, ctx.rooms, state) ?? "main";
    const info = ctx.meta.get(agentId) ?? ctx.meta.get("main")!;
    const bucketKey = ctx.meta.has(agentId) ? agentId : "main";
    const story = toStoryIssue(issue, ringState, bucketKey, info, threadRoom, issueHostRoom);

    if (issueHostRoom != null && buckets.has(issueHostRoom)) {
      const target = ctx.roomsById.get(issueHostRoom);
      if (target && !isIssuesChannelRoom(target)) {
        buckets.get(issueHostRoom)!.push(story);
      }
    }

    for (const tracker of issuesRooms) {
      if (tracker.space == null || issueSpace == null || tracker.space === issueSpace) {
        buckets.get(tracker.id)!.push(story);
      }
    }
  }

  for (const room of groupRooms) {
    result.set(room.id, {
      room: room.id,
      name: room.name,
      isIssues: isIssuesChannelRoom(room),
      ...finalizeRingIssues(room.name, buckets.get(room.id) ?? []),
    });
  }

  return result;
}
