import type {
  AgentRow,
  Approval,
  Decision,
  Issue,
  OpenSecondState,
  Plan,
  TaskArtifact,
  TaskLink,
  TaskPage,
  ThreadAssigneeKind,
  ThreadDetail,
  ThreadMeta,
} from "@/api";
import { waitsOnYou } from "@/features/approvals/model";
import { pagePlan, stepLink } from "@/features/tasks/plan";
import { planCounts, stepResults } from "@/features/tasks/planView";
import { splitOutputs, threadState, threadStateLabel, type ThreadState } from "@/features/tasks/threadState";

export type ThreadLiveScreenTarget =
  { kind: "cloudVm"; vmId: string; hostname?: string; label: string } | { kind: "browser"; label: string } | null;

export interface ThreadPillSummary {
  state: ThreadState;
  label: string;
  planDone: number;
  planTotal: number;
  showPlan: boolean;
  plan: Plan | null;
  outputsCount: number;
  outputs: TaskArtifact[];
  media: TaskArtifact[];
  logs: TaskArtifact[];
  prLinks: TaskLink[];
  liveScreen: ThreadLiveScreenTarget;
  waitingDecision: Decision | null;
  waitingApproval: Approval | undefined;
  waitingSince?: string | null;
  assigneeKind?: ThreadAssigneeKind | null;
  assigneeAgentId?: string | null;
  assigneeLabel: string;
  fenceToken?: number | null;
  budgetAllocatedCents?: number | null;
  budgetSpentCents?: number | null;
}

/** Resolves the active Live Screen target (Browser handoff / active browser, or running Cloud VM display). */
export function resolveThreadLiveScreen(data: OpenSecondState | undefined, handoff: string | null): ThreadLiveScreenTarget {
  if (handoff || data?.browser?.connected) {
    return { kind: "browser", label: handoff ? "Browser · handoff" : "Live screen" };
  }
  const activeScreen = data?.liveScreen?.sessions?.find((s) => s.sidecarState === "running") ?? null;
  const vms = data?.cloudVms?.vms ?? [];
  if (activeScreen) {
    const matchedVm = vms.find((v) => v.id === activeScreen.vmId);
    return {
      kind: "cloudVm",
      vmId: activeScreen.vmId,
      ...(matchedVm?.hostname ? { hostname: matchedVm.hostname } : {}),
      label: "Live screen",
    };
  }
  const runningVm = vms.find((v) => v.hasDisplay && (v.state === "running" || v.activeViewers > 0)) ?? null;
  if (runningVm) {
    return {
      kind: "cloudVm",
      vmId: runningVm.id,
      hostname: runningVm.hostname,
      label: "Live screen",
    };
  }
  return null;
}

/** Finds the oldest pending approval waiting on the owner that belongs to this thread (by task or room agent). */
export function threadWaitingApproval(
  approvals: readonly Approval[] | null | undefined,
  thread: Pick<ThreadMeta, "task" | "room">,
  agents?: readonly Pick<AgentRow, "id" | "room">[] | null,
): Approval | undefined {
  return (approvals ?? [])
    .filter((a) => a.state === "pending" && waitsOnYou(a))
    .filter((a) => {
      if (thread.task != null && a.task === thread.task) return true;
      const agentRoom = agents?.find((ag) => ag.id === a.agent)?.room;
      return agentRoom != null && agentRoom === thread.room;
    })
    .sort((a, b) => a.createdAt.localeCompare(b.createdAt))[0];
}

/** Combines plan step results and artifacts into outputs/media/logs (omitting media claimed by decision cards). */
export function collectThreadOutputArtifacts(
  issue: Issue | undefined,
  fullTask: TaskPage | undefined,
  plan: Plan | null,
  decision: Decision | null,
): { outputs: TaskArtifact[]; media: TaskArtifact[]; logs: TaskArtifact[]; prLinks: TaskLink[] } {
  const claimed = new Set((decision?.choices ?? []).flatMap((c) => c.media ?? []));
  const rawArtifacts = issue?.artifacts ?? fullTask?.artifacts ?? [];
  const results = rawArtifacts.filter((a) => !claimed.has(a.id));
  const fromSteps = stepResults(plan).flatMap(({ step, link }): TaskArtifact[] => {
    const read = stepLink(link);
    if (!read || read.kind === "text") return [];
    return [
      {
        id: -step.id,
        kind: read.kind === "web" ? "link" : "file",
        name: `From: ${step.title}`,
        caption: read.kind === "server" && step.note ? step.note : read.text,
        url: link,
        at: step.finished ?? step.updated,
      },
    ];
  });
  const { outputs, media, logs } = splitOutputs([...fromSteps, ...results]);
  const prLinks = (fullTask?.links ?? []).filter(
    (l) => /^https?:\/\//i.test(l.ref) || l.kind === "pr" || l.ref.toLowerCase().includes("/pull/"),
  );
  return { outputs, media, logs, prLinks };
}

/** Projects a canonical `ThreadDetail` response into the legacy `TaskPage` shape during the compat window. */
export function threadDetailToTaskPage(detail: ThreadDetail): TaskPage {
  const work = detail.work;
  const subThreads: Issue[] = (detail.subThreads ?? []).map((sub) => ({
    id: sub.work?.taskId ?? sub.id,
    key: sub.work?.key ?? sub.handle,
    title: sub.title,
    owner: sub.work?.owner ?? "assistant",
    status: sub.work?.taskStatus ?? (sub.status === "done" ? "done" : sub.status === "needs_you" ? "waiting" : "working"),
    priority: sub.work?.priority ?? 0,
    today: sub.work?.today ?? false,
    updated: sub.updatedAt,
    plan: sub.work?.plan ?? null,
    threadRoom: sub.id,
    channelId: sub.channelId,
  }));
  return {
    id: work?.taskId ?? detail.id,
    key: work?.key ?? detail.handle,
    title: detail.title,
    body: work?.brief ?? null,
    owner: work?.owner ?? "assistant",
    status:
      work?.taskStatus ??
      (detail.status === "done"
        ? "done"
        : detail.status === "needs_you"
          ? "waiting"
          : detail.status === "archived"
            ? "canceled"
            : "working"),
    priority: work?.priority ?? 0,
    size: work?.size ?? null,
    due: work?.due ?? null,
    hard: work?.hard ?? false,
    deadline: work?.deadline ?? null,
    goal: work?.goal ?? null,
    pid: work?.project ?? null,
    today: work?.today ?? false,
    parkedUntil: work?.parkedUntil ?? null,
    eta: work?.eta ?? null,
    model: work?.model ?? null,
    tracked: work?.tracked ?? false,
    ultra: work?.ultra ?? false,
    progress: work?.progress ?? null,
    total: work?.total ?? null,
    unit: work?.unit ?? null,
    action: work?.action ?? null,
    decision: work?.decision ?? null,
    plan: work?.plan ?? detail.plan?.summary ?? null,
    updated: detail.updatedAt,
    spaceId: detail.spaceId,
    threadRoom: detail.id,
    channelId: detail.channelId,
    artifacts: detail.artifacts ?? [],
    links: detail.links ?? [],
    runs: detail.runs ?? [],
    history: detail.history ?? [],
    fullPlan: detail.plan ?? undefined,
    subtasks: subThreads,
    live: {
      state: detail.threadState,
      alarm: detail.activity === "error",
      doing: detail.execution?.doing ?? null,
      runner: detail.execution?.runner ?? null,
      since: detail.execution?.since ?? null,
      workState: detail.workState ?? null,
      threadState: detail.threadState,
      threadGroup: detail.threadGroup,
      surface: detail.surface,
      drawerLead: detail.drawerLead ?? null,
      statusLabel: detail.statusLabel,
      statusSummary: detail.statusSummary,
      threadStatus: detail.status,
      executionActivity: detail.activity,
    },
    thread: {
      room: detail.id,
      parent: detail.parentThreadId ?? detail.channelId,
      parentName: "",
      task: work?.taskId ?? detail.id,
      anchor: detail.anchorMessageId ?? null,
      anchorPreview: detail.anchorPreview ?? null,
      running: detail.activity === "thinking" || detail.activity === "running_tools",
    },
  };
}

/** Builds all compact pill bar and inline card state for Mobile `ChatScreen` thread mode. */
export function buildThreadPillSummary(input: {
  thread: ThreadMeta;
  issue?: Issue;
  detail?: ThreadDetail | null;
  fullTask?: TaskPage;
  data?: OpenSecondState;
  handoff: string | null;
}): ThreadPillSummary {
  const { thread, issue, detail, data, handoff } = input;
  const fullTask = input.fullTask ?? (detail ? threadDetailToTaskPage(detail) : undefined);
  const merged: Issue | undefined = issue
    ? {
        ...issue,
        artifacts: issue.artifacts ?? fullTask?.artifacts,
        body: issue.body ?? fullTask?.body,
        decision: issue.decision ?? fullTask?.decision,
        plan: fullTask?.fullPlan?.summary ?? issue.plan,
      }
    : fullTask;

  const planFromPage = pagePlan(fullTask);
  const summary = planFromPage?.summary ?? merged?.plan ?? null;
  const plan: Plan | null = summary ? (planFromPage ?? { steps: [], summary }) : null;
  const counts = plan && (plan.steps?.length ?? 0) > 0 ? planCounts(plan) : { done: summary?.done ?? 0, total: summary?.total ?? 0 };
  const state: ThreadState = merged ? threadState({ ...merged, plan: summary ?? merged.plan }) : thread.running ? "running" : "ready";
  const label = merged ? threadStateLabel({ ...merged, plan: summary ?? merged.plan }) : thread.running ? "Working" : "Ready";
  const waitingDecision = merged?.status === "waiting" ? (merged.decision ?? null) : null;
  const waitingApproval = threadWaitingApproval(detail?.approvals ?? data?.approvals, thread, data?.agents);
  const waitingSince = waitingDecision?.asked ?? waitingApproval?.createdAt ?? null;
  const { outputs, media, logs, prLinks } = collectThreadOutputArtifacts(issue, fullTask, plan, waitingDecision);
  const liveScreen = resolveThreadLiveScreen(data, handoff);
  const outputsCount = outputs.length + media.length + prLinks.length;
  const assigneeKind: ThreadAssigneeKind = detail?.assigneeKind ?? (detail?.assigneeAgentId ? "agent" : "human");
  const assigneeAgentId = detail?.assigneeAgentId ?? null;
  const assigneeAgent = assigneeAgentId ? data?.agents?.find((a) => a.id === assigneeAgentId) : undefined;
  const assigneeLabel = assigneeKind === "agent" && assigneeAgentId ? (assigneeAgent?.name ?? assigneeAgentId) : "You";
  const budgetAllocatedCents = detail?.budgetAllocatedCents ?? detail?.work?.budgetAllocatedCents ?? null;
  const budgetSpentCents = detail?.budgetSpentCents ?? detail?.work?.budgetSpentCents ?? null;
  return {
    state,
    label,
    planDone: counts.done,
    planTotal: counts.total,
    showPlan: counts.total > 0 || fullTask?.fullPlan != null || state === "running",
    plan,
    outputsCount,
    outputs,
    media,
    logs,
    prLinks,
    liveScreen,
    waitingDecision,
    waitingApproval,
    waitingSince,
    assigneeKind,
    assigneeAgentId,
    assigneeLabel,
    fenceToken: detail?.fenceToken ?? null,
    budgetAllocatedCents,
    budgetSpentCents,
  };
}
