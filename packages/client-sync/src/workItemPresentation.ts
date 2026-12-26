// License: PolyForm-Noncommercial-1.0.0

import type {
  Artifact,
  Decision,
  Issue,
  ProofCheckView,
  RoomRow,
  ThreadDetail,
  ThreadSummary,
  WorkAssignment,
  WorkEventView,
  WorkEvidenceView,
  WorkItemChildView,
  WorkItemDetail,
  WorkItemSummary,
  WorkStatus,
} from "@opensecond/api-types";
import type { MirrorThreadRecord } from "./mappers";
import {
  ALL_REQUIRED_CHILDREN_CANCELED_REASON,
  DEFAULT_DONE_WINDOW_DAYS,
  projectFinishLine,
  selectDodProgress,
  selectWorkItemAssignees,
  type ProjectedIssuesBoard,
  type WorkItemSearchHit,
} from "./workItemSelectors";

/** The four visible board stages in Issues PR 5 (no Backlog column or drawer). */
export const PR5_BOARD_STAGES = ["todo", "working", "in_review", "done"] as const;
export type Pr5BoardStage = (typeof PR5_BOARD_STAGES)[number];

/** Display labels for the four visible board stages. */
export const PR5_STAGE_LABELS: Readonly<Record<Pr5BoardStage, string>> = {
  todo: "To do",
  working: "Working",
  in_review: "In review",
  done: "Done",
};

/** Exact empty-stage copy from the approved PR 5 build note (no trailing period). */
export const PR5_EMPTY_STAGE_COPY: Readonly<Record<Pr5BoardStage, string>> = {
  todo: "Nothing waiting to start",
  working: "Nobody is working on an issue right now",
  in_review: "Nothing waiting for proof",
  done: "Nothing finished in the last 14 days",
};

export type Pr5GlyphKind = "ok" | "hand" | "go" | "need" | "ask" | "x" | "q" | "hollow" | "bad";

export interface Pr5BoardCounts {
  todo: number;
  working: number;
  inReview: number;
  done: number;
  openTotal: number;
  needsYouCount: number;
}

export interface WorkItemMetaEntry {
  threadId: number;
  key: string | null;
  title: string;
  taskId: number | null;
  decision: Decision | null;
  action: string | null;
  artifacts: readonly Artifact[];
  roomLastAt: string | null;
}

export interface WorkItemMetaIndex {
  byThreadId: Map<number, WorkItemMetaEntry>;
  byKey: Map<string, WorkItemMetaEntry>;
}

export interface BuildWorkItemMetaIndexInput {
  threads?: readonly (MirrorThreadRecord | ThreadSummary | ThreadDetail)[];
  issues?: readonly Issue[] | null;
  rooms?: readonly RoomRow[] | null;
}

export interface Pr5NeedsBannerItem {
  threadId: number;
  key: string;
  questionTitle: string;
  issueTitle: string;
}

export interface Pr5BoardCardView {
  threadId: number;
  key: string;
  stage: Pr5BoardStage;
  title: string;
  statusText: string;
  glyph: Pr5GlyphKind;
  isAmberCard: boolean;
  isNeedsYou: boolean;
  isFailed: boolean;
  wrapStatusLine: boolean;
  lead: WorkAssignment | null;
  visibleHelpers: WorkAssignment[];
  extraHelperCount: number;
  cornerLabel: string;
  isRegressionCorner: boolean;
  isBuildCorner: boolean;
  needsBannerItem: Pr5NeedsBannerItem | null;
}

export interface Pr5AmberBoxButton {
  id: string;
  label: string;
  kind: "primary" | "secondary";
  action: "accept" | "ask_changes" | "pick_choice" | "cancel_issue" | "add_work";
  choice?: string;
}

export interface Pr5AmberBoxView {
  kind: "decision" | "accept" | "all_canceled_no_lead";
  title: string;
  body: string;
  attachmentLabel: string | null;
  equalWeight: boolean;
  buttons: Pr5AmberBoxButton[];
}

export interface Pr5ProofRowView {
  id: string;
  glyph: Pr5GlyphKind;
  label: string;
  checkId: number | null;
  required: boolean;
  waivable: boolean;
}

export interface Pr5FinishLinePartView {
  threadId: number;
  key: string;
  title: string;
  stage: WorkStatus;
  lead: WorkAssignment | null;
  faceTone: "done" | "hand" | "go" | "need" | "x" | "todo" | "rev" | "bad";
  cornerGlyph: "ok" | "hand" | "x" | "hollow" | "bad" | null;
  subtitle: string;
  proofRows: Pr5ProofRowView[];
  githubCaption: string | null;
  isCanceled: boolean;
  isMuted: boolean;
  isOptional: boolean;
  connectsToNext: "solid_ok" | "dashed" | null;
}

export interface Pr5OwnerAcceptedRowView {
  checkId: number;
  glyph: Pr5GlyphKind;
  label: string;
  subtitle: string;
  connectsToFinish: "solid_ok" | "dashed";
}

export interface Pr5RegressionChipView {
  kind: "found" | "of";
  label: string;
  targetThreadId: number;
  targetKey: string;
}

export interface Pr5BuildChipView {
  label: string;
  isShipped: boolean;
}

export interface Pr5IssueDetailView {
  threadId: number;
  key: string;
  title: string;
  stage: WorkStatus;
  stageIndex: number;
  stageBarTone: "verified_done" | "active";
  lead: WorkAssignment | null;
  helpers: WorkAssignment[];
  sentence: { bold: string; rest: string } | null;
  amberBox: Pr5AmberBoxView | null;
  parts: Pr5FinishLinePartView[];
  parentProofRows: Pr5ProofRowView[];
  parentGithubCaption: string | null;
  showRuleBeforeFinish: boolean;
  ownerAcceptedRow: Pr5OwnerAcceptedRowView | null;
  finishRow: {
    glyph: Pr5GlyphKind;
    title: string;
    subtitle: string;
    showCloseByHand: boolean;
  };
  buildChip: Pr5BuildChipView | null;
  regressionChip: Pr5RegressionChipView | null;
  lastMoveLine: string | null;
  composerPlaceholder: string;
  canCancel: boolean;
  allRequiredCanceled: boolean;
}

export interface Pr5OlderIssueRowView {
  threadId: number;
  key: string;
  title: string;
  subtitle: string;
  glyph: Pr5GlyphKind;
  stage: WorkStatus;
}

const MS_PER_DAY = 86_400_000;
const NUMBER_WORDS = ["No", "One", "Two", "Three", "Four", "Five", "Six", "Seven", "Eight", "Nine", "Ten"];
const MONTH_NAMES = [
  "January",
  "February",
  "March",
  "April",
  "May",
  "June",
  "July",
  "August",
  "September",
  "October",
  "November",
  "December",
];
const WEEKDAY_NAMES = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

const FINISH_LINE_PR5_RANK: Readonly<Record<WorkStatus, number>> = {
  done: 0,
  canceled: 0,
  in_review: 1,
  working: 2,
  todo: 3,
  backlog: 4,
};

function isMirrorRecord(input: MirrorThreadRecord | ThreadSummary | ThreadDetail): input is MirrorThreadRecord {
  return "summary" in input && "serverId" in input;
}

function parseMs(raw: string | null | undefined): number | null {
  if (!raw) return null;
  const parsed = Date.parse(raw);
  return Number.isFinite(parsed) ? parsed : null;
}

function startOfLocalDay(ms: number): number {
  const d = new Date(ms);
  return new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
}

function isSameLocalDay(aMs: number, bMs: number): boolean {
  return startOfLocalDay(aMs) === startOfLocalDay(bMs);
}

/** Formats clock time like `"9:41 AM"`. */
export function formatWorkItemTime(iso: string | null | undefined): string {
  const ms = parseMs(iso);
  if (ms === null) return "";
  const d = new Date(ms);
  const hours24 = d.getHours();
  const minutes = String(d.getMinutes()).padStart(2, "0");
  const period = hours24 >= 12 ? "PM" : "AM";
  const hours12 = hours24 % 12 || 12;
  return `${hours12}:${minutes} ${period}`;
}

/**
 * Formats a day label per `build-note.md` §5:
 * - Today -> `"at 9:41 AM"` (when `todayMode === "at_time"`, default) or `"today"` or `"Today"`
 * - Yesterday -> `"yesterday"` / `"Yesterday"`
 * - Within 6 days -> weekday name (`"Tuesday"`)
 * - Older -> `"December 18"`
 */
export function formatWorkItemDay(
  iso: string | null | undefined,
  nowMs: number = Date.now(),
  options: { todayMode?: "at_time" | "today" | "Today"; capitalizeYesterday?: boolean } = {},
): string {
  const ms = parseMs(iso);
  if (ms === null) return "";
  const todayMode = options.todayMode ?? "at_time";
  const dayDiff = Math.round((startOfLocalDay(nowMs) - startOfLocalDay(ms)) / MS_PER_DAY);
  if (dayDiff === 0) {
    if (todayMode === "today") return "today";
    if (todayMode === "Today") return "Today";
    return `at ${formatWorkItemTime(iso)}`;
  }
  if (dayDiff === 1) {
    return options.capitalizeYesterday ? "Yesterday" : "yesterday";
  }
  const d = new Date(ms);
  if (dayDiff > 1 && dayDiff <= 6) {
    return WEEKDAY_NAMES[d.getDay()] ?? "";
  }
  return `${MONTH_NAMES[d.getMonth()] ?? ""} ${d.getDate()}`.trim();
}

/** Formats `"Today, 9:41 AM"`, `"Tuesday, 4:12 PM"`, or `"December 18, 2:30 PM"`. */
export function formatWorkItemDayAndTime(iso: string | null | undefined, nowMs: number = Date.now()): string {
  const ms = parseMs(iso);
  if (ms === null) return "";
  const day = formatWorkItemDay(iso, nowMs, { todayMode: "Today", capitalizeYesterday: true });
  const time = formatWorkItemTime(iso);
  return day && time ? `${day}, ${time}` : day || time;
}

function formatOnDayClause(iso: string | null | undefined, nowMs: number): string {
  const ms = parseMs(iso);
  if (ms === null) return "";
  if (isSameLocalDay(ms, nowMs)) return "today";
  const day = formatWorkItemDay(iso, nowMs, { todayMode: "today" });
  return day === "yesterday" ? "yesterday" : `on ${day}`;
}

function hasText(value: string | null | undefined): value is string {
  return typeof value === "string" && value.trim().length > 0;
}

function firstOpenDecision(entry: WorkItemMetaEntry | undefined): Decision | null {
  const dec = entry?.decision;
  if (!dec) return null;
  if (hasText(dec.question) || (dec.options?.length ?? 0) > 0) return dec;
  return null;
}

function isCodeCheckKind(kind: ProofCheckView["kind"]): boolean {
  return kind === "pr_merged" || kind === "ci_green";
}

function formatOrdinal(n: number): string {
  const s = ["th", "st", "nd", "rd"];
  const v = n % 100;
  return `${n}${s[(v - 20) % 10] ?? s[v] ?? s[0]}`;
}

function parseRepoNumberFromRef(raw: string | null | undefined): { repo: string; number: number } | null {
  const match = raw ? /^github:([^#\s]+)#(\d+)$/i.exec(raw.trim()) : null;
  const num = match ? Number(match[2]) : 0;
  return match && Number.isSafeInteger(num) && num > 0 ? { repo: match[1]!.toLowerCase(), number: num } : null;
}

function collectVerifiedExternalEvidence(checks: readonly ProofCheckView[], evidence: readonly WorkEvidenceView[]): WorkEvidenceView[] {
  const byId = new Map<number, WorkEvidenceView>();
  for (const check of checks) {
    if (check.evidence?.trustLevel === "verified_external") byId.set(check.evidence.id, check.evidence);
  }
  for (const ev of evidence) {
    if (ev.trustLevel === "verified_external") byId.set(ev.id, ev);
  }
  return [...byId.values()];
}

function pickNewestEvidence(items: readonly WorkEvidenceView[]): WorkEvidenceView | null {
  if (items.length === 0) return null;
  return items.reduce((best, cur) => {
    const bm = parseMs(best.observedAt) ?? 0;
    const cm = parseMs(cur.observedAt) ?? 0;
    return cm > bm || (cm === bm && cur.id > best.id) ? cur : best;
  });
}

function pickLatestByKey<T>(items: readonly T[], keyOf: (item: T) => string, orderOf: (item: T) => [number, number]): T[] {
  const map = new Map<string, { item: T; order: [number, number] }>();
  for (const item of items) {
    const k = keyOf(item);
    const o = orderOf(item);
    const prev = map.get(k);
    if (!prev || o[0] > prev.order[0] || (o[0] === prev.order[0] && o[1] >= prev.order[1])) {
      map.set(k, { item, order: o });
    }
  }
  return [...map.values()].map((e) => e.item);
}

function latestVerifiedPrFor(checks: readonly ProofCheckView[], evidence: readonly WorkEvidenceView[]): WorkEvidenceView | null {
  return pickNewestEvidence(collectVerifiedExternalEvidence(checks, evidence).filter((ev) => ev.kind === "pr" && ev.pr != null));
}

function latestMergedPrNumber(
  detail: WorkItemDetail,
  orderedChildren: readonly { child: WorkItemChildView; isCanceled: boolean }[],
): number | null {
  const mergedOf = (checks: readonly ProofCheckView[], evs: readonly WorkEvidenceView[]) =>
    collectVerifiedExternalEvidence(checks, evs).filter(
      (ev) => ev.kind === "pr" && ev.pr != null && (ev.state === "merged" || ev.pr.mergeState === "merged"),
    );
  const parent = mergedOf(detail.proofChecks, detail.evidence);
  const list =
    parent.length > 0
      ? parent
      : orderedChildren.filter((e) => !e.isCanceled).flatMap((e) => mergedOf(e.child.proofChecks ?? [], e.child.evidence ?? []));
  return pickNewestEvidence(list)?.pr?.number ?? null;
}

const PR_MERGE_SUFFIX: Readonly<Record<string, string>> = {
  auto_merge_enabled: "auto-merge enabled",
  approved: "ready to merge",
  checks_running: "checks running",
  checks_failed: "not merged",
  draft: "still a draft",
  open: "waiting for review",
};

function formatVerifiedPrRow(ev: WorkEvidenceView): { glyph: Pr5GlyphKind; label: string } | null {
  const pr = ev.pr;
  if (!pr) return null;
  const n = pr.number;
  if (ev.state === "reverted" || pr.mergeState === "reverted") return { glyph: "x", label: `PR #${n} reverted` };
  if (ev.state === "merged" || pr.mergeState === "merged") return { glyph: "ok", label: `PR #${n} merged` };
  if (pr.mergeState === "closed" || ev.state === "closed") return { glyph: "x", label: `PR #${n}, closed, not merged` };
  if (pr.mergeState === "in_merge_queue") {
    const pos = pr.mergeQueuePosition != null && pr.mergeQueuePosition > 0 ? `${formatOrdinal(pr.mergeQueuePosition)} ` : "";
    return { glyph: "hollow", label: `PR #${n}, ${pos}in merge queue` };
  }
  return { glyph: "hollow", label: `PR #${n}, ${PR_MERGE_SUFFIX[pr.mergeState] ?? "waiting for review"}` };
}

function formatVerifiedCiRow(ev: WorkEvidenceView): { glyph: Pr5GlyphKind; label: string } | null {
  const ci = ev.ci;
  if (!ci) return null;
  if (ci.failedCount > 0 || ev.state === "failed") {
    return { glyph: "bad", label: ci.totalCount > 0 ? `Checks failed, ${ci.failedCount} of ${ci.totalCount}` : "Checks failed" };
  }
  if (ev.state === "passed" || (ci.totalCount > 0 && ci.passedCount >= ci.totalCount && ci.failedCount === 0 && ci.pendingCount === 0)) {
    return { glyph: "ok", label: ci.totalCount > 0 ? `Checks passed, ${ci.passedCount} of ${ci.totalCount}` : "Checks passed" };
  }
  return {
    glyph: "hollow",
    label: ci.totalCount > 0 && ci.passedCount > 0 ? `${ci.passedCount} of ${ci.totalCount} checks passed` : "Checks running",
  };
}

function computeGithubCaption(verifiedRows: readonly Pr5ProofRowView[]): string | null {
  if (verifiedRows.length === 0) return null;
  if (verifiedRows.every((row) => row.glyph === "ok")) return "Confirmed by GitHub";
  return verifiedRows.length >= 2 ? "GitHub confirms these" : "GitHub confirms this";
}

function formatCountWord(n: number): string {
  const word = NUMBER_WORDS[n];
  return word ? word.toLowerCase() : String(n);
}

/**
 * Joins `threads`, legacy `issues`, and `rooms` to resolve titles, open decisions, actions, and
 * artifacts because `WorkItemSummary` itself omits `title` and `decision`.
 */
export function buildWorkItemMetaIndex(input: BuildWorkItemMetaIndexInput): WorkItemMetaIndex {
  const byThreadId = new Map<number, WorkItemMetaEntry>();
  const byKey = new Map<string, WorkItemMetaEntry>();

  const roomsById = new Map<number, RoomRow>();
  for (const room of input.rooms ?? []) {
    roomsById.set(room.id, room);
  }

  for (const raw of input.threads ?? []) {
    const summary: ThreadSummary | ThreadDetail = isMirrorRecord(raw) ? raw.summary : raw;
    const threadId = summary.id;
    const work = "work" in summary ? summary.work : null;
    const key = summary.workItem?.key ?? work?.key ?? null;
    const title = isMirrorRecord(raw) ? raw.title || summary.title : summary.title;
    const threadArtifacts = "artifacts" in summary && Array.isArray(summary.artifacts) ? summary.artifacts : [];
    const entry: WorkItemMetaEntry = {
      threadId,
      key,
      title: title || key || `Issue ${threadId}`,
      taskId: work?.taskId ?? null,
      decision: work?.decision ?? null,
      action: work?.action ?? null,
      artifacts: threadArtifacts,
      roomLastAt: roomsById.get(threadId)?.lastAt ?? summary.lastAt ?? null,
    };
    byThreadId.set(threadId, entry);
    if (key) byKey.set(key.toLowerCase(), entry);
  }

  for (const issue of input.issues ?? []) {
    const threadId = issue.threadRoom ?? null;
    const existing =
      (threadId != null ? byThreadId.get(threadId) : undefined) ?? (issue.key ? byKey.get(issue.key.toLowerCase()) : undefined);
    if (existing) {
      const merged: WorkItemMetaEntry = {
        ...existing,
        key: existing.key ?? issue.key,
        title: existing.title || issue.title,
        taskId: existing.taskId ?? issue.id,
        decision: existing.decision ?? issue.decision ?? null,
        action: existing.action ?? issue.action ?? null,
        artifacts: issue.artifacts?.length ? issue.artifacts : existing.artifacts,
      };
      byThreadId.set(existing.threadId, merged);
      if (merged.key) byKey.set(merged.key.toLowerCase(), merged);
    } else if (threadId != null) {
      const entry: WorkItemMetaEntry = {
        threadId,
        key: issue.key,
        title: issue.title || issue.key,
        taskId: issue.id,
        decision: issue.decision ?? null,
        action: issue.action ?? null,
        artifacts: issue.artifacts ?? [],
        roomLastAt: roomsById.get(threadId)?.lastAt ?? issue.updated ?? null,
      };
      byThreadId.set(threadId, entry);
      if (entry.key) byKey.set(entry.key.toLowerCase(), entry);
    }
  }

  return { byThreadId, byKey };
}

/** Real stage counts derived strictly from the live board projection (no Backlog). */
export function computePr5BoardCounts(board: ProjectedIssuesBoard): Pr5BoardCounts {
  const todo = board.columns.todo.length;
  const working = board.columns.working.length;
  const inReview = board.columns.inReview.length;
  const done = board.columns.done.length;
  return {
    todo,
    working,
    inReview,
    done,
    openTotal: todo + working + inReview,
    needsYouCount: board.needsYou.length,
  };
}

/**
 * Returns `true` strictly when a `manual` closure came from an explicit `manual_close` event
 * (distinguishing user-initiated "Closed by hand" from legacy pre-evidence completions).
 */
export function isExplicitManualClose(item: WorkItemSummary | WorkItemDetail): boolean {
  if (item.closureKind !== "manual") return false;
  if (item.latestStatusEvent?.kind === "manual_close") return true;
  if ("statusHistory" in item && Array.isArray(item.statusHistory)) {
    return item.statusHistory.some((evt) => evt.kind === "manual_close");
  }
  return false;
}

/**
 * Detects whether a work item or child deliverable has unconfirmed code-merge / CI proof so PR 5
 * can honestly say `"Merge not confirmed"` without surfacing PR numbers, CI counts, or GitHub labels.
 */
export function hasUnconfirmedCodeMerge(item: WorkItemSummary | WorkItemDetail | WorkItemChildView): boolean {
  if ("proofChecks" in item && Array.isArray(item.proofChecks)) {
    if (item.proofChecks.some((c) => isCodeCheckKind(c.kind) && c.status !== "passed" && c.status !== "waived")) {
      return true;
    }
  }
  if ("evidence" in item && Array.isArray(item.evidence)) {
    if (item.evidence.some((ev) => ev.kind === "pr" && ev.state !== "merged")) {
      return true;
    }
    if (item.evidence.some((ev) => ev.kind === "ci_suite" && ev.state !== "passed")) {
      return true;
    }
  }
  if ("proofSummary" in item) {
    if (item.stage !== "in_review") return false;
    const hint = `${item.proofSummary.nextMissingProof ?? ""} ${item.statusLine ?? ""}`.toLowerCase();
    if (!hint.trim()) return false;
    if (hint.includes("owner acceptance") || hint.includes("waiting for your yes")) return false;
    return /\b(pr\s*#?\d+|pull request|merge|checks?|ci)\b/.test(hint);
  }
  return false;
}

function isAllRequiredChildrenCanceled(item: WorkItemSummary | WorkItemDetail): boolean {
  if (item.needsDecision && item.needsDecisionReason === ALL_REQUIRED_CHILDREN_CANCELED_REASON) return true;
  const p = item.proofSummary;
  return p.childrenRequiredTotal > 0 && p.childrenCanceled === p.childrenRequiredTotal && p.requiredPassed === 0;
}

function ownerAcceptedCheckOf(detail: WorkItemDetail): ProofCheckView | null {
  return detail.proofChecks.find((c) => c.kind === "owner_accepted") ?? null;
}

function isOnlyOwnerAcceptanceMissingDetail(detail: WorkItemDetail, decision: Decision | null): boolean {
  if (detail.stage !== "in_review" || decision) return false;
  if (hasUnconfirmedCodeMerge(detail) || isAllRequiredChildrenCanceled(detail)) return false;
  const ownerCheck = ownerAcceptedCheckOf(detail);
  if (!ownerCheck || !ownerCheck.required || ownerCheck.status !== "pending") return false;
  const dod = selectDodProgress(detail);
  if (dod.childrenOpen > 0) return false;
  const otherUnmet = detail.proofChecks.some(
    (c) => c.required && c.kind !== "owner_accepted" && c.status !== "passed" && c.status !== "waived",
  );
  return !otherUnmet;
}

function isOnlyOwnerAcceptanceMissingSummary(summary: WorkItemSummary, decision: Decision | null): boolean {
  if (summary.stage !== "in_review" || decision || isAllRequiredChildrenCanceled(summary)) return false;
  if (!summary.needsYou) return false;
  const p = summary.proofSummary;
  if (p.requiredFailed > 0) return false;
  const openRequiredChildren = Math.max(0, p.childrenRequiredTotal - p.childrenDone - p.childrenCanceled);
  if (openRequiredChildren > 0) return false;
  const missing = (p.nextMissingProof ?? "").toLowerCase();
  const status = (summary.statusLine ?? "").toLowerCase();
  return missing.includes("owner acceptance") || status.includes("owner acceptance");
}

function findDecisionPickEvent(item: WorkItemSummary | WorkItemDetail): string | null {
  const candidates: WorkEventView[] = [];
  if ("statusHistory" in item && Array.isArray(item.statusHistory)) {
    candidates.push(...item.statusHistory);
  }
  if (item.latestStatusEvent) candidates.push(item.latestStatusEvent);
  for (let i = candidates.length - 1; i >= 0; i -= 1) {
    const ev = candidates[i];
    if (ev?.kind === "owner_accepted" && hasText(ev.reason)) {
      return ev.reason.trim();
    }
  }
  return null;
}

function wasOwnerAccepted(item: WorkItemSummary | WorkItemDetail): boolean {
  if (item.latestStatusEvent?.kind === "owner_accepted") return true;
  if ("proofChecks" in item && Array.isArray(item.proofChecks)) {
    if (item.proofChecks.some((c) => c.kind === "owner_accepted" && c.status === "passed")) return true;
  }
  if ("statusHistory" in item && Array.isArray(item.statusHistory)) {
    return item.statusHistory.some((ev) => ev.kind === "owner_accepted");
  }
  return false;
}

const STAGE_LABEL: Readonly<Record<WorkStatus, string>> = {
  backlog: "Backlog",
  todo: "To do",
  working: "Working",
  in_review: "In review",
  done: "Done",
  canceled: "Cancelled",
};

const STAGE_INDEX: Readonly<Record<WorkStatus, number>> = {
  backlog: 0,
  todo: 0,
  working: 1,
  in_review: 2,
  done: 3,
  canceled: -1,
};

function normalizeStageLabel(stage: WorkStatus): string {
  return STAGE_LABEL[stage];
}

function extractWorkingAgentNames(item: WorkItemSummary): string[] {
  const names: string[] = [];
  if (item.lead?.displayName) names.push(item.lead.displayName);
  for (const h of item.helpers ?? []) {
    if (h.role === "contributor" && h.displayName && !names.includes(h.displayName)) {
      names.push(h.displayName);
    }
  }
  return names;
}

function formatArtifactListLabel(detail: WorkItemDetail, meta: WorkItemMetaEntry | undefined): string | null {
  const names: string[] = [];
  for (const check of detail.proofChecks) {
    if (check.kind === "artifact_attached" && check.status === "passed" && hasText(check.label)) {
      names.push(check.label.trim());
    }
  }
  for (const child of detail.children) {
    for (const check of child.proofChecks ?? []) {
      if (check.kind === "artifact_attached" && check.status === "passed" && hasText(check.label) && !names.includes(check.label.trim())) {
        names.push(check.label.trim());
      }
    }
  }
  if (names.length === 0) {
    for (const a of meta?.artifacts ?? []) {
      if (hasText(a.name) && !names.includes(a.name.trim())) names.push(a.name.trim());
    }
  }
  return names.length > 0 ? names.join(", ") : null;
}

/** Projects one board card with PR 6 verified GitHub statuses and PR 7 strictly gated build corners. */
export function projectPr5BoardCard(
  item: WorkItemSummary,
  meta: WorkItemMetaEntry | undefined,
  options: { nowMs?: number } = {},
): Pr5BoardCardView {
  const nowMs = options.nowMs ?? Date.now();
  const title = meta?.title?.trim() || item.key;
  const assignees = selectWorkItemAssignees(item);
  const decision = firstOpenDecision(meta);
  const visibleHelpers = assignees.helpers.slice(0, 2);
  const extraHelperCount = Math.max(0, assignees.helpers.length - 2);
  const stage: Pr5BoardStage = item.stage === "backlog" || item.stage === "canceled" ? "todo" : item.stage;

  const hasRegression = item.stage === "done" && (Boolean(item.regressionFound) || (item.regressions?.length ?? 0) > 0);
  const hasShippedBuildCorner = item.stage === "done" && !hasRegression && item.buildTrackingEnabled === true && hasText(item.shippedLabel);
  const cornerLabel = hasRegression ? "Regression found" : hasShippedBuildCorner ? item.shippedLabel!.trim() : item.key;

  let glyph: Pr5GlyphKind = "hollow";
  let statusText = "Waiting for proof";
  let isNeedsYou = false;
  let isFailed = false;
  let needsBannerItem: Pr5NeedsBannerItem | null = null;
  const serverStatus = item.statusLine?.trim() ?? "";

  if (item.stage === "done") {
    const doneDay = formatWorkItemDay(item.firstDoneAt ?? item.latestStatusEvent?.at, nowMs);
    if (isExplicitManualClose(item)) {
      glyph = "hand";
      statusText = "Closed by hand";
    } else if (item.closureKind !== "verified") {
      glyph = "hand";
      statusText = doneDay ? `Done ${doneDay}` : "Done";
    } else {
      const choice = findDecisionPickEvent(item);
      const multiPrMatch = /^(\d+ of \d+ merged)\b/i.exec(serverStatus);
      const singlePrMatch = /^PR #\d+ merged\b/i.exec(serverStatus);
      if (choice) {
        glyph = "ok";
        statusText = `You picked ${choice}`;
      } else if (wasOwnerAccepted(item)) {
        glyph = "ok";
        statusText = doneDay ? `You accepted it ${doneDay}` : "You accepted it";
      } else if (multiPrMatch) {
        glyph = "ok";
        statusText = multiPrMatch[1]!;
      } else if (singlePrMatch) {
        glyph = "ok";
        statusText = doneDay ? `Merged ${doneDay}` : "Merged";
      } else {
        glyph = "ok";
        statusText = doneDay ? `Done ${doneDay}` : "Done";
      }
    }
  } else if (decision && hasText(decision.question)) {
    glyph = "need";
    isNeedsYou = true;
    const questionTitle = decision.question.trim();
    statusText = `Needs you: ${questionTitle}`;
    needsBannerItem = { threadId: item.threadId, key: item.key, questionTitle, issueTitle: title };
  } else if (isOnlyOwnerAcceptanceMissingSummary(item, decision)) {
    glyph = "need";
    isNeedsYou = true;
    statusText = "Needs you: accept it";
    needsBannerItem = { threadId: item.threadId, key: item.key, questionTitle: "Do you accept it?", issueTitle: title };
  } else if (isAllRequiredChildrenCanceled(item)) {
    if (!assignees.lead) {
      glyph = "need";
      isNeedsYou = true;
      statusText = "Needs you: cancel it or add work";
      needsBannerItem = { threadId: item.threadId, key: item.key, questionTitle: "Cancel it or add work?", issueTitle: title };
    } else {
      glyph = "ask";
      statusText = `${assignees.lead.displayName}: cancel or add work`;
    }
  } else if (item.stage !== "canceled" && item.needsYou) {
    glyph = "need";
    isNeedsYou = true;
    const customAction = hasText(meta?.action) ? meta.action.trim() : null;
    const questionTitle = customAction ?? "Needs your input";
    statusText = customAction ? `Needs you: ${customAction}` : "Needs your input";
    needsBannerItem = { threadId: item.threadId, key: item.key, questionTitle, issueTitle: title };
  } else if (item.stage === "in_review") {
    const revertedMatch = /\b(PR #\d+ reverted)\b/i.exec(serverStatus);
    const failedCiMatch = /\b(Checks failed(?:, \d+ of \d+)?)\b/i.exec(serverStatus);
    if (item.proofSummary.requiredFailed > 0 || revertedMatch || failedCiMatch) {
      isFailed = true;
      glyph = "bad";
      statusText = revertedMatch?.[1] ?? failedCiMatch?.[1] ?? (serverStatus || "Checks failed");
    } else if (/^(\d+ of \d+ merged|PR #\d+|Checks )/i.test(serverStatus)) {
      glyph = "hollow";
      statusText = serverStatus;
    } else {
      glyph = "hollow";
      statusText = hasUnconfirmedCodeMerge(item) ? "Merge not confirmed" : "Waiting for proof";
    }
  } else if (item.stage === "working") {
    const workerNames = extractWorkingAgentNames(item);
    if (workerNames.length >= 2) {
      glyph = "go";
      statusText = `${workerNames[0]} and ${workerNames[1]} are working`;
    } else if (assignees.lead) {
      glyph = "go";
      statusText = `${assignees.lead.displayName} is working`;
    } else {
      glyph = "hollow";
      statusText = "Nobody is working on it now";
    }
  } else {
    glyph = "hollow";
    const firstDep = item.startsAfter?.[0];
    if (firstDep?.key) {
      statusText = `Starts after ${firstDep.key}`;
    } else if (item.regressionOf?.key) {
      statusText = `Regression of ${item.regressionOf.key}`;
    } else {
      statusText = "Not started";
    }
  }

  return {
    threadId: item.threadId,
    key: item.key,
    stage,
    title,
    statusText,
    glyph,
    isAmberCard: isNeedsYou,
    isNeedsYou,
    isFailed,
    wrapStatusLine: isNeedsYou,
    lead: assignees.lead,
    visibleHelpers,
    extraHelperCount,
    cornerLabel,
    isRegressionCorner: hasRegression,
    isBuildCorner: hasShippedBuildCorner,
    needsBannerItem,
  };
}

/**
 * Orders finish-line child rows with done/canceled first, then in_review, working, todo, placing
 * dependent children directly beneath the part they wait for.
 */
function orderFinishLineChildrenPr5<T extends { child: WorkItemChildView }>(items: readonly T[]): T[] {
  const byId = new Map<number, T>();
  for (const entry of items) byId.set(entry.child.threadId, entry);

  const primaryParent = new Map<number, number>();
  const childrenByParent = new Map<number, T[]>();
  const roots: T[] = [];

  for (const entry of items) {
    const validDep = (entry.child.dependsOnChildIds ?? []).find((id) => id !== entry.child.threadId && byId.has(id));
    if (validDep !== undefined) {
      primaryParent.set(entry.child.threadId, validDep);
      const list = childrenByParent.get(validDep) ?? [];
      list.push(entry);
      childrenByParent.set(validDep, list);
    } else {
      roots.push(entry);
    }
  }

  const compare = (a: T, b: T): number => {
    const rankDiff = (FINISH_LINE_PR5_RANK[a.child.stage] ?? 4) - (FINISH_LINE_PR5_RANK[b.child.stage] ?? 4);
    return rankDiff !== 0 ? rankDiff : a.child.threadId - b.child.threadId;
  };

  roots.sort(compare);
  const visited = new Set<number>();
  const ordered: T[] = [];

  const visit = (entry: T) => {
    if (visited.has(entry.child.threadId)) return;
    visited.add(entry.child.threadId);
    ordered.push(entry);
    const deps = childrenByParent.get(entry.child.threadId);
    if (!deps) return;
    deps.sort(compare);
    for (const dep of deps) visit(dep);
  };

  for (const root of roots) visit(root);
  if (ordered.length < items.length) {
    const leftovers = items.filter((e) => !visited.has(e.child.threadId)).sort(compare);
    for (const entry of leftovers) visit(entry);
  }
  void primaryParent;
  return ordered;
}

function latestVerifiedPrEvents(verified: readonly WorkEvidenceView[]): WorkEvidenceView[] {
  return pickLatestByKey(
    verified.filter((ev) => ev.kind === "pr" && ev.pr != null),
    (ev) => `${(ev.pr?.repo ?? "").trim().toLowerCase()}#${ev.pr?.number ?? ev.id}`,
    (ev) => [parseMs(ev.observedAt) ?? 0, ev.id],
  );
}

function findMatchingCodeCheck(
  checks: readonly ProofCheckView[],
  kind: "pr_merged" | "ci_green",
  ev: WorkEvidenceView,
): ProofCheckView | null {
  const byEvidenceId = checks.find((c) => c.kind === kind && c.satisfiedByEvidenceId === ev.id);
  if (byEvidenceId) return byEvidenceId;
  const evRef = parseRepoNumberFromRef(ev.externalId);
  if (evRef) {
    const byRef = checks.find((c) => {
      if (c.kind !== kind) return false;
      const checkRef = parseRepoNumberFromRef(c.targetRef);
      return checkRef != null && checkRef.repo === evRef.repo && checkRef.number === evRef.number;
    });
    if (byRef) return byRef;
  }
  return checks.find((c) => c.kind === kind && !c.targetRef?.trim()) ?? null;
}

function isStaleCiEvidence(ev: WorkEvidenceView, prs: readonly WorkEvidenceView[], checks: readonly ProofCheckView[]): boolean {
  const ciCheck = findMatchingCodeCheck(checks, "ci_green", ev);
  if (ciCheck && ciCheck.status === "pending" && ciCheck.satisfiedByEvidenceId == null && ev.state === "passed") return true;
  const evRef = parseRepoNumberFromRef(ev.externalId);
  const ext = ev.externalId?.trim();
  const pr = evRef
    ? prs.find((p) => p.pr!.repo.trim().toLowerCase() === evRef.repo && p.pr!.number === evRef.number)
    : ext
      ? prs.find((p) => p.externalId?.trim() === ext)
      : pickNewestEvidence(prs);
  const prSha = pr?.pr?.headSha?.trim().toLowerCase();
  return Boolean(prSha && ev.ci?.headSha?.trim().toLowerCase() !== prSha);
}

function buildProofRowsWithGitHub(
  checks: readonly ProofCheckView[],
  evidence: readonly WorkEvidenceView[],
  options: { threadId: number; emitUnconfirmedCode: boolean; unconfirmedFallback?: boolean },
): { rows: Pr5ProofRowView[]; githubCaption: string | null; verifiedRows: Pr5ProofRowView[] } {
  const rows: Pr5ProofRowView[] = [];
  const verifiedRows: Pr5ProofRowView[] = [];
  const verifiedAll = collectVerifiedExternalEvidence(checks, evidence);
  const prEvents = latestVerifiedPrEvents(verifiedAll);
  const ciEvents = pickLatestByKey(
    verifiedAll.filter((ev) => ev.kind === "ci_suite" && ev.ci != null && !isStaleCiEvidence(ev, prEvents, checks)),
    (ev) => (ev.externalUri.trim() ? ev.externalUri.trim().toLowerCase() : ev.ci?.headSha ? `sha:${ev.ci.headSha}` : `id:${ev.id}`),
    (ev) => [parseMs(ev.observedAt) ?? 0, ev.id],
  );

  const pushVerified = (
    events: readonly WorkEvidenceView[],
    checkKind: "pr_merged" | "ci_green",
    prefix: string,
    fmt: (ev: WorkEvidenceView) => { glyph: Pr5GlyphKind; label: string } | null,
  ) => {
    for (const ev of events) {
      const formatted = fmt(ev);
      if (!formatted) continue;
      const check = findMatchingCodeCheck(checks, checkKind, ev);
      const row: Pr5ProofRowView = {
        id: `${prefix}-${ev.id}`,
        glyph: formatted.glyph,
        label: formatted.label,
        checkId: check?.id ?? null,
        required: check?.required ?? true,
        waivable: Boolean(check && check.required && check.status !== "passed" && check.status !== "waived"),
      };
      rows.push(row);
      verifiedRows.push(row);
    }
  };
  pushVerified(prEvents, "pr_merged", "gh-pr", formatVerifiedPrRow);
  pushVerified(ciEvents, "ci_green", "gh-ci", formatVerifiedCiRow);

  let hasUnmatchedPrCheck = false;
  let hasUnmatchedCiCheck = false;

  for (const check of checks) {
    if (isCodeCheckKind(check.kind)) {
      if (check.status !== "passed" && check.status !== "waived") {
        if (check.kind === "pr_merged" && prEvents.length === 0) hasUnmatchedPrCheck = true;
        if (check.kind === "ci_green" && ciEvents.length === 0) hasUnmatchedCiCheck = true;
      }
      continue;
    }
    if (check.kind === "owner_accepted") continue;
    if (check.kind === "artifact_attached") {
      const done = check.status === "passed" || check.status === "waived";
      rows.push({
        id: `check-${check.id}`,
        glyph: done ? "ok" : "hollow",
        label: done ? `${check.label} attached` : `${check.label} not attached yet`,
        checkId: check.id,
        required: check.required,
        waivable: check.required && check.status !== "passed" && check.status !== "waived",
      });
      continue;
    }
    const glyph: Pr5GlyphKind = check.status === "passed" ? "ok" : check.status === "waived" ? "hand" : "hollow";
    rows.push({
      id: `check-${check.id}`,
      glyph,
      label:
        check.status === "waived" && hasText(check.waiveReason) ? `${check.label} (skipped: ${check.waiveReason.trim()})` : check.label,
      checkId: check.id,
      required: check.required,
      waivable: check.required && check.status !== "passed" && check.status !== "waived",
    });
  }

  const emitUnconfirmed =
    options.emitUnconfirmedCode &&
    ((hasUnmatchedPrCheck && prEvents.length === 0) ||
      (hasUnmatchedCiCheck && ciEvents.length === 0 && prEvents.length === 0) ||
      (Boolean(options.unconfirmedFallback) && verifiedRows.length === 0));
  if (emitUnconfirmed) {
    rows.push({
      id: `merge-unconfirmed-${options.threadId}`,
      glyph: "hollow",
      label: "Merge not confirmed",
      checkId: null,
      required: true,
      waivable: false,
    });
  }

  return { rows, githubCaption: computeGithubCaption(verifiedRows), verifiedRows };
}

function isPartOnlyCodeProof(child: WorkItemChildView): boolean {
  const checks = child.proofChecks ?? [];
  return checks.length > 0 && checks.every((c) => isCodeCheckKind(c.kind));
}

function hasVerifiedCodeSuccess(child: WorkItemChildView): boolean {
  const checks = child.proofChecks ?? [];
  const verified = collectVerifiedExternalEvidence(checks, child.evidence ?? []);
  const prs = latestVerifiedPrEvents(verified);
  return verified.some(
    (ev) =>
      (ev.kind === "pr" && (ev.state === "merged" || ev.pr?.mergeState === "merged")) ||
      (ev.kind === "ci_suite" && ev.state === "passed" && !isStaleCiEvidence(ev, prs, checks)),
  );
}

function formatPartNote(child: WorkItemChildView, depChild: WorkItemChildView | undefined, issueStartsAfterKey: string | null): string {
  switch (child.stage) {
    case "done":
    case "in_review":
      return "Finished";
    case "canceled":
      return "Cancelled";
    case "working":
      if (child.plan && child.plan.total > 0) {
        const current = Math.min(child.plan.total, child.plan.done + (child.plan.current ? 1 : 0));
        return `Step ${Math.max(1, current)} of ${child.plan.total}`;
      }
      return "Working";
    case "todo":
    case "backlog":
      if (depChild) {
        if (depChild.stage === "in_review") {
          const verifiedPr = latestVerifiedPrFor(depChild.proofChecks ?? [], depChild.evidence ?? []);
          if (verifiedPr?.pr?.number) {
            return `Starts when PR #${verifiedPr.pr.number} is merged`;
          }
          if (hasUnconfirmedCodeMerge(depChild)) {
            return "Starts when the merge is confirmed";
          }
        }
        return depChild.lead?.displayName ? `Starts when ${depChild.lead.displayName} finishes` : `Starts after ${depChild.key}`;
      }
      if (issueStartsAfterKey) return `Starts after ${issueStartsAfterKey}`;
      return "Not started";
  }
}

function stageIndexOf(stage: WorkStatus): number {
  return STAGE_INDEX[stage];
}

function formatLastMoveLine(detail: WorkItemDetail, nowMs: number, mergedPrNumber: number | null): string | null {
  const isManual = isExplicitManualClose(detail);
  const hasRegression = detail.regressions?.[0];
  if (detail.stage === "done") {
    if (hasRegression?.key) {
      const openedDay = formatOnDayClause(hasRegression.createdAt, nowMs);
      return `${hasRegression.key} was opened${openedDay ? ` ${openedDay}` : ""}`;
    }
    if (isManual) return "Only the lead or you can close an issue by hand";
    if (detail.closureKind !== "verified") return "It closed on an agent’s word, so the tick is grey";
    if (wasOwnerAccepted(detail)) return "Set by your yes, not by an agent";
    if (mergedPrNumber != null && !findDecisionPickEvent(detail)) return "Set by the merge, not by an agent";
  }

  const ev = detail.latestStatusEvent ?? detail.statusHistory[detail.statusHistory.length - 1] ?? null;
  if (!ev) return null;
  const time = formatWorkItemTime(ev.at);
  const dayClause = formatOnDayClause(ev.at, nowMs);

  switch (ev.kind) {
    case "created":
      return `Opened${dayClause ? ` ${dayClause}` : ""} by ${ev.actor.displayName}`;
    case "owner_accepted":
      return time ? `You accepted it at ${time}` : "You accepted it";
    case "manual_close":
      return "Only the lead or you can close an issue by hand";
    case "regression_linked":
      return hasRegression?.key
        ? `${hasRegression.key} was opened${dayClause ? ` ${dayClause}` : ""}`
        : `Updated${dayClause ? ` ${dayClause}` : ""}`;
    case "status_changed": {
      if (isAllRequiredChildrenCanceled(detail) && ev.toStatus === "canceled") {
        return dayClause ? `The last part was cancelled ${dayClause}` : "The last part was cancelled";
      }
      if (!ev.toStatus) return null;
      const toIdx = stageIndexOf(ev.toStatus);
      const fromIdx = ev.fromStatus ? stageIndexOf(ev.fromStatus) : toIdx;
      const verb = toIdx >= 0 && fromIdx >= 0 && toIdx < fromIdx ? "Moved back to" : "Moved to";
      return `${verb} ${normalizeStageLabel(ev.toStatus)}${time ? ` at ${time}` : ""}`;
    }
    case "check_waived":
      return time ? `Check skipped at ${time}` : "Check skipped";
    case "reverted_before_ship":
    case "assignee_changed":
    case "check_updated":
    case "evidence_recorded":
      return ev.toStatus ? `Moved to ${normalizeStageLabel(ev.toStatus)}${time ? ` at ${time}` : ""}` : null;
  }
}

/** Projects full finish-line detail with PR 6 verified GitHub badges and PR 7 strictly gated build chip. */
export function projectPr5IssueDetail(
  detail: WorkItemDetail,
  meta: WorkItemMetaEntry | undefined,
  options: { nowMs?: number; chiefName?: string } = {},
): Pr5IssueDetailView {
  const nowMs = options.nowMs ?? Date.now();
  const chiefName = options.chiefName?.trim() || "Maya";
  const title = meta?.title?.trim() || detail.key;
  const assignees = selectWorkItemAssignees(detail);
  const dod = selectDodProgress(detail);
  const decision = firstOpenDecision(meta);
  const allCanceled = isAllRequiredChildrenCanceled(detail);
  const isManual = isExplicitManualClose(detail);
  const isVerifiedDone = detail.stage === "done" && detail.closureKind === "verified";
  const stageIndex = stageIndexOf(detail.stage);
  const stageBarTone: "verified_done" | "active" = isVerifiedDone ? "verified_done" : "active";

  const projected = projectFinishLine(detail);
  const ordered = orderFinishLineChildrenPr5(projected.children);
  const byId = new Map<number, WorkItemChildView>(ordered.map((e) => [e.child.threadId, e.child]));
  const issueStartsAfterKey = detail.startsAfter?.[0]?.key ?? null;
  const mergedPrNumber = latestMergedPrNumber(detail, ordered);

  const parts: Pr5FinishLinePartView[] = ordered.map((entry, idx) => {
    const child = entry.child;
    const isLead = Boolean(child.lead && assignees.lead && child.lead.id === assignees.lead.id);
    const depId = (child.dependsOnChildIds ?? []).find((id) => id !== child.threadId && byId.has(id));
    const depChild = depId !== undefined ? byId.get(depId) : undefined;
    const nextEntry = ordered[idx + 1];
    const nextDependsOnThis = Boolean(nextEntry && (nextEntry.child.dependsOnChildIds ?? []).includes(child.threadId));
    const connectsToNext: "solid_ok" | "dashed" | null = nextDependsOnThis ? (child.stage === "done" ? "solid_ok" : "dashed") : null;

    const childProof = buildProofRowsWithGitHub(child.proofChecks ?? [], child.evidence ?? [], {
      threadId: child.threadId,
      emitUnconfirmedCode: child.stage === "in_review",
    });

    const codeOnlyDone = child.stage === "done" && isPartOnlyCodeProof(child);
    const codeOnlyVerified = codeOnlyDone && hasVerifiedCodeSuccess(child);
    const hasFailedCi = childProof.verifiedRows.some((row) => row.glyph === "bad");
    const hasClosedOrRevertedPr = childProof.verifiedRows.some((row) => row.glyph === "x");
    let faceTone: Pr5FinishLinePartView["faceTone"] = "todo";
    let cornerGlyph: Pr5FinishLinePartView["cornerGlyph"] = null;
    if (child.stage === "done") {
      faceTone = codeOnlyDone && !codeOnlyVerified ? "hand" : "done";
      cornerGlyph = codeOnlyDone && !codeOnlyVerified ? "hand" : "ok";
    } else if (child.stage === "canceled") {
      faceTone = "x";
      cornerGlyph = "x";
    } else if (child.stage === "in_review") {
      if (hasFailedCi) {
        faceTone = "bad";
        cornerGlyph = "bad";
      } else if (hasClosedOrRevertedPr) {
        faceTone = "rev";
        cornerGlyph = "x";
      } else {
        faceTone = "rev";
        cornerGlyph = "hollow";
      }
    } else if (child.stage === "working") {
      faceTone = "go";
    } else {
      faceTone = "todo";
    }

    const who = child.lead?.displayName ?? "Nobody yet";
    const leadTag = child.lead && isLead ? ", leads" : "";
    const note = formatPartNote(child, depChild, issueStartsAfterKey);
    const subtitle = `${who}${leadTag}. ${note}`;

    return {
      threadId: child.threadId,
      key: child.key,
      title: child.title,
      stage: child.stage,
      lead: child.lead ?? null,
      faceTone,
      cornerGlyph,
      subtitle,
      proofRows: childProof.rows,
      githubCaption: childProof.githubCaption,
      isCanceled: child.stage === "canceled",
      isMuted: child.stage === "todo" || child.stage === "backlog",
      isOptional: entry.isOptional,
      connectsToNext,
    };
  });

  // Amber box (PR 5 rules)
  let amberBox: Pr5AmberBoxView | null = null;
  const attachmentLabel = formatArtifactListLabel(detail, meta);
  if (detail.stage !== "done" && detail.stage !== "canceled") {
    if (decision && hasText(decision.question)) {
      const opts = (decision.options ?? []).filter(hasText).slice(0, 2);
      amberBox = {
        kind: "decision",
        title: decision.question.trim(),
        body: decision.context?.trim() || meta?.action?.trim() || "",
        attachmentLabel,
        equalWeight: false,
        buttons: opts.map((opt, idx) => ({
          id: `choice-${idx}`,
          label: opt.trim(),
          kind: idx === 0 ? "primary" : "secondary",
          action: "pick_choice",
          choice: opt.trim(),
        })),
      };
    } else if (isOnlyOwnerAcceptanceMissingDetail(detail, decision)) {
      const nonCanceledCount = ordered.filter((p) => !p.isCanceled).length;
      const body =
        nonCanceledCount > 1
          ? "All parts are finished. Your yes is the last proof."
          : `${assignees.lead?.displayName ?? "The team"} finished it. Your yes is the last proof.`;
      amberBox = {
        kind: "accept",
        title: "Do you accept it?",
        body,
        attachmentLabel,
        equalWeight: false,
        buttons: [
          { id: "accept", label: "Accept", kind: "primary", action: "accept" },
          { id: "ask-changes", label: "Ask for changes", kind: "secondary", action: "ask_changes" },
        ],
      };
    } else if (allCanceled && !assignees.lead) {
      amberBox = {
        kind: "all_canceled_no_lead",
        title: "Cancel it or add work?",
        body: "All parts were cancelled, and nobody leads this issue.",
        attachmentLabel: null,
        equalWeight: true,
        buttons: [
          { id: "cancel-issue", label: "Cancel issue", kind: "secondary", action: "cancel_issue" },
          { id: "add-work", label: "Add work", kind: "secondary", action: "add_work" },
        ],
      };
    }
  }

  // Parent-level proof rows (excluding owner_accepted)
  const parentProof = buildProofRowsWithGitHub(detail.proofChecks, detail.evidence, {
    threadId: detail.threadId,
    emitUnconfirmedCode: detail.stage === "in_review" && parts.length === 0,
    unconfirmedFallback: hasUnconfirmedCodeMerge(detail) && !parts.some((p) => p.proofRows.length > 0),
  });
  const parentProofRows = parentProof.rows;
  const parentGithubCaption = parentProof.githubCaption;

  // Deterministic bold+rest sentence when no amber box is shown
  let sentence: Pr5IssueDetailView["sentence"] = null;
  if (!amberBox) {
    const activeParts = ordered.filter((p) => !p.isCanceled);
    const donePartsCount = activeParts.filter((p) => p.child.stage === "done").length;
    const partsCountSentence =
      activeParts.length > 1 ? ` ${donePartsCount} of ${activeParts.length} parts ${donePartsCount === 1 ? "is" : "are"} done.` : "";
    const workingParts = activeParts.filter((p) => p.child.stage === "working");
    const leadSentence = assignees.lead ? `${assignees.lead.displayName} leads it.` : "Nobody leads it yet.";

    if (detail.stage === "done") {
      const reg = detail.regressions?.[0];
      const doneAt = detail.firstDoneAt ?? detail.latestStatusEvent?.at;
      if (reg?.key) {
        sentence = { bold: "Done, but the problem came back.", rest: `The new work is in ${reg.key}.` };
      } else if (isManual) {
        sentence = { bold: "Closed by hand.", rest: "It had no required proof and no parts." };
      } else if (detail.closureKind !== "verified") {
        sentence = { bold: "Done.", rest: "It closed before proof was saved." };
      } else {
        const pick = findDecisionPickEvent(detail);
        const onDay = formatOnDayClause(doneAt, nowMs);
        const time = formatWorkItemTime(doneAt);
        const when = onDay && time ? `${onDay} at ${time}` : onDay || time;
        if (pick) {
          sentence = { bold: "Done.", rest: when ? `You picked ${pick} ${when}.` : `You picked ${pick}.` };
        } else if (wasOwnerAccepted(detail)) {
          sentence = { bold: "Done.", rest: when ? `You accepted it ${when}.` : "You accepted it." };
        } else if (mergedPrNumber != null) {
          sentence = { bold: "Done.", rest: when ? `PR #${mergedPrNumber} was merged ${when}.` : `PR #${mergedPrNumber} was merged.` };
        } else {
          sentence = { bold: "Done.", rest: when ? `Finished ${when}.` : "" };
        }
      }
    } else if (allCanceled && assignees.lead) {
      sentence = {
        bold: "All parts were cancelled, so this is not done.",
        rest: `${assignees.lead.displayName} is asked to cancel the issue or add work.`,
      };
    } else if (detail.stage === "in_review") {
      const allVerified = [...parentProof.verifiedRows, ...parts.flatMap((p) => p.proofRows.filter((r) => r.id.startsWith("gh-")))];
      const latestPr =
        latestVerifiedPrFor(detail.proofChecks, detail.evidence) ??
        pickNewestEvidence(
          activeParts
            .map((e) => latestVerifiedPrFor(e.child.proofChecks ?? [], e.child.evidence ?? []))
            .filter((ev): ev is WorkEvidenceView => ev != null),
        );
      const prNum = latestPr?.pr?.number;
      const reverted = allVerified.find((r) => r.label.endsWith("reverted"));
      const unmerged = allVerified.find((r) => r.id.startsWith("gh-pr-") && r.glyph !== "ok");
      const rest = allVerified.some((r) => r.glyph === "bad")
        ? prNum != null
          ? `Checks failed on PR #${prNum}.`
          : "Checks failed."
        : reverted
          ? prNum != null
            ? `PR #${prNum} was reverted before it shipped.`
            : "The merge was reverted before it shipped."
          : unmerged && prNum != null
            ? `PR #${prNum} is not merged yet.`
            : hasUnconfirmedCodeMerge(detail)
              ? "The merge is not confirmed."
              : "Its proof is still missing.";
      sentence = { bold: "Finished, but not done.", rest };
    } else if (detail.stage === "working") {
      if (workingParts.length === 1) {
        const part = workingParts[0]!.child;
        const who = part.lead?.displayName ?? assignees.lead?.displayName ?? "Someone";
        const bold =
          part.plan && part.plan.total > 0
            ? `${who} is on step ${Math.max(1, Math.min(part.plan.total, part.plan.done + (part.plan.current ? 1 : 0)))} of ${part.plan.total}.`
            : `${who} is working.`;
        sentence = { bold, rest: partsCountSentence.trim() };
      } else if (workingParts.length >= 2) {
        const names = [...new Set(workingParts.map((p) => p.child.lead?.displayName).filter(hasText))];
        const bold = names.length >= 2 ? `${names[0]} and ${names[1]} are working.` : "Work is moving.";
        sentence = { bold, rest: partsCountSentence.trim() };
      } else if (ordered.length === 0 && assignees.lead) {
        sentence = { bold: `${assignees.lead.displayName} is working.`, rest: "It has no required proof and no parts." };
      } else {
        sentence = { bold: "Nobody is working on it now.", rest: leadSentence };
      }
    } else if (detail.stage === "canceled") {
      sentence = { bold: "Cancelled.", rest: "It is off the board and still searchable." };
    } else {
      const rest = issueStartsAfterKey
        ? `It starts after ${issueStartsAfterKey}.`
        : detail.regressionOf?.key
          ? `${detail.regressionOf.key} came back. ${leadSentence}`
          : leadSentence;
      sentence = { bold: "Not started.", rest };
    }
  }

  // Accepted by you row (strictly below the thin 1px rule, only when an owner_accepted check exists)
  const activePartsCount = ordered.filter((p) => !p.isCanceled).length;
  const ownerCheck = ownerAcceptedCheckOf(detail);
  const ownerPendingSubtitle =
    activePartsCount === 0
      ? "After the work is finished"
      : activePartsCount === 1
        ? "After the part is finished"
        : activePartsCount === 2
          ? "After both parts are finished"
          : `After all ${formatCountWord(activePartsCount)} parts are finished`;
  const ownerAcceptedRow: Pr5OwnerAcceptedRowView | null = ownerCheck
    ? {
        checkId: ownerCheck.id,
        glyph:
          ownerCheck.status === "passed"
            ? "ok"
            : ownerCheck.status === "waived"
              ? "hand"
              : detail.stage === "in_review"
                ? "need"
                : "hollow",
        label: "Accepted by you",
        subtitle:
          ownerCheck.status === "passed"
            ? formatWorkItemDayAndTime(ownerCheck.satisfiedAt, nowMs) || "Accepted"
            : ownerCheck.status === "waived"
              ? hasText(ownerCheck.waiveReason)
                ? `Skipped: ${ownerCheck.waiveReason.trim()}`
                : "Skipped"
              : detail.stage === "in_review"
                ? amberBox?.kind === "decision"
                  ? "Waiting for your pick"
                  : "Waiting for your yes"
                : ownerPendingSubtitle,
        connectsToFinish: ownerCheck.status === "passed" ? "solid_ok" : "dashed",
      }
    : null;

  // Finish row
  const requiredChildrenCount = projected.requiredTotal;
  const showCloseByHand =
    detail.stage !== "done" &&
    detail.stage !== "canceled" &&
    detail.stage !== "backlog" &&
    dod.requiresManualClose &&
    requiredChildrenCount === 0 &&
    !ownerCheck &&
    !allCanceled;

  let finishGlyph: Pr5GlyphKind = "hollow";
  let finishTitle = "Done when";
  let finishSubtitle = "";

  if (detail.stage === "done") {
    finishGlyph = isVerifiedDone ? "ok" : "hand";
    finishTitle = "Done";
    const when = formatWorkItemDayAndTime(detail.firstDoneAt ?? detail.latestStatusEvent?.at, nowMs);
    if (isManual) {
      finishSubtitle = when ? `Closed by you, ${when}` : "Closed by you";
    } else {
      finishSubtitle = when || "Done";
    }
  } else if (allCanceled) {
    finishGlyph = "ask";
    finishTitle = "Not done";
    finishSubtitle = assignees.lead ? `Waiting for ${assignees.lead.displayName}` : "Waiting for you";
  } else if (detail.stage === "canceled") {
    finishGlyph = "x";
    finishTitle = "Cancelled";
    finishSubtitle = formatWorkItemDayAndTime(detail.latestStatusEvent?.at, nowMs);
  } else if (ordered.length === 0 && dod.requiresManualClose) {
    finishSubtitle = assignees.lead ? `${assignees.lead.displayName} or you close it` : "The lead or you close it";
  } else if (ownerCheck && ownerCheck.status !== "passed" && ownerCheck.status !== "waived") {
    finishSubtitle = decision ? "You pick one" : "You accept it";
  } else if (detail.stage === "in_review" && hasUnconfirmedCodeMerge(detail)) {
    finishSubtitle = "The merge is confirmed";
  } else if (activePartsCount === 1) {
    finishSubtitle = "This part is done";
  } else if (activePartsCount === 2) {
    finishSubtitle = "Both parts are done";
  } else if (activePartsCount > 2) {
    finishSubtitle = `All ${formatCountWord(activePartsCount)} parts are done`;
  } else {
    finishSubtitle = "Required proof is saved";
  }

  // Build chip (strictly gated on Done + buildTrackingEnabled === true)
  const buildChip: Pr5BuildChipView | null =
    detail.stage === "done" && detail.buildTrackingEnabled === true
      ? hasText(detail.shippedLabel)
        ? { label: detail.shippedLabel.trim(), isShipped: true }
        : { label: hasText(detail.buildLabel) ? detail.buildLabel.trim() : "Not in a build yet", isShipped: false }
      : null;

  // Regression chip
  const foundReg = detail.regressions?.[0];
  const regressionChip: Pr5RegressionChipView | null = foundReg
    ? { kind: "found", label: `Regression found: ${foundReg.key}`, targetThreadId: foundReg.threadId, targetKey: foundReg.key }
    : detail.regressionOf
      ? {
          kind: "of",
          label: `Regression of ${detail.regressionOf.key}`,
          targetThreadId: detail.regressionOf.threadId,
          targetKey: detail.regressionOf.key,
        }
      : null;

  return {
    threadId: detail.threadId,
    key: detail.key,
    title,
    stage: detail.stage,
    stageIndex,
    stageBarTone,
    lead: assignees.lead,
    helpers: assignees.helpers,
    sentence,
    amberBox,
    parts,
    parentProofRows,
    parentGithubCaption,
    showRuleBeforeFinish: parts.length > 0 || parentProofRows.length > 0,
    ownerAcceptedRow,
    finishRow: {
      glyph: finishGlyph,
      title: finishTitle,
      subtitle: finishSubtitle,
      showCloseByHand,
    },
    buildChip,
    regressionChip,
    lastMoveLine: formatLastMoveLine(detail, nowMs, mergedPrNumber),
    composerPlaceholder: assignees.lead?.displayName ? `Message ${assignees.lead.displayName}` : `Message ${chiefName}`,
    canCancel: detail.stage !== "canceled" && detail.stage !== "done",
    allRequiredCanceled: allCanceled,
  };
}

/** Projects search results for the `"Older issues"` panel/screen strictly within PR 5 scope. */
export function projectPr5OlderIssues(
  hits: readonly WorkItemSearchHit[],
  options: { query?: string; nowMs?: number; doneWindowDays?: number } = {},
): Pr5OlderIssueRowView[] {
  const nowMs = options.nowMs ?? Date.now();
  const hasQuery = Boolean(options.query?.trim());
  const filtered = hasQuery ? hits : hits.filter((hit) => hit.isOlderDone || hit.workItem.stage === "canceled");

  return filtered.map((hit) => {
    const wi = hit.workItem;
    const day = formatWorkItemDay(
      wi.stage === "done" ? (wi.firstDoneAt ?? wi.latestStatusEvent?.at ?? hit.updatedAt) : (wi.latestStatusEvent?.at ?? hit.updatedAt),
      nowMs,
      { todayMode: "today" },
    );

    if (wi.stage === "canceled") {
      return {
        threadId: hit.threadId,
        key: wi.key,
        title: hit.title || wi.key,
        subtitle: day ? `Cancelled ${day}` : "Cancelled",
        glyph: "x",
        stage: wi.stage,
      };
    }
    if (wi.stage === "done") {
      if (isExplicitManualClose(wi)) {
        return {
          threadId: hit.threadId,
          key: wi.key,
          title: hit.title || wi.key,
          subtitle: day ? `Closed by hand ${day}` : "Closed by hand",
          glyph: "hand",
          stage: wi.stage,
        };
      }
      if (wi.closureKind !== "verified") {
        return {
          threadId: hit.threadId,
          key: wi.key,
          title: hit.title || wi.key,
          subtitle: day ? `Done ${day}` : "Done",
          glyph: "hand",
          stage: wi.stage,
        };
      }
      if (wasOwnerAccepted(wi)) {
        return {
          threadId: hit.threadId,
          key: wi.key,
          title: hit.title || wi.key,
          subtitle: day ? `You accepted it ${day}` : "You accepted it",
          glyph: "ok",
          stage: wi.stage,
        };
      }
      if (/^(\d+ of \d+ merged|PR #\d+ merged)\b/i.test(wi.statusLine ?? "")) {
        return {
          threadId: hit.threadId,
          key: wi.key,
          title: hit.title || wi.key,
          subtitle: day ? `Merged ${day}` : "Merged",
          glyph: "ok",
          stage: wi.stage,
        };
      }
      return {
        threadId: hit.threadId,
        key: wi.key,
        title: hit.title || wi.key,
        subtitle: day ? `Done ${day}` : "Done",
        glyph: "ok",
        stage: wi.stage,
      };
    }

    const card = projectPr5BoardCard(
      wi,
      {
        threadId: hit.threadId,
        key: wi.key,
        title: hit.title,
        taskId: null,
        decision: null,
        action: null,
        artifacts: [],
        roomLastAt: null,
      },
      { nowMs },
    );
    return {
      threadId: hit.threadId,
      key: wi.key,
      title: hit.title || wi.key,
      subtitle: `${normalizeStageLabel(wi.stage)} · ${card.statusText}`,
      glyph: card.glyph,
      stage: wi.stage,
    };
  });
}

export interface ProjectLegacyOlderIssuesFallbackOptions {
  spaceId?: number | null;
  query?: string;
  doneWindowDays?: number;
  nowMs?: number;
  excludeThreadIds?: ReadonlySet<number>;
}

/**
 * Fallback projection for legacy closed/archived tasks when threads lack `workItem` projections.
 * Strictly requires `iss.threadRoom != null` (never substitutes `TaskId` for `RoomId`) and never
 * leaks recent Done (`<= doneWindowDays`) or undated Done items into pre-search results.
 */
export function projectLegacyOlderIssuesFallback(
  issues: readonly Issue[],
  options: ProjectLegacyOlderIssuesFallbackOptions = {},
): Pr5OlderIssueRowView[] {
  const spaceId = options.spaceId ?? null;
  const q = options.query?.trim().toLowerCase() ?? "";
  const doneWindowDays = options.doneWindowDays ?? DEFAULT_DONE_WINDOW_DAYS;
  const nowMs = options.nowMs ?? Date.now();
  const cutoffMs = nowMs - doneWindowDays * MS_PER_DAY;
  const seen = new Set<number>(options.excludeThreadIds);
  const rows: Pr5OlderIssueRowView[] = [];

  for (const iss of issues) {
    const rid = iss.threadRoom;
    if (rid == null || rid <= 0) continue;
    if (spaceId != null && iss.spaceId != null && iss.spaceId !== spaceId) continue;
    if (iss.kind === "finding") continue;
    if (seen.has(rid)) continue;

    if (!q) {
      if (iss.status === "canceled") {
        // Always include cancelled items pre-search.
      } else if (iss.status === "done") {
        const doneMs = parseMs(iss.doneAt ?? iss.updated);
        if (doneMs === null || doneMs >= cutoffMs) continue;
      } else {
        continue;
      }
    } else if (!`${iss.key} ${iss.title}`.toLowerCase().includes(q)) {
      continue;
    }

    seen.add(rid);
    rows.push({
      threadId: rid,
      key: iss.key,
      title: iss.title,
      subtitle: iss.status === "canceled" ? "Cancelled" : iss.status === "done" ? "Done" : iss.status,
      glyph: iss.status === "canceled" ? "x" : iss.status === "done" ? "hand" : "hollow",
      stage: iss.status === "canceled" ? "canceled" : iss.status === "done" ? "done" : "working",
    });
  }

  return rows;
}

export { DEFAULT_DONE_WINDOW_DAYS };
