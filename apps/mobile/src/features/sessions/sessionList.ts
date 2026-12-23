import { taskKey, type AgentNow, type OpenSecondState, type RunnerSession, type ExternalThread } from "@/api";
import type { MachineNames } from "@/features/machines/machineNames";
import {
  agentFacts,
  keeps,
  sessionFacts,
  sessionPicks,
  externalThreadFacts,
  type SessionFilter,
  type SessionPicks,
} from "./sessionFilters";

// The Sessions tab's lists: your own sessions and OpenSecond's, every room's, once each; the agents working on your tasks.

export const isRunning = (status: string): boolean => status === "running" || status === "queued";

/** Your sessions and OpenSecond's, once each (your own list knows what a waiting one asks). */
export function allSessions(state: OpenSecondState | undefined): RunnerSession[] {
  const mine = state?.mySessions ?? [];
  const ids = new Set(mine.map((s) => s.id));
  return [...mine, ...(state?.sessions ?? []).filter((s) => !ids.has(s.id))];
}

export interface SessionGroups {
  agents: AgentNow[];
  running: RunnerSession[];
  recent: RunnerSession[];
  external: ExternalThread[];
  /** The Worker and Environment choices, each with its count (sessionFilters.ts). */
  picks: SessionPicks;
  /** Rows the filter leaves out. */
  hidden: number;
  /** The running and recent sessions by the task they work on (see sessionsByTask). */
  byTask: TaskSessions[];
  /** The running and recent sessions on no task: running first, then as `recent` orders them. */
  noTask: RunnerSession[];
}

/** A task's sessions on the Sessions tab: its key and title (null when the state doesn't list the task), running ones first. */
export interface TaskSessions {
  task: number;
  key: string;
  title: string | null;
  running: RunnerSession[];
  rest: RunnerSession[];
}

/**
 * The sessions by the task they work on (a session on several, under its first): a task with a session running first, then
 * one with a session waiting on you, then the one that moved last. `running` and `rest` keep the order they come in. The
 * task's title comes from the state's tasks.
 */
export function sessionsByTask(
  running: readonly RunnerSession[],
  rest: readonly RunnerSession[],
  issues: readonly { id: number; title: string }[] = [],
): { byTask: TaskSessions[]; noTask: RunnerSession[] } {
  const groups = new Map<number, TaskSessions>();
  const noTask: RunnerSession[] = [];
  const put = (s: RunnerSession, list: "running" | "rest") => {
    const task = s.tasks?.[0];
    if (task === undefined) return noTask.push(s);
    let group = groups.get(task);
    if (!group) {
      group = { task, key: taskKey(task), title: issues.find((i) => i.id === task)?.title ?? null, running: [], rest: [] };
      groups.set(task, group);
    }
    group[list].push(s);
  };
  running.forEach((s) => put(s, "running"));
  rest.forEach((s) => put(s, "rest"));
  const rank = (g: TaskSessions) => (g.running.length > 0 ? 0 : g.rest.some((s) => s.status === "waiting") ? 1 : 2);
  const latest = (g: TaskSessions) => [...g.running, ...g.rest].reduce((at, s) => (s.updatedAt > at ? s.updatedAt : at), "");
  const byTask = [...groups.values()].sort((a, b) => rank(a) - rank(b) || latest(b).localeCompare(latest(a)));
  return { byTask, noTask };
}

/**
 * Running ones (without those an agent row already shows), then the rest: waiting on you first, then the newest. The
 * filter (none: all) narrows every list; the picks count what each choice would show.
 */
export function groupSessions(state: OpenSecondState | undefined, filter: SessionFilter = {}, names?: MachineNames): SessionGroups {
  const allAgents = state?.agentsNow ?? [];
  const leads = new Set(allAgents.flatMap((a) => (a.lead && a.viewer ? [a.viewer] : [])));
  // A running lead's session is its Working now row, whether the filter keeps that row or not.
  const all = allSessions(state).filter((s) => !(isRunning(s.status) && leads.has(s.id)));
  const allExternal = state?.t3Running ?? [];
  const agents = allAgents.filter((a) => keeps(filter, agentFacts(a)));
  const shown = all.filter((s) => keeps(filter, sessionFacts(s)));
  const external = allExternal.filter((t) => keeps(filter, externalThreadFacts(t)));
  const running = shown.filter((s) => isRunning(s.status));
  const recent = shown
    .filter((s) => !isRunning(s.status))
    .sort((a, b) => Number(b.status === "waiting") - Number(a.status === "waiting") || b.updatedAt.localeCompare(a.updatedAt));
  const picks = sessionPicks(
    filter,
    [...allAgents.map(agentFacts), ...all.map(sessionFacts), ...allExternal.map(externalThreadFacts)],
    names,
  );
  const hidden = allAgents.length + all.length + allExternal.length - agents.length - shown.length - external.length;
  return { agents, running, recent, external, picks, hidden, ...sessionsByTask(running, recent, state?.issues ?? []) };
}

/** Agents by the task they work on, each task's lead first. */
export function agentsByTask(agents: readonly AgentNow[]): AgentNow[][] {
  const tasks = new Map<number, AgentNow[]>();
  for (const a of agents) tasks.set(a.task, [...(tasks.get(a.task) ?? []), a]);
  return [...tasks.values()].map((group) => [...group].sort((a, b) => Number(b.lead) - Number(a.lead)));
}

export const shortTitle = (title: string): string => title.replace(/^OpenSecond · /, "");

export function sessionStatusText(status: string): string {
  switch (status) {
    case "running":
      return "Running";
    case "queued":
      return "Starting";
    case "completed":
      return "Finished its turn";
    case "failed":
      return "Failed";
    case "interrupted":
      return "Stopped";
    case "waiting":
      return "Waiting for you";
    case "idle":
      return "Ready";
    default:
      return status.charAt(0).toUpperCase() + status.slice(1);
  }
}

/** Its tasks, project, machine (the server's `place`) and account, muted: its task keys, then "Website · Studio · Personal". */
export function sessionMeta(s: RunnerSession): string {
  return [(s.tasks ?? []).map(taskKey).join(", "), s.project, s.place, s.accountName ?? s.account]
    .filter((x): x is string => !!x)
    .join(" · ");
}

/** A session's words for a preview: no markdown marks, never the English coach's line an answer can open with. */
export function plainSessionText(s: string | null | undefined): string | null {
  if (!s) return null;
  const text = s.replace(/^\s*💬 (More natural: ".*?" — \d+\/10( · \[[^\]]*\])?|Nicely phrased — \d+\/10)\s*/, "").replace(/[*`]/g, "");
  return text.trim() === "" ? null : text;
}

/** What it said last (or asks you, while it waits), whole: a reply cut near the server's 1,500 ends at a word. */
export function sessionSummary(s: RunnerSession): string | null {
  const text = plainSessionText(s.status === "waiting" ? (s.question ?? s.last) : (s.last ?? s.statusLine));
  if (text === null) return null;
  const whole = /[.!?)"]$/.test(text) || /STATUS: [^.]*$/.test(text);
  const cut = text.lastIndexOf(" ");
  return text.length >= 1400 && !whole && cut > 0 ? `${text.slice(0, cut)} …` : text;
}

/** A folder in a home folder as ~, on Linux or macOS: "~/Documents/opensecond". */
export const shortPath = (p: string): string => p.replace(/^\/(home|Users)\/[^/]+\//, "~/");

/** "0:42", "12:05", "1:02:13": how long since `since`, ticking every second. */
export function elapsed(since: number, now: number): string {
  const s = Math.max(0, Math.floor((now - since) / 1000));
  const pad = (n: number) => String(n).padStart(2, "0");
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  return h > 0 ? `${h}:${pad(m)}:${pad(s % 60)}` : `${m}:${pad(s % 60)}`;
}

export interface SessionModel {
  id: string;
  name: string;
}

/** The models a session can run, as the server lists them (none listed: none offered here). */
export const sessionModels = (server: readonly SessionModel[] | null | undefined): readonly SessionModel[] =>
  (server ?? []).map(({ id, name }) => ({ id, name: name || id }));

/** A model's name from a list the server gave (the room's picker); its id when it isn't listed. */
export const modelName = (id: string | null | undefined, models: readonly SessionModel[] = []): string | null =>
  id ? (models.find((m) => m.id === id)?.name ?? id) : null;

/** An effort's name from the choices the server gave (`{ value, label }`); the value, capitalised, when it isn't listed. */
export const effortName = (e: string, choices: readonly { value: string; label: string }[] = []): string =>
  choices.find((c) => c.value === e)?.label ?? e.charAt(0).toUpperCase() + e.slice(1);
