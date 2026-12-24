import type {
  AreaTree,
  Issue,
  RoomRow,
  ThreadMeta,
  PlanStep,
  Project,
  TaskFilter,
  TaskIdleCode,
  TaskLive,
  TaskLiveEvent,
  TaskState,
} from "@/api/types.ts";

export interface RollupCounts {
  done: number;
  working: number;
  needsYou: number;
  notStarted: number;
  openFindings: number;
}

export interface TaskHierarchyItem {
  issue: Issue;
  subtasks: Issue[];
}

export interface AreaHierarchyBranch {
  areaId: number | null;
  name: string;
  goal?: string | null;
  areaTree?: AreaTree;
  tasks: TaskHierarchyItem[];
  counts: RollupCounts;
}

export interface ProjectHierarchyGroup {
  projectId: number | null;
  name: string;
  goalId?: number | null;
  areas: AreaHierarchyBranch[];
  counts: RollupCounts;
}

export interface TaskStateSection {
  key: TaskState;
  label: string;
  items: TaskHierarchyItem[];
}

export interface PlanTopStep {
  step: PlanStep;
  substeps: PlanStep[];
}

export interface PlanBreakdown {
  topLevel: PlanTopStep[];
  countedLeaves: PlanStep[];
  total: number;
  done: number;
  doing: number;
  blocked: number;
  skipped: number;
  todo: number;
}

export const TASK_SECTION_ORDER: readonly { key: TaskState; label: string }[] = [
  { key: "needs_you", label: "Needs You" },
  { key: "blocked", label: "Blocked" },
  { key: "running", label: "Working Now" },
  { key: "waiting_others", label: "Waiting on Others" },
  { key: "idle", label: "Idle" },
  { key: "not_started", label: "Not Started" },
  { key: "done", label: "Done" },
  { key: "archived", label: "Archived" },
];

export function deriveTaskState(issue: Issue): TaskState {
  if (issue.section) return issue.section;
  if (issue.status === "done" || issue.status === "canceled") return "done";
  if (issue.status === "waiting") return issue.decision || issue.action ? "needs_you" : "waiting_others";
  if (issue.status === "working") {
    if (issue.live?.blocked || issue.plan?.blocker) return "blocked";
    if (issue.live?.run || issue.live?.state === "running") return "running";
    return "running";
  }
  return "not_started";
}

function addToRollup(target: RollupCounts, issue: Issue, findingsMap?: Map<number, number>): void {
  const st = deriveTaskState(issue);
  if (st === "done" || st === "archived") target.done += 1;
  else if (st === "running") target.working += 1;
  else if (st === "needs_you" || st === "blocked") target.needsYou += 1;
  else target.notStarted += 1;
  if (findingsMap) {
    target.openFindings += findingsMap.get(issue.id) ?? 0;
  }
}

function emptyRollup(): RollupCounts {
  return { done: 0, working: 0, needsYou: 0, notStarted: 0, openFindings: 0 };
}

/** Builds a hierarchical `Project > Area > Task > Subtask` tree with rolled-up status and finding counts. */
export function buildProjectAreaHierarchy(
  projects: readonly Project[],
  areas: readonly AreaTree[],
  issues: readonly Issue[],
): ProjectHierarchyGroup[] {
  const subtasksByParent = new Map<number, Issue[]>();
  const topIssues: Issue[] = [];

  for (const iss of issues) {
    if (iss.parent) {
      const list = subtasksByParent.get(iss.parent) ?? [];
      list.push(iss);
      subtasksByParent.set(iss.parent, list);
    } else {
      topIssues.push(iss);
    }
  }

  const areaById = new Map(areas.map((a) => [a.id, a]));
  const projectById = new Map(projects.map((p) => [p.id, p]));

  // Map open findings from AreaTree nodes onto task IDs where available.
  const openFindingsByTask = new Map<number, number>();
  for (const area of areas) {
    for (const node of area.tree ?? []) {
      if (node.findings?.open) openFindingsByTask.set(node.id, node.findings.open);
    }
  }

  const projectBuckets = new Map<number | null, ProjectHierarchyGroup>();

  const ensureProject = (pid: number | null, fallbackName?: string | null): ProjectHierarchyGroup => {
    const existing = projectBuckets.get(pid);
    if (existing) return existing;
    const known = pid !== null ? projectById.get(pid) : undefined;
    const created: ProjectHierarchyGroup = {
      projectId: pid,
      name: known?.name ?? fallbackName ?? "Unassigned",
      goalId: known?.goal ?? null,
      areas: [],
      counts: emptyRollup(),
    };
    projectBuckets.set(pid, created);
    return created;
  };

  for (const iss of topIssues) {
    const knownArea = iss.area !== null && iss.area !== undefined ? areaById.get(iss.area) : undefined;
    const pid = iss.pid ?? knownArea?.pid ?? null;
    const projGroup = ensureProject(pid, iss.project);

    const areaId = knownArea ? knownArea.id : (iss.area ?? null);
    let branch = projGroup.areas.find((a) => a.areaId === areaId);
    if (!branch) {
      branch = {
        areaId,
        name: knownArea?.name ?? (areaId ? `Area #${areaId}` : "General Tasks"),
        goal: knownArea?.goal ?? null,
        areaTree: knownArea,
        tasks: [],
        counts: emptyRollup(),
      };
      projGroup.areas.push(branch);
    }

    const subs = subtasksByParent.get(iss.id) ?? [];
    branch.tasks.push({ issue: iss, subtasks: subs });
    addToRollup(branch.counts, iss, openFindingsByTask);
    for (const sub of subs) {
      addToRollup(branch.counts, sub, openFindingsByTask);
    }
  }

  // Merge AreaTree unlanded findings & summarize project counts.
  const result = Array.from(projectBuckets.values()).map((proj) => {
    const projCounts = emptyRollup();
    for (const branch of proj.areas) {
      if (branch.areaTree && branch.counts.openFindings === 0) {
        branch.counts.openFindings = (branch.areaTree.findings?.notLanded ?? 0) + (branch.areaTree.findings?.partly ?? 0);
      }
      projCounts.done += branch.counts.done;
      projCounts.working += branch.counts.working;
      projCounts.needsYou += branch.counts.needsYou;
      projCounts.notStarted += branch.counts.notStarted;
      projCounts.openFindings += branch.counts.openFindings;
    }
    proj.areas.sort((a, b) => {
      if (a.areaId === null && b.areaId !== null) return 1;
      if (a.areaId !== null && b.areaId === null) return -1;
      return a.name.localeCompare(b.name);
    });
    return { ...proj, counts: projCounts };
  });

  result.sort((a, b) => {
    if (a.projectId === null && b.projectId !== null) return 1;
    if (a.projectId !== null && b.projectId === null) return -1;
    return a.name.localeCompare(b.name);
  });

  return result;
}

export function groupTasksBySection(issues: readonly Issue[]): TaskStateSection[] {
  const subtasksByParent = new Map<number, Issue[]>();
  const topIssues: Issue[] = [];

  for (const iss of issues) {
    if (iss.parent) {
      const list = subtasksByParent.get(iss.parent) ?? [];
      list.push(iss);
      subtasksByParent.set(iss.parent, list);
    } else {
      topIssues.push(iss);
    }
  }

  const byState = new Map<TaskState, TaskHierarchyItem[]>();
  for (const iss of topIssues) {
    const key = deriveTaskState(iss);
    const list = byState.get(key) ?? [];
    list.push({ issue: iss, subtasks: subtasksByParent.get(iss.id) ?? [] });
    byState.set(key, list);
  }

  const sections: TaskStateSection[] = [];
  for (const def of TASK_SECTION_ORDER) {
    const items = byState.get(def.key);
    if (items && items.length > 0) {
      sections.push({ key: def.key, label: def.label, items });
    }
  }
  return sections;
}

/** Whether a filter asks for finished tasks (done or archived), which the Tasks page loads only then. */
export function filterWantsClosedTasks(filter: TaskFilter): boolean {
  return (filter.facets ?? []).some((pick) => pick.facet === "state" && pick.values.some((v) => v === "done" || v === "archived"));
}

export function applyLocalTaskFilter(issues: readonly Issue[], filter: TaskFilter, options?: { ultraOnly?: boolean }): Issue[] {
  const text = (filter.text ?? "").trim().toLowerCase();
  const facetMap = new Map<string, string[]>();
  for (const pick of filter.facets ?? []) {
    if (pick.values.length > 0) facetMap.set(pick.facet, pick.values);
  }

  const stateVals = facetMap.get("state");
  const ownerVals = facetMap.get("owner");
  const projectVals = facetMap.get("project");
  const areaVals = facetMap.get("area");

  return issues.filter((iss) => {
    if (options?.ultraOnly && !iss.ultra) return false;
    if (stateVals && !stateVals.includes(deriveTaskState(iss))) return false;
    if (ownerVals && !ownerVals.includes(iss.owner)) return false;
    if (projectVals) {
      const matchesProj =
        (iss.pid !== null && iss.pid !== undefined && projectVals.includes(String(iss.pid))) ||
        (iss.project && projectVals.includes(iss.project));
      if (!matchesProj) return false;
    }
    if (areaVals && (!iss.area || !areaVals.includes(String(iss.area)))) return false;

    if (!text) return true;
    const hay = `${iss.key} ${iss.title} ${iss.body ?? ""} ${iss.project ?? ""} ${iss.action ?? ""}`.toLowerCase();
    return hay.includes(text);
  });
}

/** Whether a task currently has an active live run (`task.live?.state === "running"`). */
export function isTaskLiveRunning(task: Pick<Issue, "status" | "live"> | null | undefined): boolean {
  if (!task) return false;
  if (task.status === "done" || task.status === "canceled" || task.status === "waiting") return false;
  return task.live?.state === "running";
}

/** Whether a live running task is still in its initial startup handshake. */
export function isTaskStarting(task: Pick<Issue, "status" | "live"> | null | undefined): boolean {
  if (!isTaskLiveRunning(task)) return false;
  const doing = task?.live?.doing?.trim();
  return !doing || /^starting\b/i.test(doing);
}

/** Current live activity line or active plan step title while a task worker runs. */
export function getTaskLiveActivityLine(task: Pick<Issue, "status" | "live" | "plan"> | null | undefined): string | null {
  if (!isTaskLiveRunning(task)) return null;
  const doing = task?.live?.doing?.trim();
  if (doing) return doing;
  const stepTitle = task?.plan?.current?.title?.trim();
  return stepTitle || null;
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

/** Applies a real-time `task_live` SSE event onto an `Issue`, guarding against stale timestamps. */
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

export type TaskIdleActionKind = "add_brief" | "start_now" | "open_setup" | "check_claude" | "open_huts" | "open_agents";

export interface TaskIdleDiagnostic {
  code: TaskIdleCode;
  title: string;
  message: string;
  actionLabel?: string;
  actionKind?: TaskIdleActionKind;
}

/** Plain-English explanation + direct recovery action when an open assistant task is idle. */
export function deriveTaskIdleDiagnostic(issue: Issue, emberName: string): TaskIdleDiagnostic | null {
  if (issue.owner !== "assistant") return null;
  if (issue.tracked || issue.kind === "finding") return null;
  if (isTaskLiveRunning(issue)) return null;
  if (issue.status !== "todo" && issue.status !== "working") return null;

  const liveState = issue.live?.state;
  if (
    liveState === "queued" ||
    liveState === "waiting" ||
    liveState === "done" ||
    liveState === "canceled" ||
    liveState === "held" ||
    liveState === "scheduled" ||
    (liveState === "between" && (Boolean(issue.live?.waitingOn) || Boolean(issue.live?.blocked)))
  ) {
    return null;
  }

  const idle = issue.live?.idle;
  if (idle) {
    switch (idle.code) {
      case "no_brief":
        return { code: idle.code, title: "Brief needed", message: idle.message, actionLabel: "Add brief", actionKind: "add_brief" };
      case "no_agent":
        return {
          code: idle.code,
          title: "Agent CLI not configured",
          message: idle.message,
          actionLabel: "Open Setup",
          actionKind: "open_setup",
        };
      case "provider_not_ready":
        return { code: idle.code, title: "Setup required", message: idle.message, actionLabel: "Open Setup", actionKind: "open_setup" };
      case "slots_busy":
        return { code: idle.code, title: "Queued behind active workers", message: idle.message };
      case "hut_offline":
        return { code: idle.code, title: "Device offline", message: idle.message, actionLabel: "Open Devices", actionKind: "open_huts" };
      case "agent_disabled":
        return { code: idle.code, title: "Agent disabled", message: idle.message, actionLabel: "Open Agents", actionKind: "open_agents" };
      case "placement_failed":
        return { code: idle.code, title: "Placement failed", message: idle.message, actionLabel: "Open Devices", actionKind: "open_huts" };
      case "start_deadline_exceeded":
        return {
          code: idle.code,
          title: "Start deadline exceeded",
          message: idle.message,
          actionLabel: "Retry now",
          actionKind: "start_now",
        };
      case "parked":
        return { code: idle.code, title: "Parked", message: idle.message, actionLabel: "Start now", actionKind: "start_now" };
      case "ready_to_start":
      default:
        return {
          code: idle.code,
          title: issue.status === "working" ? "Not running" : `Ready for ${emberName}`,
          message: idle.message,
          actionLabel: "Start now",
          actionKind: "start_now",
        };
    }
  }

  const parkedUntil = issue.parkedUntil ?? issue.live?.until;
  if (liveState === "parked" || Boolean(parkedUntil)) {
    return {
      code: "parked",
      title: "Parked",
      message: parkedUntil ? `Parked until ${parkedUntil}.` : "This task is parked.",
      actionLabel: "Start now",
      actionKind: "start_now",
    };
  }
  const ranViaSession =
    Boolean(issue.live?.last) ||
    Boolean(issue.live?.runner) ||
    ("runs" in issue && Array.isArray(issue.runs) && issue.runs.length > 0) ||
    ("links" in issue && Array.isArray(issue.links) && issue.links.some((l: { kind?: string }) => l.kind === "thread"));
  if (ranViaSession) {
    return null;
  }
  if (!issue.body || !issue.body.trim()) {
    return {
      code: "no_brief",
      title: "Brief needed",
      message: "Add a short brief so the assistant knows what to do.",
      actionLabel: "Add brief",
      actionKind: "add_brief",
    };
  }
  if (issue.status === "working") {
    return {
      code: "ready_to_start",
      title: "Not running",
      message: "Marked working, but no worker is running right now.",
      actionLabel: "Start now",
      actionKind: "start_now",
    };
  }
  return {
    code: "ready_to_start",
    title: `Ready for ${emberName}`,
    message: "Ready to start — click Start now or wait for the next worker check.",
    actionLabel: "Start now",
    actionKind: "start_now",
  };
}

export function computePlanBreakdown(steps: readonly PlanStep[]): PlanBreakdown {
  const topIds = new Set(steps.filter((s) => s.parent == null).map((s) => s.id));
  const topSteps: PlanStep[] = [];
  const childrenByParent = new Map<number, PlanStep[]>();
  const parentIds = new Set<number>();

  for (const step of steps) {
    if (step.parent != null) {
      parentIds.add(step.parent);
    }
    if (step.parent != null && topIds.has(step.parent)) {
      const arr = childrenByParent.get(step.parent) ?? [];
      arr.push(step);
      childrenByParent.set(step.parent, arr);
    } else {
      topSteps.push(step);
    }
  }

  // Match server plan::summary: a parent with substeps counts via its leaves, and skipped leaves are excluded from total/done.
  const leaves = steps.filter((step) => step.parent != null || !parentIds.has(step.id));
  const countedLeaves: PlanStep[] = [];
  let done = 0;
  let doing = 0;
  let blocked = 0;
  let skipped = 0;
  let todo = 0;

  for (const step of leaves) {
    if (step.state === "skipped") {
      skipped += 1;
      continue;
    }
    countedLeaves.push(step);
    if (step.state === "done") done += 1;
    else if (step.state === "doing") doing += 1;
    else if (step.state === "blocked") blocked += 1;
    else todo += 1;
  }

  return {
    topLevel: topSteps.map((step) => ({
      step,
      substeps: childrenByParent.get(step.id) ?? [],
    })),
    countedLeaves,
    total: countedLeaves.length,
    done,
    doing,
    blocked,
    skipped,
    todo,
  };
}

export interface TaskCrumb {
  label: string;
  room?: number;
  task?: number;
}

/**
 * Where a task sits in the conversation tree (ADR 0038): its room, then its parent tasks, then the task itself. The room is
 * the one its thread branched from, else its project's room, else Main.
 */
export function taskBreadcrumb(
  task: Pick<Issue, "id" | "key" | "parent" | "pid"> & { thread?: ThreadMeta | null },
  issues: readonly Issue[],
  rooms: readonly RoomRow[],
  mainName: string,
): TaskCrumb[] {
  const byId = new Map(issues.map((i) => [i.id, i]));
  const parents: Issue[] = [];
  for (let id = task.parent ?? null; id != null && parents.length < 6 && id !== task.id;) {
    const parent = byId.get(id);
    if (!parent || parents.includes(parent)) break;
    parents.unshift(parent);
    id = parent.parent ?? null;
  }
  const top = parents[0] ?? task;
  const projectRoom = top.pid != null ? rooms.find((r) => !r.task && r.project === top.pid) : undefined;
  const room: TaskCrumb =
    parents.length === 0 && task.thread
      ? { label: task.thread.parentName, room: task.thread.parent }
      : projectRoom
        ? { label: projectRoom.name, room: projectRoom.id }
        : { label: rooms.find((r) => r.id === 1)?.name ?? mainName, room: 1 };
  return [room, ...parents.map((p) => ({ label: p.key, task: p.id })), { label: task.key }];
}
