import {
  ASSISTANT,
  type AttentionSurface,
  type CanonicalThreadGroup,
  type Execution,
  type Issue,
  type OpenSecondState,
  type RoomRow,
  type RunnerSession,
  type SuperviseWorkState,
} from "@/api";
import { parseInstant } from "@/format/time";
import { hasActiveRun, hasActiveRunner, planComplete, threadState } from "@/features/tasks/threadState";

// Every piece of your ember's work, wherever it runs (a worker, a coding session on a device, your own session), as one
// list: each room's Threads page and its button's dot read it (ADR 0044). A session working on a task is that
// task's item, shown once. The server sends the list; for an older server it is built here by the same rules.

export type WorkState = "running" | "queued" | "waiting" | "finished";

export interface AgentWork {
  /** `task:<id>`, or `session:<id>` for a session no task covers. */
  id: string;
  task: number | null;
  /** The session doing it, when one is. */
  session: string | null;
  title: string;
  /** `guarded`, `coding` or `direct`. */
  policy: string;
  state: WorkState;
  /** The room it belongs to: a task thread's room, never the thread itself. */
  room: number;
  /** The thread to jump into, when the task has one. */
  threadRoom: number | null;
  planDone: number | null;
  planTotal: number | null;
  /** What it is on now: its plan's step, else its session's live line. */
  step: string | null;
  /** The device it runs on, in words. */
  place: string | null;
  since: Date | null;
  updated: Date | null;
  workState?: SuperviseWorkState | null;
  threadGroup?: CanonicalThreadGroup | null;
  surface?: AttentionSurface | null;
  drawerLead?: string | null;
  statusSummary?: string | null;
}

/** How long a task closed as done stays, as just finished. */
export const FINISHED_MS = 30 * 60_000;

const RANK: Record<WorkState, number> = { running: 0, queued: 0, waiting: 1, finished: 2 };

const text = (s: string | null | undefined): string | null => s?.trim() || null;

/** The room a thread room sits in: up through thread rooms only (every top-level room's parent is Main). */
export function hostRoom(id: number, byId: Map<number, RoomRow>): number {
  let at = id;
  for (let hops = 0; hops < 4; hops += 1) {
    const row = byId.get(at);
    if (!row?.task || row.parent == null) return at;
    at = row.parent;
  }
  return at;
}

function mainRoom(rooms: readonly RoomRow[]): number {
  return rooms.find((r) => r.id === 1)?.id ?? rooms.find((r) => !r.task && r.parent == null)?.id ?? 1;
}

/** The thread room of a task, when the state names one. */
export function threadRoomOf(task: Issue, state: OpenSecondState): number | null {
  return (
    task.threadRoom ?? state.taskThreads?.find((t) => t.task === task.id)?.room ?? state.rooms?.find((r) => r.task === task.id)?.id ?? null
  );
}

/** The room a task's work belongs to: the room its thread sits in, else its channel, else its project's room, else the main room. */
export function taskRoom(task: Issue, state: OpenSecondState): number {
  const rooms = state.rooms ?? [];
  const byId = new Map(rooms.map((r) => [r.id, r]));
  const thread = threadRoomOf(task, state);
  if (thread != null && byId.has(thread)) return hostRoom(thread, byId);
  if (task.channelId != null && byId.has(task.channelId)) return hostRoom(task.channelId, byId);
  const main = mainRoom(rooms);
  const project = task.pid == null ? undefined : rooms.find((r) => !r.task && r.id !== main && r.project === task.pid);
  return project?.id ?? main;
}

/** Where a task's work stands, or null when nothing about it is live (never the backlog). */
function taskState(task: Issue, now: Date): WorkState | null {
  if (task.status === "canceled" || task.section === "archived") return null;
  const assistant = task.owner === ASSISTANT;
  if (task.status === "done") {
    const at = parseInstant(task.doneAt ?? task.updated);
    return assistant && at && now.getTime() - at.getTime() < FINISHED_MS ? "finished" : null;
  }
  if (task.status === "waiting" || task.live?.state === "waiting") return assistant ? "waiting" : null;
  if (hasActiveRunner(task)) return "running";
  const complete = planComplete(task);
  const activeRun = hasActiveRun(task);
  if (threadState(task) === "running" || (task.section === "running" && (!complete || activeRun))) return "running";
  if (task.live?.state === "queued" && (!complete || activeRun)) return "queued";
  return complete && assistant ? "finished" : null;
}

function runnerStep(task: Issue): string | null {
  const doing = text(task.live?.doing);
  if (doing) return doing;
  const watch = task.live?.watch;
  if (watch) {
    const title = text(watch.title);
    const note = text(watch.note);
    if (title && note) return `Watching: ${title} · ${note}`;
    if (title) return `Watching: ${title}`;
    if (note) return `Watching #${watch.id}: ${note}`;
    return `Watching #${watch.id}`;
  }
  const runner = text(task.live?.runner);
  if (!runner) return null;
  if (runner.startsWith("unit:")) return `Unit: ${runner.slice(5)}`;
  if (runner.startsWith("watch:")) return `Watching #${runner.slice(6)}`;
  return runner;
}

function sessionState(s: RunnerSession): WorkState | null {
  const status = s.status.toLowerCase();
  if (status === "running" || status === "working" || status === "busy") return "running";
  if (status === "queued") return "queued";
  return status === "waiting" || s.question ? "waiting" : null;
}

/** The list built here, by the server's rules, for a server that sends none. */
function build(state: OpenSecondState, now: Date): AgentWork[] {
  const rooms = state.rooms ?? [];
  const byId = new Map(rooms.map((r) => [r.id, r]));
  const live = new Map<string, RunnerSession>();
  for (const s of [...(state.sessions ?? []), ...(state.mySessions ?? [])]) if (!live.has(s.id) && sessionState(s)) live.set(s.id, s);
  const named = new Set([...live.values()].flatMap((s) => s.tasks));
  const tasks: { item: AgentWork; shown: boolean; parent: number | null }[] = [];
  for (const t of state.issues ?? []) {
    if (t.kind === "finding") continue;
    const st = taskState(t, now);
    if (!st && !named.has(t.id)) continue;
    const run = t.live?.run;
    const session = run?.session ?? null;
    const plan = t.plan && t.plan.total > 0 ? t.plan : null;
    tasks.push({
      shown: st != null,
      parent: t.parent ?? null,
      item: {
        id: `task:${t.id}`,
        task: t.id,
        session,
        title: t.title,
        policy: run?.worker ? "guarded" : session?.startsWith("r-") ? "coding" : t.owner === ASSISTANT ? "guarded" : "direct",
        state: st ?? "finished",
        room: taskRoom(t, state),
        threadRoom: threadRoomOf(t, state),
        planDone: plan?.done ?? null,
        planTotal: plan?.total ?? null,
        step:
          hasActiveRunner(t) && !run
            ? (runnerStep(t) ?? text(t.plan?.current?.title))
            : (text(t.plan?.current?.title) ?? text(t.live?.doing) ?? text(run?.title)),
        place: text(run?.place),
        since: parseInstant(run?.started ?? t.live?.since ?? null),
        updated: parseInstant(t.updated),
      },
    });
  }
  // A subtask folds into its listed parent, unless it runs while its parent doesn't.
  const isLive = (w: AgentWork) => w.state === "running" || w.state === "queued";
  const listed = new Map(tasks.filter((t) => t.shown).map((t) => [t.item.task, t.item]));
  const kept = tasks.filter((t) => {
    const parent = t.parent == null ? undefined : listed.get(t.parent);
    return !parent || (!isLive(parent) && t.shown && isLive(t.item));
  });
  const extra: AgentWork[] = [];
  for (const s of live.values()) {
    const st = sessionState(s)!;
    const doing = text(s.doing) ?? text(s.statusLine);
    const policy = s.direct ? "direct" : "coding";
    const entry = (s.tasks ?? []).map((id) => kept.find((t) => t.item.task === id)).find(Boolean);
    if (entry) {
      const it = entry.item;
      const runs = st === "running" || st === "queued";
      entry.item = {
        ...it,
        state: !entry.shown || (runs && it.state === "finished") ? st : it.state,
        policy,
        session: s.id,
        place: text(s.place),
        step: it.step ?? doing,
        since: it.since ?? parseInstant(s.since),
      };
      entry.shown = true;
      continue;
    }
    extra.push({
      id: `session:${s.id}`,
      task: s.tasks?.[0] ?? null,
      session: s.id,
      title: s.title,
      policy,
      state: st,
      room: hostRoom(s.threadRoom ?? (s.room || mainRoom(rooms)), byId),
      threadRoom: s.threadRoom ?? null,
      planDone: null,
      planTotal: null,
      step: doing,
      place: text(s.place),
      since: parseInstant(s.since),
      updated: parseInstant(s.updatedAt),
    });
  }
  return [...kept.filter((t) => t.shown).map((t) => t.item), ...extra];
}

function fromServer(state: OpenSecondState, executions: readonly Execution[]): AgentWork[] {
  const issues = new Map((state.issues ?? []).map((t) => [t.id, t]));
  return executions.map((e) => {
    const task = e.task != null ? issues.get(e.task) : undefined;
    return {
      id: e.id,
      task: e.task ?? null,
      session: e.session ?? null,
      title: e.title,
      policy: e.policy,
      state: e.state in RANK ? (e.state as WorkState) : "finished",
      room: e.room,
      threadRoom: e.threadId ?? (task ? threadRoomOf(task, state) : null),
      planDone: e.planTotal ? (e.planDone ?? 0) : null,
      planTotal: e.planTotal || null,
      step: text(e.step),
      place: text(e.place),
      since: parseInstant(e.since ?? null),
      updated: parseInstant(e.updated),
      workState: e.workState ?? null,
      threadGroup: e.threadGroup ?? null,
      surface: e.surface ?? null,
      drawerLead: text(e.drawerLead),
      statusSummary: text(e.statusSummary),
    };
  });
}

/** Every piece of agent work going on, waiting on you or just finished: under way first, then waiting, then finished. */
export function agentWork(state: OpenSecondState | undefined, now: Date = new Date()): AgentWork[] {
  if (!state) return [];
  const items = state.executions ? fromServer(state, state.executions) : build(state, now);
  return items.sort((a, b) => RANK[a.state] - RANK[b.state] || (b.updated?.getTime() ?? 0) - (a.updated?.getTime() ?? 0));
}
