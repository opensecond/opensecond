// License: PolyForm-Noncommercial-1.0.0

import type {
  AssignmentRole,
  ClosureKind,
  IssuesBoardColumns,
  ProofCheckView,
  ProofSummary,
  ThreadSummary,
  WorkAssignment,
  WorkEvidenceView,
  WorkItemChildView,
  WorkItemDetail,
  WorkItemSummary,
  WorkKind,
  WorkStatus,
} from "@opensecond/api-types";
import type { MirrorThreadRecord } from "./mappers";

const MS_PER_DAY = 86_400_000;

/** Default trailing window (days) shown in the board `Done` column. */
export const DEFAULT_DONE_WINDOW_DAYS = 14;

/** Canonical machine-readable reason when every required child item was canceled. */
export const ALL_REQUIRED_CHILDREN_CANCELED_REASON = "all_required_children_canceled";

export type ThreadLike = MirrorThreadRecord | ThreadSummary;

export interface ProjectIssuesBoardOptions {
  spaceId?: number;
  includeBacklog?: boolean;
  doneWindowDays?: number;
  nowMs?: number;
}

export interface ProjectedIssuesBoard {
  spaceId: number | null;
  doneWindowDays: number;
  needsYou: WorkItemSummary[];
  columns: IssuesBoardColumns;
  olderDone: WorkItemSummary[];
  olderDoneCount: number;
  canceled: WorkItemSummary[];
  canceledCount: number;
}

export interface WorkItemSearchQuery {
  spaceId?: number;
  query?: string;
  stages?: readonly WorkStatus[];
  workKinds?: readonly WorkKind[];
  topLevelOnly?: boolean;
  assigneeAgentId?: string;
  includeCanceled?: boolean;
  includeOlderDone?: boolean;
  olderDoneOnly?: boolean;
  doneWindowDays?: number;
  nowMs?: number;
}

export interface WorkItemSearchHit {
  threadId: number;
  spaceId: number | null;
  title: string;
  updatedAt: string;
  workItem: WorkItemSummary;
  isOlderDone: boolean;
}

export interface DerivedDodProgress {
  requiredTotal: number;
  requiredPassed: number;
  requiredWaived: number;
  requiredSatisfied: number;
  requiredFailed: number;
  requiredPending: number;
  childrenRequiredTotal: number;
  childrenDone: number;
  childrenCanceled: number;
  childrenOpen: number;
  hasAnyRequiredGate: boolean;
  allRequiredChildrenCanceled: boolean;
  isVerifiedSatisfied: boolean;
  requiresManualClose: boolean;
  completionFraction: number;
  nextMissingProof: string | null;
}

export interface ProjectedFinishLineChild {
  child: WorkItemChildView;
  startsAfterKeys: string[];
  handoffNote: string | null;
  isCanceled: boolean;
  isOptional: boolean;
  isDone: boolean;
  dodProgress: DerivedDodProgress;
}

export interface ProjectedFinishLine {
  children: ProjectedFinishLineChild[];
  requiredTotal: number;
  requiredDone: number;
  requiredCanceled: number;
  optionalTotal: number;
  allRequiredCanceled: boolean;
}

export interface DerivedWorkItemAssignees {
  lead: WorkAssignment | null;
  helpers: WorkAssignment[];
  contributors: WorkAssignment[];
  reviewers: WorkAssignment[];
  approvers: WorkAssignment[];
  all: WorkAssignment[];
  leadAgentId: string | null;
  isHumanLead: boolean;
  hasAgentLead: boolean;
  participantAgentIds: string[];
}

export type CompletionTickKind = "green" | "grey" | "none";

export interface DerivedDoneState {
  isDone: boolean;
  closureKind: ClosureKind | null;
  tickKind: CompletionTickKind;
  isVerifiedDone: boolean;
  isManualDone: boolean;
  firstDoneAt: string | null;
  isShipped: boolean;
  canRevertBeforeShip: boolean;
  buildChipLabel: string | null;
  shippedLabel: string | null;
  hasRegression: boolean;
  isOlderDone: boolean;
  hasVerifiedExternalPr: boolean;
  mergeQueueLabel: string | null;
}

const STAGE_ORDER: Record<WorkStatus, number> = {
  done: 0,
  in_review: 1,
  working: 2,
  todo: 3,
  backlog: 4,
  canceled: 5,
};

const HELPER_ROLE_ORDER: Record<AssignmentRole, number> = {
  lead: 0,
  contributor: 1,
  reviewer: 2,
  approver: 3,
};

function isMirrorThreadRecord(input: ThreadLike): input is MirrorThreadRecord {
  return "summary" in input && "serverId" in input;
}

function isWorkItemSummaryObject(input: ThreadLike | WorkItemSummary): input is WorkItemSummary {
  return "workKind" in input && "stage" in input && "proofSummary" in input && !("handle" in input) && !("serverId" in input);
}

function isWorkItemDetailObject(input: WorkItemSummary | WorkItemDetail | ProofSummary): input is WorkItemDetail {
  return "evidence" in input && Array.isArray(input.evidence) && "proofChecks" in input && Array.isArray(input.proofChecks);
}

function isProofSummaryObject(input: WorkItemSummary | WorkItemDetail | ProofSummary): input is ProofSummary {
  return "requiredTotal" in input && !("stage" in input);
}

function unwrapThreadSummary(input: ThreadLike): ThreadSummary {
  return isMirrorThreadRecord(input) ? input.summary : input;
}

function getSpaceId(input: ThreadLike): number | null {
  if (isMirrorThreadRecord(input)) {
    return input.spaceId ?? input.summary.spaceId ?? null;
  }
  return input.spaceId ?? null;
}

function getTitle(input: ThreadLike): string {
  if (isMirrorThreadRecord(input)) {
    return input.title || input.summary.title;
  }
  return input.title;
}

function getUpdatedAt(input: ThreadLike): string {
  if (isMirrorThreadRecord(input)) {
    return input.updatedAt || input.summary.lastAt || input.summary.updatedAt || input.summary.createdAt;
  }
  return input.lastAt ?? input.updatedAt ?? input.createdAt;
}

function parseTimestampMs(raw: string | null | undefined): number | null {
  if (!raw) return null;
  const parsed = Date.parse(raw);
  return Number.isFinite(parsed) ? parsed : null;
}

function resolveDoneCutoffMs(doneWindowDays: number, nowMs: number): number {
  const days = Math.max(0, doneWindowDays);
  return nowMs - days * MS_PER_DAY;
}

function resolveCompletionTimestampMs(item: WorkItemSummary, fallbackMs: number): number {
  return parseTimestampMs(item.firstDoneAt) ?? parseTimestampMs(item.latestStatusEvent?.at) ?? fallbackMs;
}

function formatOrdinal(n: number): string {
  const mod100 = n % 100;
  if (mod100 >= 11 && mod100 <= 13) return `${n}th`;
  switch (n % 10) {
    case 1:
      return `${n}st`;
    case 2:
      return `${n}nd`;
    case 3:
      return `${n}rd`;
    default:
      return `${n}th`;
  }
}

function deriveNextMissingProofFromSummary(proof: ProofSummary): string | null {
  const explicit = proof.nextMissingProof?.trim();
  if (explicit) return explicit;
  if (proof.requiredFailed > 0) {
    return `${proof.requiredFailed} failed ${proof.requiredFailed === 1 ? "check" : "checks"}`;
  }
  const openChildren = Math.max(0, proof.childrenRequiredTotal - proof.childrenDone - proof.childrenCanceled);
  if (openChildren > 0) {
    return `${openChildren} of ${proof.childrenRequiredTotal} items open`;
  }
  const pendingChecks = Math.max(0, proof.requiredTotal - proof.requiredPassed - proof.requiredWaived - proof.requiredFailed);
  if (pendingChecks > 0) {
    return `${pendingChecks} pending ${pendingChecks === 1 ? "check" : "checks"}`;
  }
  return null;
}

function summarizeChecksAsProof(checks: readonly ProofCheckView[]): ProofSummary {
  let requiredTotal = 0;
  let requiredPassed = 0;
  let requiredFailed = 0;
  let requiredWaived = 0;
  for (const check of checks) {
    if (!check.required) continue;
    requiredTotal += 1;
    switch (check.status) {
      case "passed":
        requiredPassed += 1;
        break;
      case "failed":
        requiredFailed += 1;
        break;
      case "waived":
        requiredWaived += 1;
        break;
      case "pending":
        break;
    }
  }
  return {
    requiredTotal,
    requiredPassed,
    requiredFailed,
    requiredWaived,
    childrenRequiredTotal: 0,
    childrenDone: 0,
    childrenCanceled: 0,
    nextMissingProof: null,
  };
}

function compareByUpdatedDescThenIdDesc(
  a: { updatedAtMs: number; threadId: number },
  b: { updatedAtMs: number; threadId: number },
): number {
  if (b.updatedAtMs !== a.updatedAtMs) return b.updatedAtMs - a.updatedAtMs;
  return b.threadId - a.threadId;
}

function latestVerifiedExternalPr(evidence: readonly WorkEvidenceView[]): WorkEvidenceView | null {
  let best: WorkEvidenceView | null = null;
  let bestTs = -Infinity;
  for (const ev of evidence) {
    if (ev.kind !== "pr" || ev.trustLevel !== "verified_external" || !ev.pr) continue;
    const ts = parseTimestampMs(ev.observedAt) ?? 0;
    if (!best || ts > bestTs || (ts === bestTs && ev.id > best.id)) {
      best = ev;
      bestTs = ts;
    }
  }
  return best;
}

/** Deterministic tie-break rank for finish-line rows: `done -> in_review -> working -> todo -> backlog -> canceled`. */
export function finishLineStageRank(stage: WorkStatus): number {
  return STAGE_ORDER[stage] ?? 5;
}

/** Extracts a `WorkItemSummary` from a `MirrorThreadRecord`, `ThreadSummary`, or `WorkItemSummary`. */
export function extractWorkItemSummary(input: ThreadLike | WorkItemSummary): WorkItemSummary | null {
  if (isWorkItemSummaryObject(input)) return input;
  const summary = unwrapThreadSummary(input);
  return summary.workItem ?? null;
}

/**
 * Returns `true` iff `input` is a top-level board issue (`workKind === "issue"` and `parentThreadId == null`).
 * Always inspects `ThreadSummary.parentThreadId` rather than `MirrorThreadRecord.parentRoomId`, because
 * `parent_room_id` falls back to `channelId` for top-level issues hosted inside `# issues`.
 */
export function isTopLevelBoardIssue(input: ThreadLike): boolean {
  const summary = unwrapThreadSummary(input);
  const workItem = summary.workItem;
  return workItem?.workKind === "issue" && summary.parentThreadId == null;
}

/** Projects top-level board issues into `needsYou`, active columns, bounded `done`, `olderDone`, and `canceled`. */
export function projectIssuesBoard(threads: readonly ThreadLike[], options: ProjectIssuesBoardOptions = {}): ProjectedIssuesBoard {
  const spaceId = options.spaceId ?? null;
  const includeBacklog = options.includeBacklog === true;
  const doneWindowDays = options.doneWindowDays ?? DEFAULT_DONE_WINDOW_DAYS;
  const nowMs = options.nowMs ?? Date.now();
  const cutoffMs = resolveDoneCutoffMs(doneWindowDays, nowMs);

  const candidates: Array<{ workItem: WorkItemSummary; updatedAtMs: number; threadId: number }> = [];
  for (const thread of threads) {
    if (spaceId !== null && getSpaceId(thread) !== spaceId) continue;
    if (!isTopLevelBoardIssue(thread)) continue;
    const workItem = extractWorkItemSummary(thread);
    if (!workItem) continue;
    candidates.push({
      workItem,
      updatedAtMs: parseTimestampMs(getUpdatedAt(thread)) ?? 0,
      threadId: workItem.threadId,
    });
  }
  candidates.sort(compareByUpdatedDescThenIdDesc);

  const needsYou: WorkItemSummary[] = [];
  const columns: IssuesBoardColumns = {
    backlog: [],
    todo: [],
    working: [],
    inReview: [],
    done: [],
  };
  const olderDone: WorkItemSummary[] = [];
  const canceled: WorkItemSummary[] = [];

  for (const entry of candidates) {
    const wi = entry.workItem;
    if (wi.needsYou && wi.stage !== "canceled" && (includeBacklog || wi.stage !== "backlog")) {
      needsYou.push(wi);
    }
    switch (wi.stage) {
      case "backlog":
        if (includeBacklog) columns.backlog.push(wi);
        break;
      case "todo":
        columns.todo.push(wi);
        break;
      case "working":
        columns.working.push(wi);
        break;
      case "in_review":
        columns.inReview.push(wi);
        break;
      case "done": {
        const doneMs = resolveCompletionTimestampMs(wi, entry.updatedAtMs);
        if (doneMs >= cutoffMs) {
          columns.done.push(wi);
        } else {
          olderDone.push(wi);
        }
        break;
      }
      case "canceled":
        canceled.push(wi);
        break;
    }
  }

  return {
    spaceId,
    doneWindowDays,
    needsYou,
    columns,
    olderDone,
    olderDoneCount: olderDone.length,
    canceled,
    canceledCount: canceled.length,
  };
}

/** Lists top-level `done` issues older than `doneWindowDays` (newest first). */
export function listOlderDoneWorkItems(threads: readonly ThreadLike[], options: ProjectIssuesBoardOptions = {}): WorkItemSummary[] {
  return projectIssuesBoard(threads, options).olderDone;
}

/**
 * Searches work items across mirrored threads with older `done` (> 14 days) and `canceled` items
 * included by default so historical work remains discoverable offline.
 */
export function findWorkItems(threads: readonly ThreadLike[], query: WorkItemSearchQuery = {}): WorkItemSearchHit[] {
  const spaceId = query.spaceId ?? null;
  const doneWindowDays = query.doneWindowDays ?? DEFAULT_DONE_WINDOW_DAYS;
  const nowMs = query.nowMs ?? Date.now();
  const cutoffMs = resolveDoneCutoffMs(doneWindowDays, nowMs);
  const topLevelOnly = query.topLevelOnly ?? true;
  const includeCanceled = query.includeCanceled ?? true;
  const includeOlderDone = query.includeOlderDone ?? true;
  const olderDoneOnly = query.olderDoneOnly === true;
  const needle = query.query?.trim().toLowerCase() ?? "";
  const stageSet = query.stages ? new Set<WorkStatus>(query.stages) : null;
  const kindSet = query.workKinds ? new Set<WorkKind>(query.workKinds) : null;
  const agentFilter = query.assigneeAgentId?.trim() || null;

  const hits: Array<{ hit: WorkItemSearchHit; updatedAtMs: number; threadId: number }> = [];

  for (const thread of threads) {
    if (spaceId !== null && getSpaceId(thread) !== spaceId) continue;
    const summary = unwrapThreadSummary(thread);
    const workItem = summary.workItem;
    if (!workItem) continue;
    if (topLevelOnly && !isTopLevelBoardIssue(thread)) continue;
    if (kindSet && !kindSet.has(workItem.workKind)) continue;
    if (stageSet && !stageSet.has(workItem.stage)) continue;
    if (!includeCanceled && workItem.stage === "canceled") continue;

    const updatedAt = getUpdatedAt(thread);
    const updatedAtMs = parseTimestampMs(updatedAt) ?? 0;
    const isOlderDone = workItem.stage === "done" && resolveCompletionTimestampMs(workItem, updatedAtMs) < cutoffMs;
    if (olderDoneOnly && !isOlderDone) continue;
    if (!includeOlderDone && isOlderDone) continue;

    if (agentFilter) {
      const assignees = selectWorkItemAssignees(workItem);
      if (!assignees.participantAgentIds.includes(agentFilter)) continue;
    }

    const title = getTitle(thread);
    if (needle) {
      const haystacks: string[] = [
        workItem.key,
        title,
        workItem.statusLine,
        workItem.lead?.displayName ?? "",
        ...(workItem.helpers ?? []).map((h) => h.displayName),
        workItem.shippedLabel ?? "",
        workItem.buildLabel ?? "",
      ];
      if (!haystacks.some((value) => value.toLowerCase().includes(needle))) continue;
    }

    hits.push({
      updatedAtMs,
      threadId: workItem.threadId,
      hit: {
        threadId: workItem.threadId,
        spaceId: getSpaceId(thread),
        title,
        updatedAt,
        workItem,
        isOlderDone,
      },
    });
  }

  hits.sort(compareByUpdatedDescThenIdDesc);
  return hits.map((entry) => entry.hit);
}

/** Formats the next missing proof string for a work item summary or proof rollup. */
export function formatNextMissingProof(input: WorkItemSummary | ProofSummary): string | null {
  if ("stage" in input) {
    if (input.stage === "done" || input.stage === "canceled") return null;
    if (input.needsDecision && input.needsDecisionReason === ALL_REQUIRED_CHILDREN_CANCELED_REASON) {
      return "Decision needed: all required items canceled";
    }
    return deriveNextMissingProofFromSummary(input.proofSummary);
  }
  return deriveNextMissingProofFromSummary(input);
}

/** Derives Definition-of-Done progress counts, completion fraction, and gating flags. */
export function selectDodProgress(input: WorkItemSummary | WorkItemDetail | ProofSummary): DerivedDodProgress {
  const proof = isProofSummaryObject(input) ? input : input.proofSummary;
  const requiredTotal = proof.requiredTotal;
  const requiredPassed = proof.requiredPassed;
  const requiredWaived = proof.requiredWaived;
  const requiredFailed = proof.requiredFailed;
  const requiredSatisfied = requiredPassed + requiredWaived;
  const requiredPending = Math.max(0, requiredTotal - requiredPassed - requiredWaived - requiredFailed);
  const childrenRequiredTotal = proof.childrenRequiredTotal;
  const childrenDone = proof.childrenDone;
  const childrenCanceled = proof.childrenCanceled;
  const childrenOpen = Math.max(0, childrenRequiredTotal - childrenDone - childrenCanceled);
  const hasAnyRequiredGate = requiredTotal > 0 || childrenRequiredTotal > 0;

  const explicitAllCanceled =
    !isProofSummaryObject(input) && input.needsDecision && input.needsDecisionReason === ALL_REQUIRED_CHILDREN_CANCELED_REASON;
  const allRequiredChildrenCanceled =
    explicitAllCanceled || (childrenRequiredTotal > 0 && childrenOpen === 0 && childrenDone === 0 && requiredPassed === 0);

  const isVerifiedSatisfied =
    hasAnyRequiredGate && !allRequiredChildrenCanceled && requiredFailed === 0 && requiredPending === 0 && childrenOpen === 0;
  const requiresManualClose = !hasAnyRequiredGate;

  let completionFraction = 0;
  if (hasAnyRequiredGate && !allRequiredChildrenCanceled) {
    const activeDenominator = requiredTotal + (childrenRequiredTotal - childrenCanceled);
    if (activeDenominator > 0) {
      completionFraction = Math.min(1, Math.max(0, (requiredSatisfied + childrenDone) / activeDenominator));
    }
  }

  const nextMissingProof = isProofSummaryObject(input)
    ? formatNextMissingProof(proof)
    : formatNextMissingProof(isWorkItemDetailObject(input) ? input : input);

  return {
    requiredTotal,
    requiredPassed,
    requiredWaived,
    requiredSatisfied,
    requiredFailed,
    requiredPending,
    childrenRequiredTotal,
    childrenDone,
    childrenCanceled,
    childrenOpen,
    hasAnyRequiredGate,
    allRequiredChildrenCanceled,
    isVerifiedSatisfied,
    requiresManualClose,
    completionFraction,
    nextMissingProof,
  };
}

/**
 * Topologically sorts finish-line child rows over explicit `dependsOnChildIds` edges using Kahn's
 * algorithm, breaking ties deterministically by `(finishLineStageRank(stage), threadId)`.
 * Canceled children stay visible; cycle-corrupted inputs fall back deterministically without hanging.
 */
export function projectFinishLine(detail: WorkItemDetail): ProjectedFinishLine {
  const byId = new Map<number, WorkItemChildView>();
  for (const child of detail.children) {
    byId.set(child.threadId, child);
  }

  const outgoing = new Map<number, Set<number>>();
  const indegree = new Map<number, number>();
  for (const id of byId.keys()) {
    outgoing.set(id, new Set());
    indegree.set(id, 0);
  }

  const validDepsByChild = new Map<number, number[]>();
  for (const [childId, child] of byId) {
    const validDeps: number[] = [];
    const seenDeps = new Set<number>();
    for (const depId of child.dependsOnChildIds ?? []) {
      if (depId === childId || !byId.has(depId) || seenDeps.has(depId)) continue;
      seenDeps.add(depId);
      validDeps.push(depId);
      const out = outgoing.get(depId);
      if (out && !out.has(childId)) {
        out.add(childId);
        indegree.set(childId, (indegree.get(childId) ?? 0) + 1);
      }
    }
    validDepsByChild.set(childId, validDeps);
  }

  const ready: WorkItemChildView[] = [];
  for (const [id, deg] of indegree) {
    if (deg === 0) {
      const child = byId.get(id);
      if (child) ready.push(child);
    }
  }

  const sortByRankAndId = (a: WorkItemChildView, b: WorkItemChildView): number => {
    const rankDiff = finishLineStageRank(a.stage) - finishLineStageRank(b.stage);
    return rankDiff !== 0 ? rankDiff : a.threadId - b.threadId;
  };

  const ordered: WorkItemChildView[] = [];
  const emitted = new Set<number>();

  while (ready.length > 0) {
    ready.sort(sortByRankAndId);
    const next = ready.shift();
    if (!next || emitted.has(next.threadId)) continue;
    emitted.add(next.threadId);
    ordered.push(next);

    const dependents = outgoing.get(next.threadId);
    if (!dependents) continue;
    for (const depId of dependents) {
      const updated = Math.max(0, (indegree.get(depId) ?? 0) - 1);
      indegree.set(depId, updated);
      if (updated === 0 && !emitted.has(depId)) {
        const depChild = byId.get(depId);
        if (depChild) ready.push(depChild);
      }
    }
  }

  if (ordered.length < byId.size) {
    const remaining: WorkItemChildView[] = [];
    for (const [id, child] of byId) {
      if (!emitted.has(id)) remaining.push(child);
    }
    remaining.sort(sortByRankAndId);
    ordered.push(...remaining);
  }

  let requiredTotal = 0;
  let requiredDone = 0;
  let requiredCanceled = 0;
  let optionalTotal = 0;

  const projectedChildren: ProjectedFinishLineChild[] = ordered.map((child) => {
    if (child.childRequired) {
      requiredTotal += 1;
      if (child.stage === "done") requiredDone += 1;
      if (child.stage === "canceled") requiredCanceled += 1;
    } else {
      optionalTotal += 1;
    }
    const startsAfterKeys = (validDepsByChild.get(child.threadId) ?? [])
      .map((depId) => byId.get(depId)?.key)
      .filter((key): key is string => Boolean(key));
    const trimmedNote = child.handoffNote?.trim() ?? "";
    return {
      child,
      startsAfterKeys,
      handoffNote: trimmedNote === "" ? null : trimmedNote,
      isCanceled: child.stage === "canceled",
      isOptional: !child.childRequired,
      isDone: child.stage === "done",
      dodProgress: selectDodProgress(summarizeChecksAsProof(child.proofChecks ?? [])),
    };
  });

  const allRequiredCanceled =
    (detail.needsDecision && detail.needsDecisionReason === ALL_REQUIRED_CHILDREN_CANCELED_REASON) ||
    (requiredTotal > 0 && requiredCanceled === requiredTotal && detail.proofSummary.requiredPassed === 0);

  return {
    children: projectedChildren,
    requiredTotal,
    requiredDone,
    requiredCanceled,
    optionalTotal,
    allRequiredCanceled,
  };
}

/** Derives single lead, sorted helpers, and unique participant agent IDs for a work item. */
export function selectWorkItemAssignees(input: WorkItemSummary | WorkItemDetail | ThreadLike): DerivedWorkItemAssignees {
  const workItem = extractWorkItemSummary(input);
  const lead = workItem?.lead ?? null;
  const rawHelpers = workItem?.helpers ?? [];

  const seenIds = new Set<number>();
  if (lead) seenIds.add(lead.id);
  const helpers: WorkAssignment[] = [];
  for (const helper of rawHelpers) {
    if (seenIds.has(helper.id)) continue;
    seenIds.add(helper.id);
    helpers.push(helper);
  }
  helpers.sort((a, b) => {
    const roleDiff = HELPER_ROLE_ORDER[a.role] - HELPER_ROLE_ORDER[b.role];
    return roleDiff !== 0 ? roleDiff : a.id - b.id;
  });

  const contributors = helpers.filter((a) => a.role === "contributor");
  const reviewers = helpers.filter((a) => a.role === "reviewer");
  const approvers = helpers.filter((a) => a.role === "approver");
  const all = lead ? [lead, ...helpers] : [...helpers];

  const participantSet = new Set<string>();
  for (const assignment of all) {
    if (assignment.principalKind === "agent" && assignment.agentId) {
      participantSet.add(assignment.agentId);
    }
  }

  return {
    lead,
    helpers,
    contributors,
    reviewers,
    approvers,
    all,
    leadAgentId: lead?.principalKind === "agent" ? (lead.agentId ?? null) : null,
    isHumanLead: lead?.principalKind === "human",
    hasAgentLead: lead?.principalKind === "agent" && Boolean(lead.agentId),
    participantAgentIds: [...participantSet],
  };
}

/**
 * Derives truthful completion state, tick kind (`green` verified vs `grey` manual), build chip
 * visibility (strictly gated on `buildTrackingEnabled`), regression state, and merge-queue label
 * (rendering queue position ONLY when reported by verified external PR evidence).
 */
export function selectRealDoneState(
  item: WorkItemSummary | WorkItemDetail,
  options: { doneWindowDays?: number; nowMs?: number } = {},
): DerivedDoneState {
  const doneWindowDays = options.doneWindowDays ?? DEFAULT_DONE_WINDOW_DAYS;
  const nowMs = options.nowMs ?? Date.now();
  const cutoffMs = resolveDoneCutoffMs(doneWindowDays, nowMs);

  const isDone = item.stage === "done";
  const closureKind: ClosureKind | null = isDone ? (item.closureKind ?? null) : null;
  const tickKind: CompletionTickKind = closureKind === "verified" ? "green" : closureKind === "manual" ? "grey" : "none";
  const isVerifiedDone = isDone && closureKind === "verified";
  const isManualDone = isDone && closureKind === "manual";
  const firstDoneAt = item.firstDoneAt ?? null;

  const hasVerifiedShippedEvidence = isWorkItemDetailObject(item)
    ? item.evidence.some(
        (ev) => (ev.kind === "in_build" || ev.kind === "deployed") && ev.state === "passed" && ev.trustLevel !== "unverified_claim",
      )
    : false;
  const isShipped = Boolean(item.shippedLabel) || hasVerifiedShippedEvidence;
  const canRevertBeforeShip = isDone && !isShipped;

  const buildChipLabel = item.buildTrackingEnabled
    ? (item.buildLabel ?? item.shippedLabel ?? (isDone ? "Not in a build yet" : null))
    : null;
  const shippedLabel = item.shippedLabel ?? null;
  const hasRegression = Boolean(item.regressionFound) || (item.regressions?.length ?? 0) > 0;
  const doneMs = resolveCompletionTimestampMs(item, parseTimestampMs(item.latestStatusEvent?.at) ?? nowMs);
  const isOlderDone = isDone && doneMs < cutoffMs;

  let hasVerifiedExternalPr = false;
  let mergeQueueLabel: string | null = null;
  if (isWorkItemDetailObject(item)) {
    const verifiedPr = latestVerifiedExternalPr(item.evidence);
    if (verifiedPr?.pr) {
      hasVerifiedExternalPr = true;
      const pr = verifiedPr.pr;
      switch (pr.mergeState) {
        case "in_merge_queue":
          mergeQueueLabel = pr.mergeQueuePosition != null ? `${formatOrdinal(pr.mergeQueuePosition)} in merge queue` : "In merge queue";
          break;
        case "auto_merge_enabled":
          mergeQueueLabel = "Auto-merge enabled";
          break;
        case "approved":
          mergeQueueLabel = "Ready to merge";
          break;
        case "checks_running":
          mergeQueueLabel = "Checks running";
          break;
        case "checks_failed":
          mergeQueueLabel = "Checks failed";
          break;
        case "open":
          mergeQueueLabel = "Waiting for review";
          break;
        case "merged":
          mergeQueueLabel = `PR #${pr.number} merged`;
          break;
        case "reverted":
          mergeQueueLabel = `PR #${pr.number} reverted`;
          break;
        case "draft":
        case "closed":
          mergeQueueLabel = null;
          break;
      }
    }
  }

  return {
    isDone,
    closureKind,
    tickKind,
    isVerifiedDone,
    isManualDone,
    firstDoneAt,
    isShipped,
    canRevertBeforeShip,
    buildChipLabel,
    shippedLabel,
    hasRegression,
    isOlderDone,
    hasVerifiedExternalPr,
    mergeQueueLabel,
  };
}
