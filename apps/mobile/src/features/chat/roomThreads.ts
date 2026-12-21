import type { OpenSecondState, TaskStatus } from "@/api";
import { agentWork } from "@/features/liveWork/agentWork";

// A room's agent work: what runs now, what waits on you, and what has just finished, whatever runs it (a worker, a coding
// session on a device, your own session). Never the backlog. It is the same list the header's live ring reads (ADR 0044),
// only this room's. The Threads sheet lists it all; the island floating at the room's top only what is still active.

export interface RoomThread {
  /** `task:<id>`, or `session:<id>` for a session no task covers. */
  id: string;
  /** Its task, when it is one. */
  task: number | null;
  /** The session doing it, when one is. */
  session: string | null;
  key: string;
  title: string;
  status: TaskStatus;
  /** `guarded`, `coding` or `direct`. */
  policy: string;
  /** Running now. */
  running: boolean;
  /** Waiting on you. */
  waiting: boolean;
  /** Just finished: ready for your review, or done in the last half hour. */
  finished: boolean;
  /** What it is on now: the plan's current step, else its session's live line. */
  step: string | null;
  planDone: number | null;
  planTotal: number | null;
  /** The device it runs on, in words. */
  place: string | null;
  /** The thread room to open, when the task has one. */
  threadRoom: number | null;
  lastAt: Date | null;
}

export { FINISHED_MS } from "@/features/liveWork/agentWork";

/**
 * The live agent work of `room` (its tasks' threads, the tasks of its project, sessions working there): running first,
 * then waiting on you, then just finished, newest first in each.
 */
export function roomThreads(state: OpenSecondState | undefined, room: number, now: Date = new Date()): RoomThread[] {
  if (!state) return [];
  const issues = new Map((state.issues ?? []).map((t) => [t.id, t]));
  return agentWork(state, now)
    .filter((w) => w.room === room)
    .map((w) => {
      const issue = w.task != null && w.id.startsWith("task:") ? issues.get(w.task) : undefined;
      return {
        id: w.id,
        task: w.task,
        session: w.session,
        key: issue?.key ?? w.session ?? w.id,
        title: w.title,
        status: issue?.status ?? (w.state === "waiting" ? "waiting" : "working"),
        policy: w.policy,
        running: w.state === "running" || w.state === "queued",
        waiting: w.state === "waiting",
        finished: w.state === "finished",
        step: w.step,
        planDone: w.planDone,
        planTotal: w.planTotal,
        place: w.place,
        threadRoom: w.threadRoom === room ? null : w.threadRoom,
        lastAt: w.updated,
      };
    });
}

/**
 * What the island shows of a room's threads: only what runs now or waits on you, in the list's own order (running first).
 * What has finished stays in the room's Threads sheet; a plan with every step done counts as finished whatever its state
 * says. Empty: no island.
 */
export function activeRoomThreads(threads: readonly RoomThread[]): RoomThread[] {
  return threads.filter((t) => (t.running || t.waiting) && !(t.planTotal && (t.planDone ?? 0) >= t.planTotal));
}

/** The island's summary line: "2 working · 3 threads". */
export function roomThreadsLine(threads: readonly RoomThread[]): string {
  const running = threads.filter((t) => t.running).length;
  const count = `${threads.length} ${threads.length === 1 ? "thread" : "threads"}`;
  return running > 0 ? `${running} working · ${count}` : count;
}

/** A thread's line on the island: "3/7 · Write component tests", "2/4 · Waiting on you", "Editing · MacBook Pro". */
export function roomThreadStep(
  t: Pick<RoomThread, "planDone" | "planTotal" | "waiting" | "running" | "step" | "status"> & Partial<Pick<RoomThread, "place" | "policy">>,
): string {
  const plan = t.planTotal ? `${t.planDone ?? 0}/${t.planTotal}` : null;
  const words = t.waiting ? "Waiting on you" : t.running ? (t.step ?? "Working") : t.status === "done" ? "Done" : "Ready for review";
  const where = t.place && t.policy && t.policy !== "guarded" ? ` · ${t.place}` : "";
  return (plan ? `${plan} · ${words}` : words) + where;
}

/**
 * A live thread's conversational subtitle in the room's floating card: leads with live/waiting status,
 * omits zeroed 0/N checklist counts, and keeps real progress quiet at the end.
 */
export function roomThreadSummary(
  t: Pick<RoomThread, "planDone" | "planTotal" | "waiting" | "running" | "step" | "status"> & Partial<Pick<RoomThread, "place" | "policy">>,
): string {
  const done = t.planDone ?? 0;
  const progress = t.planTotal && done > 0 ? `${done}/${t.planTotal}` : null;
  const words = t.waiting
    ? "Waiting for your reply"
    : t.running
      ? (t.step ?? "Working")
      : t.status === "done"
        ? "Done"
        : "Ready for review";
  const where = t.place && t.policy && t.policy !== "guarded" ? t.place : null;
  return [words, progress, where].filter(Boolean).join(" · ");
}

/** The island's dot: amber when a thread waits on you, indigo while one runs, else quiet. */
export function roomIslandTone(threads: readonly RoomThread[]): "waiting" | "working" | "idle" {
  if (threads.some((t) => t.waiting)) return "waiting";
  if (threads.some((t) => t.running)) return "working";
  return "idle";
}

/** A live thread's key on the island: `r:<id>` while it runs, `w:<id>` while it waits on you. Finished ones have none. */
export function liveKey(t: Pick<RoomThread, "running" | "waiting" | "task"> & { id?: string }): string | null {
  const ref = t.task ?? t.id;
  return t.running ? `r:${ref}` : t.waiting ? `w:${ref}` : null;
}

/** The live keys of a room's threads. */
export function liveKeys(threads: readonly RoomThread[]): string[] {
  return threads.map(liveKey).filter((k): k is string => k !== null);
}
