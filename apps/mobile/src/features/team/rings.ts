import { OWNER, type AgentRow, type Decision, type Issue, type OpenSecondState, type RoomRow } from "@/api";
import { fitStoryLine, selectStoryTextSource, storyTitle } from "@opensecond/content-core/storyText";
import { assistantName } from "@/features/chat/channels";
import { hostRoom, threadRoomOf } from "@/features/liveWork/agentWork";
import { mainRoomOf } from "@/features/chat/rooms";
import { visible } from "@/features/approvals/model";
import { hasActiveRunner, planComplete } from "@/features/tasks/threadState";
import type { CastRole } from "@/theme/warm";
import { castRoleFor } from "@/ui/cast";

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

export interface TeammateRingSummary {
  agentId: string;
  name: string;
  role: CastRole;
  room: number;
  issues: readonly StoryIssue[];
  needsCount: number;
  movingCount: number;
  pausedCount: number;
  waitingCount: number;
  signature: string;
  spokenLabel: string;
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

/** Spoken label for screen readers so ring status never relies on color alone. */
export function ringAccessibilityLabel(name: string, counts: { needs: number; moving: number; paused?: number; waiting: number }): string {
  const parts: string[] = [];
  if (counts.needs > 0) parts.push(`${counts.needs} needs you`);
  if (counts.moving > 0) parts.push(`${counts.moving} working`);
  if ((counts.paused ?? 0) > 0) parts.push(`${counts.paused} paused`);
  if (counts.waiting > 0) parts.push(`${counts.waiting} up next`);
  if (parts.length === 0) return `${name}, no open issues`;
  return `${name}, ${parts.join(", ")}`;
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

  const rooms = state.rooms ?? [];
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

  const buckets = new Map<string, StoryIssue[]>();
  for (const id of meta.keys()) buckets.set(id, []);

  for (const issue of state.issues ?? []) {
    if (space !== null && issue.spaceId != null && issue.spaceId !== space) continue;
    const threadRoom = threadRoomOf(issue, state);
    const ringState = ringIssueStateOf(issue, gone, pendingApprovalTaskIds, liveRunningTaskIds, busyRooms, threadRoom);
    if (!ringState) continue;
    const agentId = resolveIssueAgentId(issue, agents, rooms, state);
    if (!agentId) continue;
    const info = meta.get(agentId) ?? meta.get("main")!;
    const bucketKey = meta.has(agentId) ? agentId : "main";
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
    buckets.get(bucketKey)!.push({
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
      chatRoom: threadRoom ?? issue.channelId ?? info.room,
      decision: issue.decision ?? null,
      options: ringState === "needs" ? optionListFor(issue) : [],
    });
  }

  for (const [agentId, info] of meta) {
    const issues = (buckets.get(agentId) ?? []).sort((a, b) => STORY_STATE_ORDER.indexOf(a.state) - STORY_STATE_ORDER.indexOf(b.state));
    const needsCount = issues.filter((i) => i.state === "needs").length;
    const movingCount = issues.filter((i) => i.state === "moving").length;
    const pausedCount = issues.filter((i) => i.state === "paused").length;
    const waitingCount = issues.filter((i) => i.state === "waiting").length;
    const signature = issues.map((i) => `${i.taskId}:${i.state}`).join("|");
    result.set(agentId, {
      agentId,
      name: info.name,
      role: info.role,
      room: info.room,
      issues,
      needsCount,
      movingCount,
      pausedCount,
      waitingCount,
      signature,
      spokenLabel: ringAccessibilityLabel(info.name, {
        needs: needsCount,
        moving: movingCount,
        paused: pausedCount,
        waiting: waitingCount,
      }),
    });
  }

  return result;
}
