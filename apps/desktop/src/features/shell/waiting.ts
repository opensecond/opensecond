import { useMemo } from "react";
import type { Approval } from "@/api/types.ts";
import { useWorkspace } from "@/state/WorkspaceContext.tsx";

/** The short line under a row that something waits on you: "Waiting for your yes", or "3 waiting for your yes". */
export function waitingSubtitle(count: number): string {
  return count === 1 ? "Waiting for your yes" : `${count} waiting for your yes`;
}

/** The greeting strip's count: "1 thing waiting for your yes", "3 things waiting for your yes". */
export function waitingThings(count: number): string {
  return `${count} ${count === 1 ? "thing" : "things"} waiting for your yes`;
}

const COUNT_WORDS = ["No", "One", "Two", "Three", "Four", "Five", "Six", "Seven", "Eight", "Nine", "Ten"] as const;

/** The greeting's second line: "Three things are waiting for your yes", "One thing is waiting for your yes". */
export function waitingSentence(count: number): string {
  const n = Math.max(0, Math.floor(count));
  const word = COUNT_WORDS[n] ?? String(n);
  return n === 1 ? `${word} thing is waiting for your yes` : `${word} things are waiting for your yes`;
}

/** Morning before noon, afternoon until six, evening after: the greeting the Lead's chat opens with. */
export function greetingFor(date: Date): string {
  const hour = date.getHours();
  if (hour >= 5 && hour < 12) return "Good morning";
  if (hour >= 12 && hour < 18) return "Good afternoon";
  return "Good evening";
}

/**
 * Pending approvals that wait on you, counted by the Agent that asked: from the approvals list when the state carries it,
 * and never fewer than the count each Agent reports itself (`pendingApprovals`).
 */
export function pendingApprovalsByAgent(
  approvals: readonly Approval[] | null | undefined,
  agents?: readonly { id: string; pendingApprovals?: number | null }[] | null,
): Map<string, number> {
  const byAgent = new Map<string, number>();
  for (const a of approvals ?? []) {
    if (a.state !== "pending" || a.waitsOnOwner === false) continue;
    byAgent.set(a.agent, (byAgent.get(a.agent) ?? 0) + 1);
  }
  for (const agent of agents ?? []) {
    const own = agent.pendingApprovals ?? 0;
    if (own > (byAgent.get(agent.id) ?? 0)) byAgent.set(agent.id, own);
  }
  return byAgent;
}

/** The workspace's pending approvals by Agent id, kept in step with the live state. */
export function useApprovalsByAgent(): Map<string, number> {
  const approvals = useWorkspace((s) => s.state?.approvals);
  const agents = useWorkspace((s) => s.state?.agents);
  return useMemo(() => pendingApprovalsByAgent(approvals, agents), [approvals, agents]);
}
