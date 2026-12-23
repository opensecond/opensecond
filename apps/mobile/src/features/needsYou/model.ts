import {
  TASK_KEY_PATTERN,
  taskKey,
  type Approval,
  type Decision,
  type Issue,
  type NeedKind,
  type OpenSecondState,
  type Project,
  type WorkRow,
} from "@/api";
import {
  amountText,
  approvalGroups,
  approvalsWaitingOnYou,
  fileLine,
  isFixedCore,
  kindName,
  agentName as approvalAgentName,
} from "@/features/approvals/model";
import { daysFromToday, parseDay, parseInstant } from "@/format/time";

// What waits on you, as Needs you reads it: the state's working rows that wait on you,
// grouped by project (the default) or, by your pick, by when you have to decide, the cheap ones first.

/** When you have to decide: Today (overdue too), This week (7 days), This month (30), Later (folded, counted nowhere). */
export type When = "today" | "week" | "month" | "later";

const whenOrder: readonly When[] = ["today", "week", "month", "later"];

export const whenNames: Record<When, string> = { today: "Today", week: "This week", month: "This month", later: "Later" };

/** An ask with no date yet is This week, the server's default. */
export function whenOf(day: string | null | undefined, now: Date = new Date()): When {
  const date = parseDay(day);
  if (!date) return "week";
  const days = daysFromToday(date, now);
  return days <= 0 ? "today" : days <= 6 ? "week" : days <= 30 ? "month" : "later";
}

/** A paused project's asks wait with Later. */
export function rowWhen(row: WorkRow, now: Date = new Date()): When {
  return row.paused ? "later" : whenOf(row.decideBy, now);
}

/** What it costs you, as the small label on its card. */
export const kindNames: Record<NeedKind, string> = { approve: "Quick yes", choose: "Read & decide", do: "Only you" };

const kindRank: Record<NeedKind, number> = { approve: 0, choose: 1, do: 2 };

const isWaiting = (row: WorkRow): boolean => row.state === "waiting";

const staleMs = 12 * 3_600_000;

/** Not re-checked in 12 hours: it may be outdated (OpenSecond re-checks it on its own). */
export function isStale(row: WorkRow, now: Date = new Date()): boolean {
  const checked = parseInstant(row.checked ?? row.at);
  return isWaiting(row) && checked !== null && now.getTime() - checked.getTime() > staleMs;
}

/** An ask's own check: not re-checked in 12 hours, so it may be outdated. */
export function askIsStale(decision: Decision, updated: string, now: Date = new Date()): boolean {
  const checked = parseInstant(decision.checked ?? decision.asked ?? updated);
  return checked !== null && now.getTime() - checked.getTime() > staleMs;
}

/** A task key in an action's words, not run on from a word before it. */
const keyInAction = new RegExp(`(?:^|[^\\p{L}\\p{N}_])${TASK_KEY_PATTERN}`, "u");

/**
 * The task whose ask a task stands for. A task without a decision whose action names another task's key ("One yes on <key>…")
 * stands for that one's ask, or for nothing once that one no longer waits.
 */
export function askOf(task: Issue, issues: readonly Issue[]): Issue | null {
  if (task.decision) return task;
  const match = keyInAction.exec(task.action ?? "");
  const id = match ? Number(match[1]) : task.id;
  const other = id === task.id ? undefined : issues.find((i) => i.id === id);
  if (!other) return task;
  return other.status === "waiting" && (other.decision || other.action) ? other : null;
}

/** Waiting on you for real: not just acted on, and not standing for an ask that no longer waits. */
function waitsOnHim(task: number | null | undefined, issues: readonly Issue[], gone: ReadonlySet<number>): boolean {
  if (task == null || gone.has(task)) return false;
  const issue = issues.find((i) => i.id === task);
  return issue ? askOf(issue, issues) !== null : true;
}

/** A row standing for another row's ask: that row answers it, so this one would be the same ask twice. */
function isCopy(row: WorkRow, rows: readonly WorkRow[], issues: readonly Issue[]): boolean {
  const issue = issues.find((i) => i.id === row.task);
  const ask = issue ? askOf(issue, issues) : null;
  return ask !== null && ask.id !== row.task && rows.some((r) => r.task === ask.id);
}

/** What waits on you, Later included, copies left out. */
export function needsRows(state: OpenSecondState | undefined, gone: ReadonlySet<number>): WorkRow[] {
  const issues = state?.issues ?? [];
  const rows = (state?.working ?? []).filter((r) => isWaiting(r) && waitsOnHim(r.task, issues, gone));
  return rows.filter((r) => !isCopy(r, rows, issues));
}

/**
 * The tab's badge: the Needs you page's sections without Later, counted from the same groups (as the reference client
 * counts), and the approval requests waiting on you (the page's Approvals row).
 */
export function needsCount(state: OpenSecondState | undefined, gone: ReadonlySet<number>, now: Date = new Date()): number {
  const asks = needsGroups(needsRows(state, gone), now)
    .filter((g) => g.when !== "later")
    .reduce((n, g) => n + g.rows.length, 0);
  return asks + approvalsWaitingOnYou(state);
}

/** What waits on you as every count of it says it: the total, the asks left for later and, from the server, its parts. */
export interface NeedsSummary {
  total: number;
  later: number;
  /** The server's split of the total; null from an older server. */
  parts: { tasks: number; subtasks: number; sessions: number; approvals: number } | null;
}

/**
 * What waits on you: the server's one count (state.needs) when it sends it, so the tab's badge, the Tasks row and the
 * rooms say the same number; less the asks you just answered here, which the server still counts until its next state.
 * An older server: counted here, as the Needs you page counts (`needsCount`).
 */
export function needsSummary(state: OpenSecondState | undefined, gone: ReadonlySet<number>, now: Date = new Date()): NeedsSummary {
  const later = (rows: readonly WorkRow[]) => rows.filter((r) => rowWhen(r, now) === "later").length;
  const server = state?.needs;
  if (!server) {
    return { total: needsCount(state, gone, now), later: later(needsRows(state, gone)), parts: null };
  }
  const kept = needsRows(state, gone);
  const all = gone.size === 0 ? kept : needsRows(state, new Set());
  const answered = all.length - later(all) - (kept.length - later(kept));
  return {
    total: Math.max(0, server.total - answered),
    later: server.later,
    parts: {
      tasks: Math.max(0, server.tasks - answered),
      subtasks: server.subtasks ?? 0,
      sessions: server.sessions,
      approvals: server.approvals,
    },
  };
}

/**
 * The Tasks list's Needs you section says why it holds fewer than the row's number: asks on subtasks show inside their
 * parent task. "+7 in subtasks"; null when none (or an older server).
 */
export function subtasksNote(needs: NeedsSummary): string | null {
  const n = needs.parts?.subtasks ?? 0;
  return n > 0 ? `+${n} in subtasks` : null;
}

/** "51 need you · 8 later"; null when nothing waits, now or later. */
export function needsLineText(needs: NeedsSummary): string | null {
  if (needs.total === 0 && needs.later === 0) return null;
  const head = `${needs.total} ${needs.total === 1 ? "needs" : "need"} you`;
  return needs.later > 0 ? `${head} · ${needs.later} later` : head;
}

/** "43 tasks · 2 sessions · 6 approvals", the parts that aren't zero; null without the server's split. */
export function needsPartsText(needs: NeedsSummary): string | null {
  if (!needs.parts) return null;
  const { tasks, sessions, approvals } = needs.parts;
  const part = (n: number, one: string, many: string) => (n > 0 ? `${n} ${n === 1 ? one : many}` : null);
  const text = [part(tasks, "task", "tasks"), part(sessions, "session", "sessions"), part(approvals, "approval", "approvals")]
    .filter(Boolean)
    .join(" · ");
  return text === "" ? null : text;
}

export interface NeedsGroup {
  when: When;
  rows: WorkRow[];
}

/** How Needs you is grouped: by project (the default) or by when you have to decide. */
export type NeedsGrouping = "project" | "when";

/** One project's asks: its name ("Other" for those with no project) and its rows, most urgent first. */
export interface ProjectGroup {
  pid: number | null;
  name: string;
  rows: WorkRow[];
}

const whenRank = (row: WorkRow, now: Date) => whenOrder.indexOf(rowWhen(row, now));

/** By code point, as the reference client compares: "~" (no date) after every day ("localeCompare" puts it first). */
const order = (a: string, b: string): number => (a < b ? -1 : a > b ? 1 : 0);

/** Most urgent first: by when you have to decide (overdue first), then the cheap ones, then the newest ask. */
export function byUrgency(rows: readonly WorkRow[], now: Date = new Date()): WorkRow[] {
  const rank = (r: WorkRow) => kindRank[r.need ?? "choose"] ?? 0;
  return [...rows].sort(
    (a, b) =>
      whenRank(a, now) - whenRank(b, now) ||
      order(a.decideBy ?? "~", b.decideBy ?? "~") ||
      rank(a) - rank(b) ||
      order(b.asked ?? "", a.asked ?? ""),
  );
}

/**
 * Needs you by project, Later left out (it folds on its own): each project's asks most urgent first, the projects in the
 * order of their most urgent ask, Other (no project, or one the state doesn't have) last. Their counts add up to the badge.
 */
export function projectGroups(rows: readonly WorkRow[], projects: readonly Project[], now: Date = new Date()): ProjectGroup[] {
  const names = new Map(projects.map((p) => [p.id, p.name]));
  const groups: ProjectGroup[] = [];
  for (const row of byUrgency(rows, now).filter((r) => rowWhen(r, now) !== "later")) {
    const pid = row.pid != null && names.has(row.pid) ? row.pid : null;
    const group = groups.find((g) => g.pid === pid);
    if (group) group.rows.push(row);
    else groups.push({ pid, name: pid == null ? "Other" : names.get(pid)!, rows: [row] });
  }
  return [...groups.filter((g) => g.pid != null), ...groups.filter((g) => g.pid == null)];
}

/** By when you have to decide; in each, a quick yes first, then a read and a pick, then what only you can do; then the soonest. */
export function needsGroups(rows: readonly WorkRow[], now: Date = new Date()): NeedsGroup[] {
  const rank = (r: WorkRow) => kindRank[r.need ?? "choose"] ?? 0;
  const sorted = [...rows].sort(
    (a, b) => rank(a) - rank(b) || order(a.decideBy ?? "~", b.decideBy ?? "~") || order(b.asked ?? "", a.asked ?? ""),
  );
  return whenOrder.map((when) => ({ when, rows: sorted.filter((r) => rowWhen(r, now) === when) })).filter((group) => group.rows.length > 0);
}

/** The line in bold on a card: what you should do, or the ask of the task it stands for. */
export function cardAction(row: WorkRow, issues: readonly Issue[]): string {
  const issue = issues.find((i) => i.id === row.task);
  const target = issue ? askOf(issue, issues) : null;
  const other = target && target.id !== row.task ? (target.action ?? (target.decision ? askText(target.decision).summary : null)) : null;
  return other ?? row.action ?? row.line ?? "Open it to see what OpenSecond needs";
}

export interface CardAnswers {
  /** The task the answer goes to: the row's own, or the one its action names. */
  task: number;
  options: string[];
  decision: Decision | null;
}

/**
 * The answers right on a card: only for a quick yes or something only you can do, checked lately; a pick between options
 * opens on its page, to read first, and so does an X reply. No options and no decision: you say you did it ("Done").
 */
export function cardAnswers(row: WorkRow, issues: readonly Issue[], now: Date = new Date()): CardAnswers | null {
  if (!isWaiting(row) || row.need === "choose" || isStale(row, now) || !row.action || row.task == null) return null;
  // An X reply is posted from its page (the post, the replies to pick from), never closed with "I did it" from here.
  if (row.reply?.x != null) return null;
  const own = issues.find((i) => i.id === row.task);
  const target = own ? askOf(own, issues) : null;
  if (own && !target) return null;
  const task = target?.id ?? row.task;
  const decision = target?.decision ?? null;
  const options = decision?.options ?? (task === row.task ? (row.options ?? []) : []);
  if (options.length === 0 && decision !== null) return null;
  return { task, options, decision };
}

/** The message an answer starting "Send" puts on the clipboard: the draft OpenSecond prepared, when the ask has one. */
export function draftToCopy(choice: string, decision: Decision | null): string | null {
  if (!decision || !choice.trim().toLowerCase().startsWith("send")) return null;
  return askText(decision).draft;
}

/** "Done" on something only you can do (a login, a call) reads "I did it"; the server still gets "Done". */
export function answerLabel(option: string): string {
  return option.trim().toLowerCase() === "done" ? "I did it" : option;
}

/** OpenSecond's question split for reading: what it is about, the draft it prepared (the quoted message), anything after. */
export interface AskText {
  summary: string;
  draftLabel: string | null;
  draft: string | null;
  after: string;
}

export function askText(decision: Decision): AskText {
  const question = decision.question ?? "";
  if (decision.draft) return { summary: question, draftLabel: null, draft: decision.draft, after: "" };
  return splitAsk(question);
}

/**
 * The draft starts after a "Draft reply to Abdullah:" line, or at a quote that opens a line, and runs to the last closing
 * quote (quotes inside it are fine). A short quoted phrase in the summary is not a draft.
 */
export function splitAsk(question: string): AskText {
  const whole: AskText = { summary: question, draftLabel: null, draft: null, after: "" };
  const label = /^([^\n]{0,60}[Dd]raft[^\n]{0,60}):[ \t]*$/m.exec(question);
  const from = label ? label.index + label[0].length : /^[ \t]*["“]/m.exec(question)?.index;
  if (from === undefined) return whole;
  const openAt = question.slice(from).search(/["“]/);
  if (openAt < 0) return whole;
  const open = from + openAt;
  const close = Math.max(question.lastIndexOf('"'), question.lastIndexOf("”"));
  if (close - open <= 40) return whole;
  return {
    summary: question.slice(0, label ? label.index : from).trim(),
    draftLabel: label?.[1] ?? null,
    draft: question.slice(open + 1, close),
    after: question.slice(close + 1).trim(),
  };
}

// =============================================================================
// Focus Deck, 4 Typed Decision Gates, 3 Risk Tiers, & Project-Blocked Ordering
// =============================================================================

/** The 4 typed decision gates replacing generic prompts. */
export type DecisionGate = "approve" | "choose" | "handoff" | "verify";

/** 1 = reversible (silent + Undo), 2 = external/visible (consequence preview), 3 = high-stakes/irreversible (1.2s hold). */
export type RiskTier = 1 | 2 | 3;

/** Segmented filter over decision cost. */
export type DecisionWeight = "all" | "quick" | "choices" | "only-you";

export const DECISION_WEIGHT_OPTIONS: readonly { value: DecisionWeight; label: string }[] = [
  { value: "all", label: "All" },
  { value: "quick", label: "Quick" },
  { value: "choices", label: "Choices" },
  { value: "only-you", label: "Only you" },
];

export interface GateMeta {
  short: string;
  full: string;
  tone: "needsYou" | "working" | "warning" | "done";
  icon: "checkmark-circle-outline" | "options-outline" | "hand-left-outline" | "shield-checkmark-outline";
}

const GATE_META: Record<DecisionGate, GateMeta> = {
  approve: { short: "Approve", full: "Approve / Commit", tone: "needsYou", icon: "checkmark-circle-outline" },
  choose: { short: "Choose", full: "Choose / Compare", tone: "working", icon: "options-outline" },
  handoff: { short: "Take Over", full: "Take Over / Handoff", tone: "warning", icon: "hand-left-outline" },
  verify: { short: "Verify", full: "Verify / Audit", tone: "done", icon: "shield-checkmark-outline" },
};

export function gateMeta(gate: DecisionGate): GateMeta {
  return GATE_META[gate];
}

const VERIFY_PATTERN = /\b(verify|audit|review|publish|release notes|changelog|inspect)\b/i;
const FINANCIAL_PATTERN =
  /(?:€|\$|£)\s?\d|\b\d+(?:\.\d+)?\s?(?:EUR|USD|GBP)\b|\b(pay|payment|charge|purchase|billing|wire transfer|provision\b.*\/mo)\b/i;
const DESTRUCTIVE_PATTERN = /\b(delete|drop|destroy|wipe|purge|terminate|permanently remove|irreversible|force[- ]push)\b/i;
const SECURITY_PATTERN = /\b(revoke|rotate secret|private key|api key|account security|password reset|grant admin)\b/i;
const APPROVAL_HIGH_STAKES_PATTERN =
  /\b(delete|drop|destroy|wipe|purge|revoke|terminate|irreversible|billing|charge|wire|transfer|prod(?:uction)?\s+db)\b/i;

/** Infers the typed decision gate for a task WorkRow + its target Issue. */
export function gateOfRow(row: WorkRow, issue?: Issue | null): DecisionGate {
  const decision = issue?.decision ?? null;
  const kind = row.need ?? decision?.kind ?? null;
  const hasDraft = Boolean(row.draft || (decision ? askText(decision).draft : null));
  const richChoices = (decision?.choices?.filter((c) => Boolean(c.title)).length ?? 0) > 1;
  const multiOptions = (decision?.options?.length ?? 0) > 2 && !hasDraft;
  if (kind === "do") return "handoff";
  if (kind === "choose" || richChoices || multiOptions) return "choose";
  if (row.reply?.x != null) return "verify";
  const text = [row.action, row.title, decision?.question].filter(Boolean).join(" ");
  if (!hasDraft && VERIFY_PATTERN.test(text)) return "verify";
  return "approve";
}

/** Infers the typed decision gate for an external Approval request. */
export function gateOfApproval(approval: Approval): DecisionGate {
  if (approval.kind === "post" || approval.kind === "deploy" || approval.kind === "merge") return "verify";
  return "approve";
}

/** Classifies an Approval into Risk Tier 2 (preview + 1-tap) or Tier 3 (1.2s hold-to-confirm). */
export function riskTierOfApproval(approval: Approval): RiskTier {
  if (isFixedCore(approval.kind)) return 3;
  if (approval.amountCents != null && approval.amountCents > 0) return 3;
  if (APPROVAL_HIGH_STAKES_PATTERN.test([approval.summary, approval.target].join(" "))) return 3;
  return 2;
}

/** Classifies a task ask into Risk Tier 2 or Tier 3 based on financial, destructive, or credential stakes. */
export function riskTierOfRow(row: WorkRow, issue: Issue | null | undefined, gate: DecisionGate): RiskTier {
  const text = [row.action, row.title, issue?.decision?.question, issue?.decision?.context, ...(issue?.decision?.notes ?? [])]
    .filter(Boolean)
    .join(" ");
  if (FINANCIAL_PATTERN.test(text) || DESTRUCTIVE_PATTERN.test(text)) return 3;
  if (gate !== "handoff" && SECURITY_PATTERN.test(text)) return 3;
  return 2;
}

/** Maps gate + risk tier to the 4-way Decision Weight filter segment. */
export function weightOfItem(gate: DecisionGate, tier: RiskTier): Exclude<DecisionWeight, "all"> {
  if (tier === 3 || gate === "handoff") return "only-you";
  if (gate === "choose") return "choices";
  return "quick";
}

/** Whether a task ask is actively blocking agent work or overdue/hard-due today. */
export function isBlockingRow(row: WorkRow, issues: readonly Issue[], now: Date = new Date()): boolean {
  if (rowWhen(row, now) === "later") return false;
  const issue = row.task != null ? issues.find((i) => i.id === row.task) : undefined;
  const holdsOther =
    row.task != null && issues.some((i) => i.id !== row.task && i.status !== "done" && i.status !== "canceled" && i.live?.by === row.task);
  if (holdsOther) return true;
  if (row.live?.alarm === true || issue?.live?.alarm === true) return true;
  if (row.live?.run != null || issue?.live?.run != null || Boolean(row.thread)) return true;
  const day = parseDay(row.decideBy);
  if (day) {
    const days = daysFromToday(day, now);
    if (days < 0) return true;
    if (days === 0 && (row.hardBy === true || issue?.hardDeadline === true)) return true;
  }
  if (issue?.priority === 1 && rowWhen(row, now) === "today") return true;
  return false;
}

/** Whether an Approval request is blocking right now (fixed core, active run, held task, or expiring within 24h). */
export function isBlockingApproval(approval: Approval, issues: readonly Issue[], now: Date = new Date()): boolean {
  if (isFixedCore(approval.kind)) return true;
  const linked = approval.task != null ? issues.find((i) => i.id === approval.task) : undefined;
  if (linked?.live?.run != null) return true;
  if (
    approval.task != null &&
    issues.some((i) => i.id !== approval.task && i.status !== "done" && i.status !== "canceled" && i.live?.by === approval.task)
  ) {
    return true;
  }
  const expires = parseInstant(approval.expiresAt);
  if (expires && expires.getTime() - now.getTime() <= 24 * 3_600_000) return true;
  return false;
}

export interface NeedsItemBase {
  itemKey: string;
  kind: "task" | "approval";
  projectKey: string;
  projectName: string;
  projectPriority: number;
  when: When;
  blocking: boolean;
  gate: DecisionGate;
  tier: RiskTier;
  weight: Exclude<DecisionWeight, "all">;
  headline: string;
  whyNow: string | null;
  stale: boolean;
  askedAt: string | null;
  decideBy: string | null;
  keyLabel: string;
}

export interface TaskNeedsItem extends NeedsItemBase {
  kind: "task";
  row: WorkRow;
  issue: Issue | null;
  targetIssue: Issue | null;
  answers: CardAnswers | null;
  choiceDecision: Decision | null;
}

export interface ApprovalNeedsItem extends NeedsItemBase {
  kind: "approval";
  approval: Approval;
  agentLabel: string;
  currency: string | null;
}

export type NeedsItem = TaskNeedsItem | ApprovalNeedsItem;

export interface BuiltNeedsItems {
  active: NeedsItem[];
  later: NeedsItem[];
  approvalsForOthers: Approval[];
}

function itemUrgencyCompare(a: NeedsItem, b: NeedsItem, now: Date): number {
  if (a.blocking !== b.blocking) return a.blocking ? -1 : 1;
  const wa = whenOrder.indexOf(a.when);
  const wb = whenOrder.indexOf(b.when);
  if (wa !== wb) return wa - wb;
  const da = a.decideBy ?? "~";
  const db = b.decideBy ?? "~";
  const byDay = order(da, db);
  if (byDay !== 0) return byDay;
  const ka = a.kind === "task" ? (kindRank[a.row.need ?? "choose"] ?? 0) : 0;
  const kb = b.kind === "task" ? (kindRank[b.row.need ?? "choose"] ?? 0) : 0;
  if (ka !== kb) return ka - kb;
  const nowMs = now.getTime();
  const ta = parseInstant(a.askedAt)?.getTime() ?? nowMs;
  const tb = parseInstant(b.askedAt)?.getTime() ?? nowMs;
  return tb - ta;
}

/**
 * Builds unified typed `NeedsItem` lists from real server `OpenSecondState` (`working`, `issues`, `projects`,
 * `approvals`) minus optimistically answered `gone` tasks. `active.length` matches `needsCount(state, gone, now)`.
 */
export function buildNeedsItems(state: OpenSecondState | undefined, gone: ReadonlySet<number>, now: Date = new Date()): BuiltNeedsItems {
  const issues = state?.issues ?? [];
  const projects = state?.projects ?? [];
  const agents = state?.agents ?? [];
  const projectById = new Map(projects.map((p) => [p.id, p]));
  const issueById = new Map(issues.map((i) => [i.id, i]));
  const resolveProject = (pid: number | null | undefined) => {
    const project = pid != null ? projectById.get(pid) : undefined;
    if (!project) return { projectKey: "other", projectName: "Other", projectPriority: 99 };
    return {
      projectKey: String(project.id),
      projectName: project.name,
      projectPriority: project.priority > 0 ? project.priority : 99,
    };
  };

  const rows = needsRows(state, gone);
  const taskItems: TaskNeedsItem[] = rows.map((row) => {
    const issue = row.task != null ? (issueById.get(row.task) ?? null) : null;
    const targetIssue = issue ? (askOf(issue, issues) ?? issue) : null;
    const gate = gateOfRow(row, targetIssue ?? issue);
    const tier = riskTierOfRow(row, targetIssue ?? issue, gate);
    const weight = weightOfItem(gate, tier);
    const when = rowWhen(row, now);
    const blocking = isBlockingRow(row, issues, now);
    const headline = cardAction(row, issues);
    const decision = targetIssue?.decision ?? issue?.decision ?? null;
    const askSummary = decision ? askText(decision).summary.trim() : null;
    const rawWhy =
      decision?.context?.trim() ||
      row.ask?.trim() ||
      row.last?.trim() ||
      (askSummary && askSummary !== headline ? askSummary : null) ||
      (row.title.trim() !== headline ? row.title.trim() : null);
    const answers = cardAnswers(row, issues, now);
    const choiceDecision =
      gate === "choose" && decision && ((decision.options?.length ?? 0) > 0 || (decision.choices?.length ?? 0) > 0) ? decision : null;
    const proj = resolveProject(row.pid ?? issue?.pid);
    const keyLabel = issue?.key ?? (row.task != null ? taskKey(row.task) : row.id);
    return {
      itemKey: `task:${row.id}`,
      kind: "task",
      ...proj,
      when,
      blocking,
      gate,
      tier,
      weight,
      headline,
      whyNow: rawWhy || null,
      stale: isStale(row, now),
      askedAt: row.asked ?? row.at ?? null,
      decideBy: row.decideBy ?? null,
      keyLabel,
      row,
      issue,
      targetIssue,
      answers,
      choiceDecision,
    };
  });

  const { yours, others } = approvalGroups(state?.approvals ?? []);
  const approvalItems: ApprovalNeedsItem[] = yours.map((approval) => {
    const linked = approval.task != null ? (issueById.get(approval.task) ?? null) : null;
    const proj = resolveProject(linked?.pid);
    const gate = gateOfApproval(approval);
    const tier = riskTierOfApproval(approval);
    const weight = weightOfItem(gate, tier);
    const blocking = isBlockingApproval(approval, issues, now);
    const agentLabel = approvalAgentName(approval, agents);
    const expires = parseInstant(approval.expiresAt);
    const expiresSoon = expires !== null && expires.getTime() - now.getTime() <= 24 * 3_600_000;
    const when: When = blocking || isFixedCore(approval.kind) || expiresSoon ? "today" : "week";
    return {
      itemKey: `approval:${approval.id}`,
      kind: "approval",
      ...proj,
      when,
      blocking,
      gate,
      tier,
      weight,
      headline: approval.summary.trim() || kindName(approval.kind),
      whyNow: `${agentLabel} requests permission for ${approval.target}`,
      stale: false,
      askedAt: approval.createdAt,
      decideBy: null,
      keyLabel: linked?.key ?? (approval.task != null ? taskKey(approval.task) : `Approval #${approval.id}`),
      approval,
      agentLabel,
      currency: approval.amountCurrency ?? null,
    };
  });

  const all = [...taskItems, ...approvalItems];
  const active = all.filter((it) => it.when !== "later").sort((a, b) => itemUrgencyCompare(a, b, now));
  const later = all.filter((it) => it.when === "later").sort((a, b) => itemUrgencyCompare(a, b, now));
  return { active, later, approvalsForOthers: others };
}

export interface ProjectPillEntry {
  key: string;
  name: string;
  count: number;
  blockingCount: number;
  todayCount: number;
  weekCount?: number;
  monthCount?: number;
  oldestAskedAt?: string | null;
  oldestBlockingAskedAt?: string | null;
  hasBlocking: boolean;
  hasToday: boolean;
  priority: number;
}

function earlierInstant(current: string | null | undefined, candidate: string | null): string | null {
  const candidateDate = parseInstant(candidate);
  if (!candidateDate) return current ?? null;
  const currentDate = parseInstant(current);
  if (!currentDate || candidateDate.getTime() < currentDate.getTime()) return candidate;
  return current ?? null;
}

/** Active-only horizontal project pills (0-ask projects are excluded; updates live as asks resolve). */
export function activeProjectPills(activeItems: readonly NeedsItem[], weightFilter: DecisionWeight = "all"): ProjectPillEntry[] {
  const filtered = weightFilter === "all" ? activeItems : activeItems.filter((it) => it.weight === weightFilter);
  const byProject = new Map<string, ProjectPillEntry>();
  for (const item of filtered) {
    const existing = byProject.get(item.projectKey);
    if (existing) {
      existing.count += 1;
      if (item.blocking) {
        existing.hasBlocking = true;
        existing.blockingCount += 1;
        existing.oldestBlockingAskedAt = earlierInstant(existing.oldestBlockingAskedAt, item.askedAt);
      }
      if (item.when === "today") {
        existing.hasToday = true;
        existing.todayCount += 1;
      } else if (item.when === "week") {
        existing.weekCount = (existing.weekCount ?? 0) + 1;
      } else if (item.when === "month") {
        existing.monthCount = (existing.monthCount ?? 0) + 1;
      }
      existing.oldestAskedAt = earlierInstant(existing.oldestAskedAt, item.askedAt);
    } else {
      byProject.set(item.projectKey, {
        key: item.projectKey,
        name: item.projectName,
        count: 1,
        blockingCount: item.blocking ? 1 : 0,
        todayCount: item.when === "today" ? 1 : 0,
        weekCount: item.when === "week" ? 1 : 0,
        monthCount: item.when === "month" ? 1 : 0,
        oldestAskedAt: earlierInstant(null, item.askedAt),
        oldestBlockingAskedAt: item.blocking ? earlierInstant(null, item.askedAt) : null,
        hasBlocking: item.blocking,
        hasToday: item.when === "today",
        priority: item.projectPriority,
      });
    }
  }
  return [...byProject.values()].sort((a, b) => {
    if (a.key === "other" && b.key !== "other") return 1;
    if (b.key === "other" && a.key !== "other") return -1;
    if (a.hasBlocking !== b.hasBlocking) return a.hasBlocking ? -1 : 1;
    if (a.hasToday !== b.hasToday) return a.hasToday ? -1 : 1;
    return a.priority - b.priority || order(a.name, b.name);
  });
}

export interface ProjectPickerGroups {
  blocking: ProjectPillEntry[];
  quiet: ProjectPillEntry[];
  maxBlockingCount: number;
}

/** Partitions project queues into `Blocking now` (ordered by blocking pressure) and `Quiet queues` (0 blocking). */
export function projectPickerGroups(projects: readonly ProjectPillEntry[]): ProjectPickerGroups {
  const blocking = projects
    .filter((p) => p.blockingCount > 0)
    .sort(
      (a, b) =>
        b.blockingCount - a.blockingCount ||
        b.todayCount - a.todayCount ||
        a.priority - b.priority ||
        b.count - a.count ||
        order(a.name, b.name),
    );
  const quiet = projects
    .filter((p) => p.blockingCount === 0)
    .sort((a, b) => b.todayCount - a.todayCount || a.priority - b.priority || b.count - a.count || order(a.name, b.name));
  return {
    blocking,
    quiet,
    maxBlockingCount: blocking[0]?.blockingCount ?? 0,
  };
}

/** Proportional urgency micro-bar width percentage (10-100%) relative to the highest-pressure queue. */
export function urgencyBarPercent(blockingCount: number, maxBlockingCount: number): number {
  if (blockingCount <= 0 || maxBlockingCount <= 0) return 0;
  return Math.max(10, Math.min(100, Math.round((blockingCount / maxBlockingCount) * 100)));
}

/** Single non-redundant timing hint for a project row (never repeats blocking count or helper filler). */
export function projectTimingHint(entry: ProjectPillEntry, now: Date = new Date()): string {
  if (entry.todayCount > 0) return `${entry.todayCount} today`;
  if (entry.blockingCount > 0) {
    const asked = parseInstant(entry.oldestBlockingAskedAt ?? entry.oldestAskedAt);
    if (asked && now.getTime() >= asked.getTime()) {
      const diffMs = now.getTime() - asked.getTime();
      const mins = Math.floor(diffMs / 60_000);
      if (mins < 60) return mins <= 1 ? "Waiting now" : `Waiting ${mins}m`;
      if (mins < 24 * 60) return `Waiting ${Math.max(1, Math.round(diffMs / 3_600_000))}h`;
      return `Waiting ${Math.max(1, Math.round(diffMs / 86_400_000))}d`;
    }
  }
  if ((entry.weekCount ?? 0) > 0) return `${entry.weekCount} this week`;
  if ((entry.monthCount ?? 0) > 0) return `${entry.monthCount} this month`;
  return `${entry.count} this week`;
}

export interface ProjectBlock {
  key: string;
  name: string;
  priority: number;
  rows: NeedsItem[];
  blockingCount: number;
}

export interface ProjectBlockedView {
  blockingNow: NeedsItem[];
  projectBlocks: ProjectBlock[];
  visibleActive: NeedsItem[];
  visibleLater: NeedsItem[];
}

function orderWithSkipped(items: readonly NeedsItem[], skippedKeys: readonly string[]): NeedsItem[] {
  if (skippedKeys.length === 0) return [...items];
  const rank = new Map(skippedKeys.map((k, idx) => [k, idx]));
  const head: NeedsItem[] = [];
  const tail: NeedsItem[] = [];
  for (const item of items) {
    if (rank.has(item.itemKey)) tail.push(item);
    else head.push(item);
  }
  tail.sort((a, b) => (rank.get(a.itemKey) ?? 0) - (rank.get(b.itemKey) ?? 0));
  return [...head, ...tail];
}

/**
 * Project-blocked ordering by default: `Blocking now` at top, then remaining asks grouped strictly by project blocks,
 * with `Later` folded separately. Inside a focused or filtered project, returns that project's active items cleanly.
 */
export function projectBlockedView(
  activeItems: readonly NeedsItem[],
  laterItems: readonly NeedsItem[],
  options: {
    selectedProject: string;
    focusedProject: string | null;
    weightFilter: DecisionWeight;
    skippedKeys?: readonly string[];
  },
): ProjectBlockedView {
  const byWeight = (items: readonly NeedsItem[]) =>
    options.weightFilter === "all" ? [...items] : items.filter((it) => it.weight === options.weightFilter);
  const scope = options.focusedProject ?? options.selectedProject;
  const byScope = (items: readonly NeedsItem[]): NeedsItem[] =>
    scope === "all" ? [...items] : items.filter((it) => it.projectKey === scope);
  const visibleLater = byScope(byWeight(laterItems));

  if (scope === "all") {
    const weighted = byWeight(activeItems);
    const blockingNow = weighted.filter((it) => it.blocking);
    const nonBlockers = weighted.filter((it) => !it.blocking);
    const blockingCounts = new Map<string, number>();
    for (const b of blockingNow) blockingCounts.set(b.projectKey, (blockingCounts.get(b.projectKey) ?? 0) + 1);
    const pills = activeProjectPills(activeItems, options.weightFilter);
    const projectBlocks: ProjectBlock[] = pills
      .map((pill) => ({
        key: pill.key,
        name: pill.name,
        priority: pill.priority,
        rows: nonBlockers.filter((it) => it.projectKey === pill.key),
        blockingCount: blockingCounts.get(pill.key) ?? 0,
      }))
      .filter((block) => block.rows.length > 0);
    return {
      blockingNow,
      projectBlocks,
      visibleActive: orderWithSkipped([...blockingNow, ...projectBlocks.flatMap((b) => b.rows)], options.skippedKeys ?? []),
      visibleLater,
    };
  }

  const scoped = orderWithSkipped(byScope(byWeight(activeItems)), options.skippedKeys ?? []);
  const projectBlocks: ProjectBlock[] =
    scoped.length > 0
      ? [
          {
            key: scope,
            name: scoped[0]!.projectName,
            priority: scoped[0]!.projectPriority,
            rows: scoped,
            blockingCount: scoped.filter((it) => it.blocking).length,
          },
        ]
      : [];
  return {
    blockingNow: [],
    projectBlocks,
    visibleActive: scoped,
    visibleLater,
  };
}

export interface ParkedProjectsSummary {
  projectCount: number;
  itemCount: number;
  projects: ProjectPillEntry[];
}

/** Other projects with remaining active asks parked while focusing on `focusedProjectKey`. */
export function parkedProjectsSummary(activeItems: readonly NeedsItem[], focusedProjectKey: string): ParkedProjectsSummary {
  const others = activeProjectPills(activeItems, "all").filter((p) => p.key !== focusedProjectKey);
  return {
    projectCount: others.length,
    itemCount: others.reduce((sum, p) => sum + p.count, 0),
    projects: others,
  };
}

/** Next highest-urgency project to suggest on the Zeigarnik closure screen after `focusedProjectKey` clears. */
export function nextProjectAfter(activeItems: readonly NeedsItem[], focusedProjectKey: string): ProjectPillEntry | null {
  return parkedProjectsSummary(activeItems, focusedProjectKey).projects[0] ?? null;
}

/** Orders active deck cards according to the selected grouping (`project` vs `when`) while keeping skipped cards at the tail. */
export function deckOrderedItems(view: ProjectBlockedView, grouping: NeedsGrouping, skippedKeys: readonly string[] = []): NeedsItem[] {
  if (grouping !== "when") return view.visibleActive;
  const rank: Record<When, number> = { today: 0, week: 1, month: 2, later: 3 };
  const byWhen = [...view.visibleActive].sort((a, b) => rank[a.when] - rank[b.when]);
  return orderWithSkipped(byWhen, skippedKeys);
}

/** Number of active non-default Filters settings shown in the top-bar badge. */
export function countActiveFilters(weightFilter: DecisionWeight, grouping: NeedsGrouping): number {
  return (weightFilter !== "all" ? 1 : 0) + (grouping === "when" ? 1 : 0);
}

export interface ConsequenceInfo {
  primary: string;
  note: string | null;
}

/** Tier 2 / Tier 3 consequence line explaining exactly what confirming this card does. */
export function consequencePreview(item: NeedsItem, selectedChoiceIndex: number, agentName: string): ConsequenceInfo | null {
  if (item.kind === "approval") {
    const amount = item.approval.amountCents != null ? ` (${amountText(item.approval.amountCents, item.currency)})` : "";
    return {
      primary: `${item.agentLabel} acts once on ${item.approval.target}${amount}`,
      note: item.tier === 3 ? "Bound to exact SHA-256 payload · 1.2s hold required" : "Bound to exact SHA-256 payload",
    };
  }
  const decision = item.choiceDecision ?? item.answers?.decision ?? null;
  if (item.gate === "choose" && decision) {
    const choice = decision.choices?.[selectedChoiceIndex];
    const label = choice?.title ?? choice?.label ?? decision.options?.[selectedChoiceIndex];
    const note = choice?.then ?? decision.notes?.[selectedChoiceIndex] ?? null;
    if (label) {
      return { primary: `Sends "${answerLabel(label)}" to ${agentName}`, note: note?.trim() || null };
    }
  }
  if (item.gate === "handoff") {
    return {
      primary: `Confirms handoff & resumes ${agentName}`,
      note: item.tier === 3 ? "High-stakes action · 1.2s hold required" : null,
    };
  }
  if (decision?.draft || item.row.draft) {
    return {
      primary: "Copies draft to clipboard and sends your approval",
      note: "Review exact wording above before sending",
    };
  }
  const firstOption = item.answers?.options[0];
  if (firstOption) {
    return {
      primary: `Sends "${answerLabel(firstOption)}" to ${agentName}`,
      note: decision?.notes?.[0]?.trim() || null,
    };
  }
  return null;
}

export interface EvidenceSection {
  title: string;
  lines: string[];
  mono?: boolean;
}

/** Progressive disclosure evidence built strictly from real server task/approval fields. */
export function evidenceDetails(item: NeedsItem): EvidenceSection[] {
  const sections: EvidenceSection[] = [];
  if (item.kind === "approval") {
    const a = item.approval;
    if (a.text?.trim()) sections.push({ title: "Exact payload", lines: [a.text.trim()], mono: true });
    if (a.files && a.files.length > 0) {
      sections.push({ title: "Files", lines: a.files.map(fileLine), mono: true });
    }
    const record = [
      `Agent: ${item.agentLabel}`,
      `Kind: ${kindName(a.kind)}`,
      `Target: ${a.target}`,
      `Payload SHA-256: ${a.payloadHash.slice(0, 12).toLowerCase()}`,
    ];
    sections.push({ title: "Record", lines: record, mono: true });
    return sections;
  }

  const target = item.targetIssue ?? item.issue;
  const decision = item.choiceDecision ?? item.answers?.decision ?? target?.decision ?? null;
  if (decision?.brief && decision.brief.length > 0) {
    sections.push({ title: "Brief", lines: decision.brief });
  }
  if (decision) {
    const parsed = askText(decision);
    const details = [parsed.summary.trim(), parsed.after.trim()].filter((s) => s !== "" && s !== item.headline && s !== item.whyNow);
    if (details.length > 0) sections.push({ title: "Context", lines: details });
  }
  if (target?.plan && target.plan.total > 0) {
    const planLines = [
      `${target.plan.done} of ${target.plan.total} steps done`,
      target.plan.current ? `Current: ${target.plan.current.title}` : null,
      target.plan.blocker ? `Blocker: ${target.plan.blocker}` : null,
    ].filter((x): x is string => Boolean(x));
    sections.push({ title: "Plan", lines: planLines });
  }
  const files = (target?.artifacts ?? []).filter((a) => !a.x).map((a) => (a.caption ? `${a.name} · ${a.caption}` : a.name));
  if (files.length > 0) {
    sections.push({ title: "Attachments", lines: files });
  }
  const metaLines = [
    item.keyLabel ? `Task: ${item.keyLabel}` : null,
    item.decideBy ? `Decide by: ${item.decideBy}` : null,
    item.row.checked ? `Checked: ${item.row.checked}` : null,
  ].filter((x): x is string => Boolean(x));
  if (metaLines.length > 0) {
    sections.push({ title: "Record", lines: metaLines, mono: true });
  }
  return sections;
}
