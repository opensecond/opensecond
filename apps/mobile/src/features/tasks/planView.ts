import {
  PLAN_HISTORY_OPENINGS,
  STEP_STATE,
  type OpenSecondState,
  type Issue,
  type Plan,
  type PlanStep,
  type PlanSummary,
  type RunnerSession,
  type TaskArtifact,
  type TaskMoment,
  type TaskState,
  type RunInfo,
} from "@/api";
import { isRunning } from "@/features/sessions/sessionList";
import { parseInstant } from "@/format/time";
import { flatTasks } from "./model";
import { activity, isRunningTask, stepState, type ActivityItem, type PlanRow } from "./plan";

// How the Tasks list and a task's page lay a plan out: the list's groups, each row's segmented bar and quiet clock, the
// page's counts, the checklist folded around the current step, and the activity feed with its filter.

/** The Tasks list's sections, in order: where an open task stands by what is happening on it (the server's `section`). */
export const SECTION_ORDER = ["needs_you", "blocked", "running", "waiting_others", "idle", "not_started"] as const;

/** A filtered list's sections: the open ones, then Done and Archived (a view of what was finished). */
export const ALL_SECTIONS = [...SECTION_ORDER, "done", "archived"] as const;

export type ListSection = (typeof ALL_SECTIONS)[number];

export const sectionTitles: Record<ListSection, string> = {
  needs_you: "Needs you",
  blocked: "Blocked",
  running: "Running",
  waiting_others: "Waiting on others",
  idle: "Idle",
  not_started: "Not started",
  done: "Done",
  archived: "Archived",
};

/** Whether a task's plan is stuck: a step is blocked. */
export const isBlocked = (task: Issue): boolean =>
  Boolean(task.plan?.blocker) || (task.plan?.current != null && stepState(task.plan.current.state) === STEP_STATE.blocked);

/**
 * Where a task stands, by the server's rule, for a server that doesn't send `section`: the first that holds of archived,
 * done, needs you, running (a run going on wins over a blocked plan), blocked, waiting on others, then idle (it ran
 * before) or not started.
 */
export function localSection(task: Issue): TaskState {
  if (task.status === "canceled") return "archived";
  if (task.status === "done") return "done";
  if (task.status === "waiting") return "needs_you";
  if (task.live?.state === "running" || task.live?.state === "queued") return "running";
  if (isBlocked(task)) return "blocked";
  switch (task.live?.state) {
    case "waiting":
      return "needs_you";
    case "scheduled":
    case "held":
    case "parked":
      return "waiting_others";
    default:
      return task.live?.run || task.live?.last ? "idle" : "not_started";
  }
}

const listSection = (state: TaskState | null | undefined): ListSection | null =>
  (ALL_SECTIONS as readonly string[]).includes(state ?? "") ? (state as ListSection) : null;

/** A task's one section of the list: the server's, else the local rule's (for a word from a newer server too). */
export function sectionOf(task: Issue): ListSection {
  return listSection(task.section) ?? listSection(localSection(task)) ?? "not_started";
}

/** The Tasks list while the server keeps plans: every section in order, each with its tasks (possibly none). */
export interface PlanLists {
  sections: { key: ListSection; tasks: Issue[] }[];
}

/**
 * `tasks` in their sections, each task in exactly one, their order kept within a section. The board's list has the open
 * sections only; a filtered one (`closed`) has Done and Archived after them.
 */
export function sectionLists(tasks: readonly Issue[], closed = false): PlanLists {
  const order: readonly ListSection[] = closed ? ALL_SECTIONS : SECTION_ORDER;
  const by = new Map<ListSection, Issue[]>(order.map((key) => [key, []]));
  for (const task of tasks) by.get(sectionOf(task))?.push(task);
  return { sections: order.map((key) => ({ key, tasks: by.get(key)! })) };
}

/**
 * The open tasks of the board (what needs you first, then Today's, then the rest in their projects' order), in sections;
 * a subtask at work shows under Running too, after them, so Running holds everything at work.
 */
export function planLists(state: OpenSecondState | undefined, gone: ReadonlySet<number>): PlanLists {
  const { needs, today, rest } = flatTasks(state, gone);
  const active = (state?.projects ?? []).filter((p) => p.status === "active").map((p) => p.id);
  const working = (state?.issues ?? []).filter(
    (t) =>
      t.parent != null &&
      !gone.has(t.id) &&
      (t.pid == null || active.includes(t.pid)) &&
      t.status !== "done" &&
      t.status !== "canceled" &&
      sectionOf(t) === "running",
  );
  return sectionLists([...needs, ...today, ...rest, ...working]);
}

/** What a subtask's row says of its parent when it shows out from under it: "Under T-12 Its title". */
export function underLine(task: Issue, state: OpenSecondState | undefined): string | null {
  if (task.parent == null) return null;
  const parent = state?.issues?.find((t) => t.id === task.parent);
  return `Under ${parent ? `${parent.key} ${parent.title}` : `${task.key.replace(/\d+$/, "")}${task.parent}`}`;
}

/** How many tasks the lists hold. */
export const listedCount = (lists: PlanLists): number => lists.sections.reduce((n, s) => n + s.tasks.length, 0);

/** One group of the Tasks list with plans: its tasks, then the sessions with no task that belong in it. */
export interface PlanGroup {
  key: ListSection | "sessions";
  tasks: Issue[];
  sessions: RunnerSession[];
}

/**
 * The Tasks list's groups, in the sections' order, the running sessions with no task after Running's tasks, and Sessions
 * with no task (the rest of `loose`) last. A group with nothing in it is left out, so Sessions with no task shows only
 * while a session has no task (every new one gets a task: it's there for older ones).
 */
export function planGroups(lists: PlanLists, loose: readonly RunnerSession[]): PlanGroup[] {
  const groups: PlanGroup[] = [
    ...lists.sections.map((s) => ({
      key: s.key,
      tasks: s.tasks,
      sessions: s.key === "running" ? loose.filter((r) => isRunning(r.status)) : [],
    })),
    { key: "sessions", tasks: [], sessions: loose.filter((s) => !isRunning(s.status)) },
  ];
  return groups.filter((g) => g.tasks.length + g.sessions.length > 0);
}

export type Segment = "done" | "doing" | "blocked" | "todo";

/** Past this many steps a bar is plain: segments would be too thin to read. */
export const maxSegments = 12;

/**
 * A row's bar from the plan at a glance: a segment per step it counts, done ones first, then the step it is on (or the
 * blocked one), then the rest. Null: no plan, or too many steps for segments.
 */
export function summarySegments(summary: PlanSummary | null | undefined, running = true): Segment[] | null {
  if (!summary || summary.total <= 0 || summary.total > maxSegments) return null;
  const done = Math.min(Math.max(summary.done, 0), summary.total);
  const current = summary.current ? stepState(summary.current.state) : null;
  const now: Segment | null =
    summary.blocker || current === STEP_STATE.blocked ? "blocked" : running && current === STEP_STATE.doing ? "doing" : null;
  const segments: Segment[] = Array.from({ length: summary.total }, (_, i) => (i < done ? "done" : "todo"));
  if (now && done < summary.total) segments[done] = now;
  return segments;
}

function leafSteps(steps: readonly PlanStep[]): PlanStep[] {
  const parents = new Set(steps.flatMap((s) => (s.parent != null ? [s.parent] : [])));
  return steps.filter((s) => s.parent != null || !parents.has(s.id));
}

/** Leaf-step summary counts, falling back to `plan.summary` when full steps have not loaded yet. */
export function planCounts(plan: Plan): { done: number; total: number; blocked: number; skipped: number } {
  const steps = plan.steps ?? [];
  if (steps.length === 0) {
    return { done: plan.summary.done, total: plan.summary.total, blocked: 0, skipped: 0 };
  }
  let done = 0;
  let total = 0;
  let blocked = 0;
  let skipped = 0;
  for (const step of leafSteps(steps)) {
    const state = stepState(step.state);
    if (state === STEP_STATE.skipped) {
      skipped += 1;
      continue;
    }
    total += 1;
    if (state === STEP_STATE.done) done += 1;
    else if (state === STEP_STATE.blocked) blocked += 1;
  }
  return { done, total, blocked, skipped };
}

/** The steps a plan counts: steps without sub-steps, and sub-steps in place of theirs; skipped ones left out. */
export function countedSteps(plan: Plan): PlanStep[] {
  return leafSteps(plan.steps ?? []).filter((s) => stepState(s.state) !== STEP_STATE.skipped);
}

/** The page's bar: a segment per counted step, in the plan's order. Null past `maxSegments` (a plain bar then). */
export function planSegments(plan: Plan, running = true): Segment[] | null {
  const counted = countedSteps(plan);
  if (counted.length === 0 || counted.length > maxSegments) return null;
  return counted.map((s) => {
    const state = stepState(s.state);
    if (state === STEP_STATE.done) return "done";
    if (state === STEP_STATE.doing) return running ? "doing" : "todo";
    if (state === STEP_STATE.blocked) return "blocked";
    return "todo";
  });
}

/** "3 of 6 done · 1 skipped": skipped steps don't count, a step with sub-steps counts as its sub-steps. */
export function countLine(plan: Plan): string {
  const { done, total, blocked, skipped } = planCounts(plan);
  return [`${done} of ${total} done`, blocked > 0 ? `${blocked} blocked` : null, skipped > 0 ? `${skipped} skipped` : null]
    .filter(Boolean)
    .join(" · ");
}

/** The current step with the step it is part of: "Build the Windows installer › Sign the installer". */
export function currentPath(plan: Plan): string | null {
  const steps = plan.steps ?? [];
  const id = plan.summary.current?.id;
  const step = steps.find((s) => s.id === id);
  if (!step) return plan.summary.current?.title ?? null;
  const parent = step.parent != null ? steps.find((s) => s.id === step.parent) : undefined;
  return parent ? `${parent.title} › ${step.title}` : step.title;
}

/** The steps after the current one still to do, at most `count`: what comes next. */
export function nextSteps(plan: Plan, count = 2): PlanStep[] {
  const counted = countedSteps(plan);
  const at = counted.findIndex((s) => s.id === plan.summary.current?.id);
  return counted
    .slice(at + 1)
    .filter((s) => stepState(s.state) === STEP_STATE.todo)
    .slice(0, count);
}

/** How long it has gone without a word: "25m", "1h 05m". */
export function quietText(minutes: number): string {
  if (minutes < 60) return `${minutes}m`;
  return `${Math.floor(minutes / 60)}h ${String(minutes % 60).padStart(2, "0")}m`;
}

/** A running task is quiet after this long with neither its plan nor its session moving. */
export const quietAfterMinutes = 20;

/**
 * How many minutes a running task has gone with neither its plan nor its session moving, once that is 20 or more; null
 * while it moves, or when it isn't running. Its session: the run's thread, else a session that names the task. Only
 * while a run is open on it: with nothing behind it, there is nothing to go quiet.
 */
export function quietMinutes(task: Issue, sessions: readonly RunnerSession[], now: Date = new Date()): number | null {
  if (!isRunningTask(task) || task.live?.state !== "running" || !task.live.run) return null;
  const thread = task.live.run?.thread;
  const times = [
    task.plan?.updated,
    task.live.run?.started,
    task.live.since,
    ...sessions.filter((s) => s.id === thread || (s.tasks ?? []).includes(task.id)).map((s) => s.updatedAt),
  ].flatMap((at) => {
    const date = parseInstant(at);
    return date ? [date.getTime()] : [];
  });
  if (times.length === 0) return null;
  const minutes = Math.floor((now.getTime() - Math.max(...times)) / 60_000);
  return minutes >= quietAfterMinutes ? minutes : null;
}

/** The current step's time so far: "8m so far". Only the active running step shows a duration. */
export function soFar(step: PlanStep, now: Date = new Date(), running = true): string | null {
  if (!running) return null;
  const started = parseInstant(step.started);
  if (!started || stepState(step.state) !== STEP_STATE.doing) return null;
  const minutes = Math.max(0, Math.floor((now.getTime() - started.getTime()) / 60_000));
  return minutes < 1 ? "just started" : `${quietText(minutes)} so far`;
}

/** Past this many rows, the checklist folds around the current step. */
export const foldAfter = 8;

export type ChecklistEntry = { kind: "step"; row: PlanRow } | { kind: "fold"; place: "before" | "after"; rows: PlanRow[]; label: string };

/**
 * The checklist, folded once it has more than `foldAfter` rows so what needs you stays near the top: the done steps
 * before the last one fold into "11 done", then the last done step, the current one and the next two, then the rest
 * into "5 more". A blocked step is never folded away, and a shown sub-step keeps its step above it. `open`: everything.
 */
export function foldChecklist(rows: readonly PlanRow[], open = false): ChecklistEntry[] {
  if (open || rows.length <= foldAfter) return rows.map((row) => ({ kind: "step", row }));
  let current = rows.findIndex((r) => r.current);
  if (current < 0) current = rows.findIndex((r) => r.state !== STEP_STATE.done && r.state !== STEP_STATE.skipped);
  if (current < 0) current = rows.length - 1;
  const shown = new Set<number>();
  const lastDone = rows.slice(0, current).findLastIndex((r) => r.state === STEP_STATE.done);
  if (lastDone >= 0) shown.add(lastDone);
  for (let i = current; i <= current + 2 && i < rows.length; i++) shown.add(i);
  rows.forEach((r, i) => {
    if (r.state === STEP_STATE.blocked) shown.add(i);
  });
  // A sub-step shown keeps its step above it, so it reads in place.
  for (const i of [...shown]) {
    const parent = rows[i]!.step.parent;
    if (rows[i]!.depth === 1 && parent != null) {
      const at = rows.findIndex((r) => r.step.id === parent);
      if (at >= 0) shown.add(at);
    }
  }
  const entries: ChecklistEntry[] = [];
  let hidden: PlanRow[] = [];
  const flush = (place: "before" | "after") => {
    if (hidden.length === 0) return;
    const done = hidden.filter((r) => r.state === STEP_STATE.done).length;
    const label =
      place === "before" && done === hidden.length
        ? `${done} done`
        : place === "before"
          ? `${hidden.length} earlier`
          : `${hidden.length} more`;
    entries.push({ kind: "fold", place, rows: hidden, label });
    hidden = [];
  };
  rows.forEach((row, i) => {
    if (shown.has(i)) {
      flush(i < current ? "before" : "after");
      entries.push({ kind: "step", row });
    } else hidden.push(row);
  });
  flush("after");
  return entries;
}

/** What a step produced, for Files and results: each with the step that made it. */
export function stepResults(plan: Plan | null): { step: PlanStep; link: string }[] {
  return (plan?.steps ?? []).flatMap((step) => (step.link?.trim() ? [{ step, link: step.link.trim() }] : []));
}

export type FeedFilter = "all" | "turns" | "plan" | "files";

export type FeedItem =
  | { kind: "turn"; at: number; item: ActivityItem }
  | { kind: "moment"; at: number; moment: TaskMoment; plan: boolean }
  | { kind: "file"; at: number; artifact: TaskArtifact }
  | { kind: "subtask"; at: number; task: Issue };

/**
 * A history line about the plan: a step ticked, started, skipped or blocked, the plan written or changed. Read by how the
 * server's plan lines start, so a message that only mentions a plan or a step isn't one.
 */
export const isPlanMoment = (text: string): boolean => PLAN_HISTORY_OPENINGS.some((opening) => text.startsWith(opening));

/**
 * The task's activity, newest first: its turns of work (each in a line or two), its history and what it produced, in one
 * feed. `filter` keeps only turns, plan events (ticks, skips, blocks, plan changes) or files.
 */
export function activityFeed(
  runs: readonly RunInfo[],
  sessions: readonly RunnerSession[],
  history: readonly TaskMoment[],
  artifacts: readonly TaskArtifact[],
  filter: FeedFilter = "all",
  subtasks: readonly Issue[] = [],
): FeedItem[] {
  const time = (...at: (string | null | undefined)[]) => {
    for (const a of at) {
      const date = parseInstant(a);
      if (date) return date.getTime();
    }
    return 0;
  };
  // A finished turn also leaves a history line with its answer and STATUS: the turn says it already.
  const turnLines = history.filter((m) => (m.text ?? "").includes(" · STATUS:")).length;
  const turns: FeedItem[] = activity(runs, sessions).map((item) => ({
    kind: "turn",
    at: time(item.run.started, item.run.requested, item.run.ended) || Number.MAX_SAFE_INTEGER,
    item,
  }));
  const moments: FeedItem[] = history
    .filter((m) => !(runs.length > 0 && turnLines > 0 && (m.text ?? "").includes(" · STATUS:")))
    .map((moment) => ({ kind: "moment", at: time(moment.at), moment, plan: isPlanMoment(moment.text ?? "") }));
  const files: FeedItem[] = artifacts.map((artifact) => ({ kind: "file", at: time(artifact.at), artifact }));
  // Each subtask rolls up into its parent's thread where it last moved (ADR 0038).
  const subs: FeedItem[] = subtasks.map((task) => ({ kind: "subtask", at: time(task.updated), task }));
  const all = [...turns, ...moments, ...files, ...subs].sort((a, b) => b.at - a.at);
  switch (filter) {
    case "turns":
      return all.filter((f) => f.kind === "turn");
    case "plan":
      return all.filter((f) => f.kind === "moment" && f.plan);
    case "files":
      return all.filter((f) => f.kind === "file");
    default:
      return all;
  }
}

/**
 * What a task's row in the Tasks list draws, as one string: two rows with the same key look the same, so a new state
 * that left a task as it was draws nothing again. Its title, state, ask and its plan at a glance.
 */
export function taskRowKey(task: Issue): string {
  const plan = task.plan;
  const current = plan?.current;
  return [
    task.id,
    task.owner,
    task.title,
    task.status,
    task.action ?? task.decision?.question ?? "",
    task.live?.state ?? "",
    plan ? `${plan.done}/${plan.total}` : "-",
    current ? `${current.id}:${current.state}:${current.title}` : "",
    plan?.blocker ?? "",
  ].join("\u0000");
}
