import type { Approval, ConnectionAlert, ConnectionView, Decision, Issue, NeedKind, Project, WorkRow } from "@/api/types.ts";
import { formatCurrency, todayIsoDay } from "@/features/phase3Data.ts";
import { dayDiffFromToday } from "./needsGrouping.ts";

export type DecisionGate = "approve" | "choose" | "handoff" | "verify";
export type RiskTier = 1 | 2 | 3;
export type DecisionWeightFilter = "all" | "quick" | "choices" | "only-you";
export type NeedsHorizon = "blocking" | "today" | "week" | "month" | "later";

export interface NeedsItem {
  id: string;
  source: "task" | "approval";
  taskId: number | null;
  approvalId: number | null;
  key: string;
  title: string;
  whyNow: string;
  projectId: number | null;
  projectKey: string;
  projectName: string;
  projectPriority: number;
  goalId: number | null;
  gate: DecisionGate;
  tier: RiskTier;
  tier3Reason: string | null;
  horizon: NeedsHorizon;
  decideBy: string | null;
  hardBy: boolean;
  askedAt: string | null;
  pickHint: string;
  row?: WorkRow;
  issue?: Issue;
  decision?: Decision;
  approval?: Approval;
  connectionAlert?: ConnectionAlert | null;
  connectionView?: ConnectionView | null;
}

export interface ProjectGroupBucket {
  projectId: number | null;
  projectKey: string;
  name: string;
  goalId: number | null;
  priority: number;
  items: NeedsItem[];
  nonBlockers: NeedsItem[];
  blockingCount: number;
  hasBlocking: boolean;
  hasToday: boolean;
}

export interface SplitQueueView {
  blockingItems: NeedsItem[];
  projectBlocks: ProjectGroupBucket[];
  laterItems: NeedsItem[];
  orderedActiveItems: NeedsItem[];
}

export interface ParkedProjectEntry {
  projectId: number | null;
  projectKey: string;
  name: string;
  goalId: number | null;
  count: number;
  urgencyHint: "Blocking" | "Today" | "This week";
}

export interface ParkedProjectsSummary {
  projectCount: number;
  itemCount: number;
  projects: ParkedProjectEntry[];
}

export interface SessionHandledDecision {
  id: string;
  key: string;
  title: string;
  outcomeLabel: string;
  gate: DecisionGate;
}

const DESTRUCTIVE_RE =
  /\b(delete\s+(?:prod|production|database|db|table|bucket|cluster|account|repo)|drop\s+(?:table|database|schema)|purge|wipe|revoke\s+(?:key|access|token)|terminate\s+cluster|irreversible)\b/i;
const PAYMENT_TEXT_RE =
  /\b(payment|purchase|billing|invoice|charge|provision\s+.*\b(?:server|gpu|cluster)|spend|subscribe|subscription|\$\d+(?:\.\d{2})?|€\d+(?:\.\d{2})?)\b/i;
const SECURITY_TEXT_RE =
  /\b(password|passkey|2fa|mfa|totp|secret\s*(?:key|token|rotation)|api\s*key|ssh\s*key|credential|account\s+security|oauth\s+secret)\b/i;
const VERIFY_TEXT_RE = /\b(review|verify|audit|release\s+notes|changelog|publish\s+release|public-safe|checklist)\b/i;

const HORIZON_RANK: Record<NeedsHorizon, number> = {
  blocking: 0,
  today: 1,
  week: 2,
  month: 3,
  later: 4,
};

export function gateMetadata(gate: DecisionGate): {
  short: string;
  full: string;
  tone: "accent" | "info" | "warn" | "success";
} {
  switch (gate) {
    case "approve":
      return { short: "Approve", full: "Approve / Commit", tone: "accent" };
    case "choose":
      return { short: "Choose", full: "Choose / Compare", tone: "info" };
    case "handoff":
      return { short: "Take Over", full: "Take Over / Handoff", tone: "warn" };
    case "verify":
      return { short: "Verify", full: "Verify / Review", tone: "success" };
  }
}

export function classifyDecisionGate(input: {
  source: "task" | "approval";
  needKind?: NeedKind | null;
  decision?: Decision | null;
  approval?: Approval | null;
  title?: string;
}): DecisionGate {
  if (input.source === "approval" && input.approval) {
    const kind = input.approval.kind;
    if (kind === "deploy" || kind === "merge") return "verify";
    if (kind === "other" && VERIFY_TEXT_RE.test(`${input.approval.summary} ${input.approval.target}`)) return "verify";
    return "approve";
  }

  const hasDraft = typeof input.decision?.draft === "string" && input.decision.draft.trim().length > 0;
  const hasChoices = (input.decision?.choices?.length ?? 0) > 0;
  if (hasChoices) return "choose";
  if (hasDraft && !input.needKind && !input.decision?.kind) return "approve";

  const kind = input.decision?.kind ?? input.needKind ?? "choose";
  if (kind === "choose") return "choose";
  if (kind === "do") return "handoff";

  const hay = `${input.title ?? ""} ${input.decision?.question ?? ""}`;
  if (!hasDraft && VERIFY_TEXT_RE.test(hay)) return "verify";
  return "approve";
}

export function classifyRiskTier(input: {
  source: "task" | "approval";
  gate: DecisionGate;
  approval?: Approval | null;
  title?: string;
  decision?: Decision | null;
}): { tier: RiskTier; reason: string | null } {
  if (input.source === "approval" && input.approval) {
    const appr = input.approval;
    if (appr.kind === "payment" || (typeof appr.amountCents === "number" && appr.amountCents > 0)) {
      const formatted = formatCurrency(appr.amountCents, appr.amountCurrency);
      return { tier: 3, reason: formatted ? `Payment authorization (${formatted})` : "Payment authorization" };
    }
    if (appr.kind === "credential" || appr.kind === "secret" || appr.kind === "account_security") {
      return { tier: 3, reason: "Credentials & account security" };
    }
    const hay = `${appr.summary} ${appr.target} ${appr.text ?? ""}`;
    if (DESTRUCTIVE_RE.test(hay)) return { tier: 3, reason: "Destructive or irreversible action" };
    if (PAYMENT_TEXT_RE.test(hay)) return { tier: 3, reason: "Financial spend commitment" };
    if (SECURITY_TEXT_RE.test(hay)) return { tier: 3, reason: "Security & credential change" };
    return { tier: 2, reason: null };
  }

  const hay = `${input.title ?? ""} ${input.decision?.question ?? ""} ${input.decision?.context ?? ""} ${input.decision?.draft ?? ""}`;
  if (DESTRUCTIVE_RE.test(hay)) {
    return { tier: 3, reason: "Destructive or irreversible action" };
  }
  if (PAYMENT_TEXT_RE.test(hay) && input.gate !== "choose") {
    return { tier: 3, reason: "Financial spend commitment" };
  }
  if (input.gate !== "handoff" && SECURITY_TEXT_RE.test(hay)) {
    return { tier: 3, reason: "Credentials & account security" };
  }
  return { tier: 2, reason: null };
}

export function deriveDecisionWeight(item: Pick<NeedsItem, "tier" | "gate">): Exclude<DecisionWeightFilter, "all"> {
  if (item.tier === 3 || item.gate === "handoff") return "only-you";
  if (item.gate === "choose") return "choices";
  return "quick";
}

export function matchesDecisionWeight(item: Pick<NeedsItem, "tier" | "gate">, filter: DecisionWeightFilter): boolean {
  if (filter === "all") return true;
  return deriveDecisionWeight(item) === filter;
}

export function classifyNeedsHorizon(
  input: {
    source: "task" | "approval";
    paused?: boolean | null;
    deferred?: boolean;
    decideBy?: string | null;
    hardBy?: boolean | null;
    row?: WorkRow | null;
    issue?: Issue | null;
    approval?: Approval | null;
  },
  today = todayIsoDay(),
): NeedsHorizon {
  if (input.deferred || input.paused) return "later";

  if (input.source === "approval" && input.approval) {
    const kind = input.approval.kind;
    if (kind === "send" || kind === "post" || kind === "as_owner") return "blocking";
    if (input.approval.expiresAt) {
      const msLeft = Date.parse(input.approval.expiresAt) - Date.now();
      if (Number.isFinite(msLeft) && msLeft <= 6 * 3_600_000) return "blocking";
    }
    return "today";
  }

  const diff = dayDiffFromToday(input.decideBy, today);
  if (diff !== null && diff > 30) return "later";

  const blocked =
    input.issue?.section === "blocked" ||
    Boolean(input.issue?.live?.blocked) ||
    Boolean(input.row?.live?.blocked) ||
    Boolean(input.row?.live?.alarm) ||
    Boolean(input.issue?.plan?.blocker) ||
    Boolean(input.hardBy && diff !== null && diff <= 0);

  if (blocked) return "blocking";
  if (diff !== null && diff <= 0) return "today";
  if (diff !== null && diff <= 7) return "week";
  if (diff !== null && diff <= 30) return "month";
  return "week";
}

function buildFallbackTaskDecision(row: WorkRow, issue: Issue | undefined, previewDecision: Decision | undefined): Decision {
  if (issue?.decision) return issue.decision;
  if (previewDecision) return previewDecision;
  return {
    question: row.action ?? row.ask ?? row.last ?? row.title,
    kind: row.need ?? "choose",
    options: row.options && row.options.length > 0 ? row.options : ["Approve", "Hold"],
    asked: row.asked ?? row.at ?? null,
    checked: row.checked ?? null,
    draft: row.draft ? (row.last ?? "") : null,
  };
}

function buildPickHint(gate: DecisionGate, decision: Decision | undefined, approval: Approval | undefined): string {
  if (approval) {
    const amount = formatCurrency(approval.amountCents, approval.amountCurrency);
    if (amount) return `${amount} · Explicit hold-to-confirm`;
    return approval.target;
  }
  if (!decision) return "Needs input";
  const options = decision.options ?? [];
  if (gate === "choose") {
    const recIdx = typeof decision.recommend === "number" && decision.recommend >= 0 ? decision.recommend : 0;
    const recChoice = decision.choices?.[recIdx];
    if (recChoice) return `${recChoice.title ?? recChoice.label} (Recommended)`;
    if (options[recIdx]) return `${options[recIdx]} (Recommended)`;
  }
  if (typeof decision.draft === "string" && decision.draft.trim()) {
    return options[0] ?? "Send draft";
  }
  return options[0] ?? decision.context ?? "Needs review";
}

function compareNeedsItems(a: NeedsItem, b: NeedsItem): number {
  const ha = HORIZON_RANK[a.horizon];
  const hb = HORIZON_RANK[b.horizon];
  if (ha !== hb) return ha - hb;

  const da = a.decideBy ?? "9999-12-31";
  const db = b.decideBy ?? "9999-12-31";
  if (da !== db) return da.localeCompare(db);

  if (a.projectPriority !== b.projectPriority) return a.projectPriority - b.projectPriority;

  const ta = Date.parse(a.askedAt ?? "") || 0;
  const tb = Date.parse(b.askedAt ?? "") || 0;
  return tb - ta;
}

export function buildNeedsItems(params: {
  workingRows: readonly WorkRow[];
  issues: readonly Issue[];
  approvals: readonly Approval[];
  projects: readonly Project[];
  connections?: readonly ConnectionView[];
  deferredIds?: ReadonlySet<string>;
  resolvedIds?: ReadonlySet<string>;
  previewDecisions?: Readonly<Record<number, Decision>>;
  today?: string;
}): NeedsItem[] {
  const today = params.today ?? todayIsoDay();
  const projectById = new Map(params.projects.map((p) => [p.id, p]));
  const issueById = new Map(params.issues.map((iss) => [iss.id, iss]));
  const alertByTaskId = new Map<number, { alert: ConnectionAlert; connection: ConnectionView }>();
  for (const conn of params.connections ?? []) {
    if (conn.alert?.kind === "connection_auth") {
      alertByTaskId.set(conn.alert.task, { alert: conn.alert, connection: conn });
    }
  }
  const deferredIds = params.deferredIds ?? new Set<string>();
  const resolvedIds = params.resolvedIds ?? new Set<string>();

  const items: NeedsItem[] = [];
  const taskIdsCovered = new Set<number>();

  for (const row of params.workingRows) {
    const taskId = row.task ?? null;
    const id = taskId !== null && taskId > 0 ? `task-${taskId}` : `work-${row.id}`;
    if (resolvedIds.has(id)) continue;
    if (taskId !== null && taskId > 0) taskIdsCovered.add(taskId);

    const iss = taskId !== null && taskId > 0 ? issueById.get(taskId) : undefined;
    const pid = row.pid ?? iss?.pid ?? null;
    const proj = pid !== null ? projectById.get(pid) : undefined;
    const decision = buildFallbackTaskDecision(row, iss, taskId ? params.previewDecisions?.[taskId] : undefined);
    const gate = classifyDecisionGate({
      source: "task",
      needKind: row.need ?? decision.kind,
      decision,
      title: row.title,
    });
    const tierInfo = classifyRiskTier({
      source: "task",
      gate,
      title: row.title,
      decision,
    });
    const decideBy = row.decideBy ?? iss?.decideBy ?? iss?.due ?? null;
    const hardBy = Boolean(row.hardBy ?? iss?.hardDeadline);
    const horizon = classifyNeedsHorizon(
      {
        source: "task",
        paused: row.paused || proj?.status === "paused",
        deferred: deferredIds.has(id),
        decideBy,
        hardBy,
        row,
        issue: iss,
      },
      today,
    );

    const authMatch = taskId !== null && taskId > 0 ? alertByTaskId.get(taskId) : undefined;
    const deps = authMatch?.connection.dependents;
    const depSummary =
      deps && (deps.tasks > 0 || deps.steps > 0)
        ? `${deps.steps > 0 ? `${deps.steps} ${deps.steps === 1 ? "step" : "steps"}` : `${deps.tasks} ${deps.tasks === 1 ? "task" : "tasks"}`} paused until you sign in again.`
        : null;

    items.push({
      id,
      source: "task",
      taskId,
      approvalId: null,
      key: iss?.key ?? (taskId ? `#${taskId}` : row.id),
      title: row.title,
      whyNow: depSummary ?? decision.context ?? decision.question ?? row.action ?? row.ask ?? row.title,
      projectId: proj?.id ?? pid,
      projectKey: (proj?.id ?? pid) !== null ? String(proj?.id ?? pid) : "none",
      projectName: proj?.name ?? iss?.project ?? "Other",
      projectPriority: proj?.priority ?? iss?.priority ?? 999,
      goalId: proj?.goal ?? iss?.goal ?? null,
      gate: authMatch ? "handoff" : gate,
      tier: tierInfo.tier,
      tier3Reason: tierInfo.reason,
      horizon: authMatch ? (authMatch.alert.snoozed || deferredIds.has(id) ? "later" : "blocking") : horizon,
      decideBy,
      hardBy,
      askedAt: row.asked ?? decision.asked ?? row.at ?? iss?.updated ?? null,
      pickHint: authMatch ? "Sign in & resume" : buildPickHint(gate, decision, undefined),
      row,
      issue: iss,
      decision,
      connectionAlert: authMatch?.alert ?? null,
      connectionView: authMatch?.connection ?? null,
    });
  }

  for (const conn of params.connections ?? []) {
    const alert = conn.alert;
    if (!alert || alert.kind !== "connection_auth") continue;
    if (alert.snoozed) continue;
    if (alert.task > 0 && taskIdsCovered.has(alert.task)) continue;
    const id = `conn-auth-${conn.id}`;
    if (resolvedIds.has(id)) continue;
    if (alert.task > 0) taskIdsCovered.add(alert.task);

    const deps = conn.dependents;
    const depText =
      deps && (deps.tasks > 0 || deps.steps > 0)
        ? `${deps.steps > 0 ? `${deps.steps} ${deps.steps === 1 ? "step" : "steps"}` : `${deps.tasks} ${deps.tasks === 1 ? "task" : "tasks"}`} paused — exact resume once signed in.`
        : `Reconnect ${conn.label} so dependent work can continue.`;

    items.push({
      id,
      source: "task",
      taskId: alert.task > 0 ? alert.task : null,
      approvalId: null,
      key: alert.task > 0 ? `#${alert.task}` : conn.connector,
      title: alert.title,
      whyNow: depText,
      projectId: null,
      projectKey: "connections",
      projectName: "Connections",
      projectPriority: 0,
      goalId: null,
      gate: "handoff",
      tier: 2,
      tier3Reason: null,
      horizon: deferredIds.has(id) ? "later" : "blocking",
      decideBy: null,
      hardBy: false,
      askedAt: conn.health?.lastOkAt ?? null,
      pickHint: "Sign in & resume",
      decision: {
        question: alert.title,
        options: ["Sign in & resume"],
        kind: "do",
        context: depText,
      },
      connectionAlert: alert,
      connectionView: conn,
    });
  }

  for (const appr of params.approvals) {
    if (appr.state !== "pending" || appr.waitsOnOwner === false) continue;
    const id = `approval-${appr.id}`;
    if (resolvedIds.has(id)) continue;

    const linkedIssue = appr.task ? issueById.get(appr.task) : undefined;
    // If a task ask already links directly to this approval's task and is Tier 2, keep both distinguishable unless identical;
    // approvals with payment/security/file payloads stay visible with explicit payload inspection.
    const pid = linkedIssue?.pid ?? null;
    const proj = pid !== null ? projectById.get(pid) : undefined;
    const gate = classifyDecisionGate({ source: "approval", approval: appr, title: appr.summary });
    const tierInfo = classifyRiskTier({ source: "approval", gate, approval: appr, title: appr.summary });
    const horizon = classifyNeedsHorizon(
      {
        source: "approval",
        paused: proj?.status === "paused",
        deferred: deferredIds.has(id),
        approval: appr,
        issue: linkedIssue,
      },
      today,
    );

    items.push({
      id,
      source: "approval",
      taskId: appr.task ?? null,
      approvalId: appr.id,
      key: `#${appr.id}`,
      title: appr.summary,
      whyNow: `${appr.agentName ?? appr.agent} paused on ${appr.target}`,
      projectId: proj?.id ?? pid,
      projectKey: (proj?.id ?? pid) !== null ? String(proj?.id ?? pid) : "none",
      projectName: proj?.name ?? linkedIssue?.project ?? "Other",
      projectPriority: proj?.priority ?? linkedIssue?.priority ?? 999,
      goalId: proj?.goal ?? linkedIssue?.goal ?? null,
      gate,
      tier: tierInfo.tier,
      tier3Reason: tierInfo.reason,
      horizon,
      decideBy: appr.expiresAt ? appr.expiresAt.slice(0, 10) : (linkedIssue?.decideBy ?? null),
      hardBy: appr.kind === "payment" || Boolean(appr.expiresAt),
      askedAt: appr.createdAt,
      pickHint: buildPickHint(gate, undefined, appr),
      issue: linkedIssue,
      approval: appr,
    });

    if (appr.task && !taskIdsCovered.has(appr.task)) {
      taskIdsCovered.add(appr.task);
    }
  }

  return items.sort(compareNeedsItems);
}

export function groupActiveProjects(items: readonly NeedsItem[], weightFilter: DecisionWeightFilter = "all"): ProjectGroupBucket[] {
  const byKey = new Map<string, ProjectGroupBucket>();

  for (const item of items) {
    if (item.horizon === "later") continue;
    if (!matchesDecisionWeight(item, weightFilter)) continue;

    let bucket = byKey.get(item.projectKey);
    if (!bucket) {
      bucket = {
        projectId: item.projectId,
        projectKey: item.projectKey,
        name: item.projectName,
        goalId: item.goalId,
        priority: item.projectPriority,
        items: [],
        nonBlockers: [],
        blockingCount: 0,
        hasBlocking: false,
        hasToday: false,
      };
      byKey.set(item.projectKey, bucket);
    }

    bucket.items.push(item);
    if (item.horizon === "blocking") {
      bucket.blockingCount += 1;
      bucket.hasBlocking = true;
    } else {
      bucket.nonBlockers.push(item);
    }
    if (item.horizon === "today") {
      bucket.hasToday = true;
    }
  }

  const list = Array.from(byKey.values());
  for (const bucket of list) {
    bucket.items.sort(compareNeedsItems);
    bucket.nonBlockers.sort(compareNeedsItems);
  }

  return list.sort((a, b) => {
    if (a.projectId === null && b.projectId !== null) return 1;
    if (a.projectId !== null && b.projectId === null) return -1;
    if (a.hasBlocking !== b.hasBlocking) return a.hasBlocking ? -1 : 1;
    if (a.hasToday !== b.hasToday) return a.hasToday ? -1 : 1;
    if (a.priority !== b.priority) return a.priority - b.priority;
    return a.name.localeCompare(b.name);
  });
}

export function buildSplitQueueSections(
  items: readonly NeedsItem[],
  options: {
    projectFilter: string;
    focusedProjectKey: string | null;
    weightFilter: DecisionWeightFilter;
  },
): SplitQueueView {
  const activeProject = options.focusedProjectKey ?? (options.projectFilter !== "all" ? options.projectFilter : null);
  const laterItems = items.filter(
    (item) =>
      item.horizon === "later" &&
      matchesDecisionWeight(item, options.weightFilter) &&
      (!activeProject || item.projectKey === activeProject),
  );

  if (activeProject) {
    const projectBuckets = groupActiveProjects(items, options.weightFilter).filter((b) => b.projectKey === activeProject);
    const ordered = projectBuckets[0]?.items ?? [];
    return {
      blockingItems: [],
      projectBlocks: projectBuckets,
      laterItems,
      orderedActiveItems: ordered,
    };
  }

  const allActive = items.filter((item) => item.horizon !== "later" && matchesDecisionWeight(item, options.weightFilter));
  const blockingItems = allActive.filter((item) => item.horizon === "blocking").sort(compareNeedsItems);
  const projectBlocks = groupActiveProjects(items, options.weightFilter).filter((b) => b.nonBlockers.length > 0);
  const orderedActiveItems = [...blockingItems, ...projectBlocks.flatMap((b) => b.nonBlockers)];

  return {
    blockingItems,
    projectBlocks,
    laterItems,
    orderedActiveItems,
  };
}

export function buildParkedProjectsSummary(items: readonly NeedsItem[], focusedProjectKey: string): ParkedProjectsSummary {
  const others = groupActiveProjects(items, "all").filter((b) => b.projectKey !== focusedProjectKey);
  return {
    projectCount: others.length,
    itemCount: others.reduce((sum, b) => sum + b.items.length, 0),
    projects: others.map((b) => ({
      projectId: b.projectId,
      projectKey: b.projectKey,
      name: b.name,
      goalId: b.goalId,
      count: b.items.length,
      urgencyHint: b.hasBlocking ? "Blocking" : b.hasToday ? "Today" : "This week",
    })),
  };
}

export function getNextOpenProject(items: readonly NeedsItem[], focusedProjectKey: string): ParkedProjectEntry | null {
  return buildParkedProjectsSummary(items, focusedProjectKey).projects[0] ?? null;
}

export function isProjectCleared(items: readonly NeedsItem[], projectKey: string | null): boolean {
  if (!projectKey || projectKey === "all") return false;
  return !items.some((item) => item.horizon !== "later" && item.projectKey === projectKey);
}
