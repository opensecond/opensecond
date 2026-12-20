import type { LivePlanItem, RoomContextUsage } from "@/api";
import { clampContextPercent, formatTokenCount, hasDisplayableContext } from "./contextFormat";
import type { RoomThread } from "./roomThreads";

/** The two sides of the room's sheet, as on the desktop's right pane: its threads, and what it holds in mind. */
export type ThreadsContextTab = "threads" | "context";

export const THREADS_CONTEXT_TABS: readonly { value: ThreadsContextTab; label: string }[] = [
  { value: "threads", label: "Threads" },
  { value: "context", label: "Context" },
];

/** A step of the working thread's plan as its checklist draws it. */
export interface InlineStep {
  id: string;
  title: string;
  mark: "done" | "doing" | "todo" | "skipped" | "failed";
}

/** The thread working now: the first one running (the list has them first), else none. */
export function workingThread(threads: readonly RoomThread[]): RoomThread | null {
  return threads.find((t) => t.running) ?? null;
}

/** The live turn's plan as checklist rows: what's done ticked, the step on now as doing, the rest still to do. */
export function inlinePlan(items: readonly LivePlanItem[] | null | undefined): InlineStep[] {
  return (items ?? []).map((item) => ({
    id: item.id,
    title: item.status === "in_progress" ? (item.activeLabel ?? item.title) : item.title,
    mark:
      item.status === "done"
        ? "done"
        : item.status === "skipped"
          ? "skipped"
          : item.status === "failed"
            ? "failed"
            : item.status === "in_progress"
              ? "doing"
              : "todo",
  }));
}

/** A thread's second line: what it's on and its ticks ("Writing the tests · 2/5"), or why it's there. */
export function threadLine(
  thread: Pick<RoomThread, "step" | "planDone" | "planTotal" | "waiting" | "finished" | "running" | "place">,
): string {
  const ticks = thread.planTotal != null && thread.planTotal > 0 ? `${thread.planDone ?? 0}/${thread.planTotal}` : null;
  const lead = thread.waiting ? "Waiting on you" : thread.finished ? "Finished" : (thread.step ?? (thread.running ? "Working" : null));
  return [lead, ticks, thread.running ? thread.place : null].filter(Boolean).join(" · ");
}

/** The Context side's lines: how full the conversation's memory is, its model, the room's Space and its agents. */
export function contextFacts(input: {
  usage: RoomContextUsage | null | undefined;
  space?: string | null;
  agents?: readonly string[];
}): { label: string; value: string }[] {
  const facts: { label: string; value: string }[] = [];
  if (input.space) facts.push({ label: "Space", value: input.space });
  if (input.agents && input.agents.length > 0) facts.push({ label: "Teammates here", value: input.agents.join(", ") });
  if (hasDisplayableContext(input.usage)) {
    const u = input.usage;
    facts.push({
      label: "Conversation memory",
      value: `${clampContextPercent(u.percent)}% · ${formatTokenCount(u.usedTokens)} of ${formatTokenCount(u.maxTokens)} tokens`,
    });
    if (u.model) facts.push({ label: "Model", value: u.model });
  }
  return facts;
}
