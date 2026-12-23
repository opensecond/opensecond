import type { Issue, RunnerSession, TaskLive } from "@/api";
import { isRunning, shortTitle } from "@/features/sessions/sessionList";
import { parseInstant } from "@/format/time";

// A task's live state in the words its row and head use: which session or worker runs it now, what it waits on between
// turns, and how long it has been stalled.

type LiveRun = NonNullable<TaskLive["run"]>;

/** Who does a run: its session's short title, "OpenSecond's worker", or "a session" when the server names neither. */
export function runWho(run: Pick<LiveRun, "title" | "worker">): string {
  if (run.worker) return "OpenSecond's worker";
  const title = run.title?.trim();
  return title ? shortTitle(title) : "a session";
}

/** "Running · Fix the build on the Linux PC": while a turn of its own runs now; null otherwise. */
export function runningLine(task: Issue): string | null {
  const live = task.live;
  if (live?.state !== "running" || !live.run) return null;
  return `Running · ${runWho(live.run)} on ${live.run.place ?? live.run.machine}`;
}

/** A span in words: "40 min" under an hour, "3 h" under two days, else "4 d". */
export function spanWords(ms: number): string {
  const minutes = Math.max(0, Math.floor(ms / 60_000));
  if (minutes < 60) return `${minutes} min`;
  const hours = Math.floor(minutes / 60);
  return hours < 48 ? `${hours} h` : `${Math.floor(hours / 24)} d`;
}

/** Between turns: "Waiting on the merge queue", "Blocked: the signing key", or "Between turns" when its turn named nothing. */
export function betweenName(live: Pick<TaskLive, "waitingOn" | "blocked">): string {
  const on = live.waitingOn?.trim();
  if (!on) return "Between turns";
  return live.blocked ? `Blocked: ${on}` : `Waiting on ${on}`;
}

/**
 * The session that last worked on the task, by its short title: the newest of those that name it and run no turn now
 * (none when the state lists none).
 */
export function lastSessionTitle(task: Issue, sessions: readonly RunnerSession[]): string | null {
  const last = sessions
    .filter((s) => (s.tasks ?? []).includes(task.id) && !isRunning(s.status))
    .reduce<RunnerSession | null>((best, s) => (best === null || s.updatedAt > best.updatedAt ? s : best), null);
  return last ? shortTitle(last.title) : null;
}

/**
 * A live state in two parts: the state itself, drawn in its colour ("Stalled · 43 h", "Waiting on the merge queue"), and
 * the quiet words after it ("since its last turn said: Pushed it.", the session's name), which the head puts on a muted
 * line of its own and a row after the state on its one line.
 */
export interface LiveWords {
  state: string;
  quote: string | null;
}

/** Both parts as one line, for a screen reader: "Stalled · 43 h · since …". */
export function spokenWords(words: LiveWords): string {
  return words.quote ? `${words.state} · ${words.quote}` : words.state;
}

/** The most characters of the words a stalled task quotes from its last turn. */
export const QUOTE_MAX = 120;

/** `text` cut at `most` characters, ending in "…" when it was longer. */
export function cut(text: string, most: number): string {
  const chars = Array.from(text);
  return chars.length > most ? `${chars.slice(0, most).join("").trimEnd()}…` : text;
}

/** The first sentence of `text`: up to the first ".", "!", "?" or "…" followed by a space ("v0.1.0" stays whole), else all of it. */
export function firstSentence(text: string): string {
  const trimmed = text.trim();
  const end = /[.!?…](?=\s)/.exec(trimmed);
  return end ? trimmed.slice(0, end.index + 1) : trimmed;
}

/**
 * What a stalled task's last turn said, to quote: its STATUS line's "waiting on …" or "blocked: …" when it ended with
 * one, else the first sentence of its last line; QUOTE_MAX characters at most.
 */
function saidOf(live: TaskLive): string | null {
  const on = live.waitingOn?.trim();
  const said = on ? (live.blocked ? `blocked: ${on}` : `waiting on ${on}`) : firstSentence(live.last?.line ?? "");
  return said ? cut(said, QUOTE_MAX) : null;
}

/** Between turns: what it waits on ("Waiting on the merge queue"), with whose turn it was muted after it ("Fix the build"). */
export function betweenWords(task: Issue, sessions: readonly RunnerSession[]): LiveWords | null {
  const live = task.live;
  if (live?.state !== "between") return null;
  return { state: betweenName(live), quote: lastSessionTitle(task, sessions) };
}

/**
 * Stalled, as stuck: "Stalled · 40 min", then muted "since Fix the build said: waiting on the merge queue". How long since
 * its last turn ended, who said it and what (saidOf); the parts the server didn't send are left out ("Stalled · 40 min"
 * alone). Null unless the task is stalled.
 */
export function stalledWords(task: Issue, sessions: readonly RunnerSession[], now: Date = new Date()): LiveWords | null {
  const live = task.live;
  if (live?.state !== "stalled") return null;
  const since = parseInstant(live.since ?? live.last?.ended);
  const said = saidOf(live);
  const who = lastSessionTitle(task, sessions) ?? "its last turn";
  return {
    state: since ? `Stalled · ${spanWords(now.getTime() - since.getTime())}` : "Stalled",
    quote: said ? `since ${who} said: ${said}` : null,
  };
}

/** A task row's words on what is going on now: which one runs it, what it waits on between turns, or how it stalled. */
export function liveRowWords(task: Issue, sessions: readonly RunnerSession[], now: Date = new Date()): LiveWords | null {
  const running = runningLine(task);
  if (running) return { state: running, quote: null };
  return betweenWords(task, sessions) ?? stalledWords(task, sessions, now);
}
