import type { OpenSecondState } from "@/api";
import { span } from "@/format/time";
import { agentWork } from "./agentWork";

// What your ember is working on right now, across every room: the running work behind the header's live ring. Only work
// that is running counts; at rest there is nothing, and the pill is gone.

export interface LiveWorkItem {
  /** Stable across refreshes: "task:12" or "session:r-ab". */
  key: string;
  kind: "task" | "session";
  /** The task it is, or the task a run works on. */
  task: number | null;
  /** A run with no task: its session, for its transcript. */
  session: string | null;
  title: string;
  /** The room it belongs to (a task thread's parent room, never the thread itself), when known. */
  room: number | null;
  roomName: string | null;
  /** The thread to jump into, when the task has one. */
  threadRoom: number | null;
  planDone: number | null;
  planTotal: number | null;
  /** What it is doing now: the plan's current step, else the run's own line. */
  step: string | null;
  since: Date | null;
}

/**
 * Every piece of agent work running now, wherever it runs: your ember's running tasks (a task a session on a device works
 * on shows once, as that task), and sessions no such task covers. Nothing waiting, finished or not started (ADR 0044's one
 * list, its running part).
 */
export function liveWork(state: OpenSecondState | undefined): LiveWorkItem[] {
  if (!state) return [];
  const rooms = state.rooms ?? [];
  return agentWork(state)
    .filter((w) => w.state === "running" || w.state === "queued")
    .map((w) => {
      const task = w.id.startsWith("task:");
      return {
        key: w.id,
        kind: task ? "task" : "session",
        task: w.task,
        session: task ? null : w.session,
        title: w.title,
        room: w.room,
        roomName: rooms.find((r) => r.id === w.room)?.name ?? null,
        threadRoom: w.threadRoom,
        planDone: w.planDone,
        planTotal: w.planTotal,
        step: w.step,
        since: w.since,
      };
    });
}

/** The running work a room's own bars don't already show (`shown`: their keys), so the header never says it twice. */
export function uncoveredWork(items: readonly LiveWorkItem[], shown: readonly string[]): LiveWorkItem[] {
  return items.filter((item) => !shown.includes(item.key));
}

/** `text` cut to `most` characters with an ellipsis. */
export function truncate(text: string, most: number): string {
  const clean = text.trim();
  return clean.length <= most ? clean : `${clean.slice(0, Math.max(most - 1, 1)).trimEnd()}…`;
}

/** The work in a few words: none at rest; "1 working · <step>" for one; "3 working" for more. */
export function liveWorkLabel(items: readonly LiveWorkItem[], stepChars = 22): string | null {
  if (items.length === 0) return null;
  const only = items.length === 1 ? items[0] : undefined;
  // A leading "Running:" adds nothing next to "1 working".
  const step = only?.step?.replace(/^\s*running:/i, "").trim();
  if (step) return `1 working · ${truncate(step, stepChars)}`;
  return `${items.length} working`;
}

/** A row's second line: "Main · 3/7 · Writing the tests · 12 min". */
export function liveWorkLine(item: LiveWorkItem, now: Date = new Date()): string {
  const parts: string[] = [];
  if (item.planTotal) parts.push(`${item.planDone ?? 0}/${item.planTotal}`);
  if (item.step) parts.push(item.step);
  if (item.since) parts.push(span(item.since, now));
  return parts.join(" · ");
}
