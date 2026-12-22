import type { AgentRow, Approval, Decision, Issue, OpenSecondState, Plan, TaskArtifact, TaskLink, TaskPage, ThreadMeta } from "@/api";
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

/** Builds all compact pill bar and inline card state for Mobile `ChatScreen` thread mode. */
export function buildThreadPillSummary(input: {
  thread: ThreadMeta;
  issue?: Issue;
  fullTask?: TaskPage;
  data?: OpenSecondState;
  handoff: string | null;
}): ThreadPillSummary {
  const { thread, issue, fullTask, data, handoff } = input;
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
  const counts = plan && plan.steps.length > 0 ? planCounts(plan) : { done: summary?.done ?? 0, total: summary?.total ?? 0 };
  const state: ThreadState = merged ? threadState({ ...merged, plan: summary ?? merged.plan }) : thread.running ? "running" : "ready";
  const label = merged ? threadStateLabel({ ...merged, plan: summary ?? merged.plan }) : thread.running ? "Working" : "Ready";
  const waitingDecision = merged?.status === "waiting" ? (merged.decision ?? null) : null;
  const waitingApproval = threadWaitingApproval(data?.approvals, thread, data?.agents);
  const { outputs, media, logs, prLinks } = collectThreadOutputArtifacts(issue, fullTask, plan, waitingDecision);
  const liveScreen = resolveThreadLiveScreen(data, handoff);
  const outputsCount = outputs.length + media.length + prLinks.length;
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
  };
}
