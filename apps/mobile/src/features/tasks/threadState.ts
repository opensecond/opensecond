import { OWNER, type Issue, type TaskArtifact, type TaskMoment } from "@/api";

// One honest state for a task's thread, read the same way everywhere on its page: a run stays
// "running" while a live run or active watch/unit runner is attached (even after the last plan
// step is ticked), while a stale "Starting…" overlay with no active run over a finished plan is
// treated as ready for review.

export type ThreadState = "running" | "waiting" | "ready" | "done" | "failed";

/** Quiet pill phases shared across Desktop ThreadsListView and Mobile ThreadPillBar. */
export type ThreadPhaseKind = "running" | "waiting" | "ci" | "merging" | "blocked" | "ready" | "done";

export interface ThreadPhase {
  kind: ThreadPhaseKind;
  label: string;
  progress?: number;
}

/** Classifies a thread into one quiet phase pill. */
export function resolveThreadPhase(input: {
  state?: ThreadState;
  subtitle?: string | null;
  statusLabel?: string | null;
  progressFraction?: number | null;
}): ThreadPhase {
  const text = [input.statusLabel, input.subtitle].filter(Boolean).join(" ").trim();
  if (input.state === "done") return { kind: "done", label: "Done" };
  if (input.state === "waiting") return { kind: "waiting", label: "Waiting for you" };
  if (input.state === "failed" || /\b(blocked|blocker|failed|failing|error|crashed)\b/i.test(text)) {
    return { kind: "blocked", label: "Blocked" };
  }
  if (/\bmerg(e|ing)\b/i.test(text)) return { kind: "merging", label: "Merging…" };
  if (/\bci\b|\bchecks?\b/i.test(text)) {
    const m = /(\d+)\s*\/\s*(\d+)/.exec(text);
    if (m) {
      const done = Number(m[1]);
      const total = Number(m[2]);
      return { kind: "ci", label: `In CI · ${done}/${total}`, progress: total > 0 ? Math.max(0, Math.min(1, done / total)) : undefined };
    }
    return { kind: "ci", label: "In CI", progress: input.progressFraction ?? undefined };
  }
  if (input.state === "running") return { kind: "running", label: "Running" };
  return { kind: "ready", label: input.statusLabel?.trim() || "Ready" };
}

const failedLive = new Set(["failed", "error", "crashed"]);

type ThreadTask = Pick<Issue, "status" | "live" | "plan">;

/** Every step of its plan is done. */
export function planComplete(task: Pick<Issue, "plan">): boolean {
  const total = task.plan?.total ?? 0;
  return total > 0 && (task.plan?.done ?? 0) >= total;
}

/** Whether the task currently has an attached live session or worker run. */
export function hasActiveRun(task: Pick<Issue, "live">): boolean {
  return Boolean(task.live?.run);
}

/** Whether a working task is actively carried by a watch or detached unit runner. */
export function hasActiveRunner(task: Pick<Issue, "status" | "live">): boolean {
  if (task.status !== "working") return false;
  if (task.live?.watch) return true;
  const runner = task.live?.runner ?? "";
  if (/^unit:.+/.test(runner)) return true;
  return /^watch:.+/.test(runner) && (task.live?.state === "running" || task.live?.state === "scheduled");
}

function canonicalThreadState(value: string | null | undefined): ThreadState | null {
  if (value === "running" || value === "waiting" || value === "ready" || value === "done" || value === "failed") return value;
  return null;
}

/** The task thread's one state: trusts the server's canonical projection when present. */
export function threadState(task: ThreadTask): ThreadState {
  const canonical = canonicalThreadState(task.live?.threadState);
  if (canonical) return canonical;
  if (task.status === "done") return "done";
  const live = task.live?.state ?? "";
  if (failedLive.has(live)) return "failed";
  if (task.status === "waiting") return "waiting";
  if (hasActiveRunner(task)) return "running";
  if (
    (live === "running" || live === "queued") &&
    (task.status === "todo" || task.status === "working") &&
    (!planComplete(task) || hasActiveRun(task))
  ) {
    return "running";
  }
  return "ready";
}

/** Its badge's words: trusts the server's canonical label when present. */
export function threadStateLabel(task: ThreadTask): string {
  const canonical = task.live?.statusLabel?.trim();
  if (canonical) return canonical;
  switch (threadState(task)) {
    case "running":
      return "Working";
    case "waiting":
      return "Needs you";
    case "done":
      return "Done";
    case "failed":
      return "Failed";
    default:
      return planComplete(task) ? "Ready for review" : "Not running";
  }
}

export type ThreadPrimary = "stop" | "markDone" | "decide" | "reopen" | null;

/** The page's one main action: Stop while it runs, Mark done when it's ready, the answer when it waits, Reopen once done. */
export function threadPrimary(task: Pick<Issue, "status" | "live" | "plan" | "decision">): ThreadPrimary {
  if (task.status === "canceled") return null;
  switch (threadState(task)) {
    case "running":
      return "stop";
    case "waiting":
      return (task.decision?.options?.length ?? 0) > 0 ? "decide" : "markDone";
    case "done":
      return "reopen";
    case "failed":
    case "ready":
      return "markDone";
  }
}

/** The ring's fill: done of total, at least a sliver while running so it never looks stopped; waiting shows only real progress. */
export function ringFraction(done: number, total: number, state: "running" | "waiting" | "done" | "idle"): number {
  if (state === "done") return 1;
  const f = total > 0 ? Math.min(1, Math.max(0, done / total)) : 0;
  return state === "running" ? Math.max(f, 0.12) : f;
}

/** The ring state a thread shows. */
export function ringState(state: ThreadState): "running" | "waiting" | "done" | "idle" {
  if (state === "running") return "running";
  if (state === "waiting") return "waiting";
  if (state === "done") return "done";
  return "idle";
}

// The thread body keeps the conversation; the system's own bookkeeping goes to the execution trace.

const systemWords = new Set([
  "Started",
  "Back to to do",
  "Waiting on the owner",
  "Done",
  "Canceled",
  "Archived by the owner",
  "Unarchived by the owner",
  "Created",
  "Created by OpenSecond",
  "Created by the assistant",
  "A worker started on it",
]);
const systemPrefixes = [
  "Plan set",
  "Plan updated",
  "Ticked",
  "Step ",
  "Created by",
  "Moved to",
  "Run ",
  "Worker ",
  "Session ",
  "Requested by ",
  "Re-checked",
  "Rechecked",
];

/**
 * How the server's bookkeeping lines open, for lines written before each line said where it shows: lifecycle, plan, run
 * and session notes, state changes, re-checks and finding notes. A line that only mentions one of these words later on
 * is still something said.
 */
const traceOpenings =
  /^(created\b|plan\b|ticked\b|step\b|started\b|stopped\b|run\b|moved\b|linked\b|branched\b|parked\b|archived\b|reopened\b|renamed\b|changed the description\b|turned ultra mode\b|note on\b|runner session\b|replied in runner session\b|requested by\b|an? (worker|run)\b.*\b(started|finished|stopped|ended)\b|re-?checked\b|now (to do|todo|working|waiting|done|canceled|cancelled|archived|landed|blocked|ready|in review|in progress|running on|answering with|in)\b|all its subtasks are done\b|filed as a finding\b|looked at\b)/i;

/**
 * A moment that only records what the system did (state changes, plan bookkeeping, re-checks), not something said: it
 * goes to Activity & logs. The line's own `kind` decides first (`trace` and `ask` there, `checkpoint` and `message` in
 * the conversation); an older line without one is read by who wrote it and how it opens.
 */
export function isSystemMoment(moment: Pick<TaskMoment, "text"> & Partial<Pick<TaskMoment, "who" | "kind">>): boolean {
  if (moment.kind === "trace" || moment.kind === "ask") return true;
  if (moment.kind === "checkpoint" || moment.kind === "message") return false;
  if (moment.who === "system") return true;
  const text = (moment.text ?? "").trim();
  return systemWords.has(text) || systemPrefixes.some((p) => text.startsWith(p)) || traceOpenings.test(text);
}

/** A line for the conversation: what people said and the work's own checkpoints. */
export function isConversationMoment(moment: Pick<TaskMoment, "text"> & Partial<Pick<TaskMoment, "who" | "kind">>): boolean {
  return !isSystemMoment(moment);
}

/** A task's history split for its page: the conversation, and Activity & logs; each in the order it came. */
export function splitHistory<M extends Pick<TaskMoment, "text"> & Partial<Pick<TaskMoment, "who" | "kind">>>(
  history: readonly M[],
): { conversation: M[]; activity: M[] } {
  const conversation: M[] = [];
  const activity: M[] = [];
  for (const m of history) (isSystemMoment(m) ? activity : conversation).push(m);
  return { conversation, activity };
}

/** The conversation on a task: what people and the assistant said, newest last, without the one shown as its result. */
export function conversation(history: readonly TaskMoment[], result: string | null, max = 6): TaskMoment[] {
  const said = history.filter((m) => (m.text ?? "").trim() && !isSystemMoment(m));
  const lastWord = [...said].reverse().find((m) => m.who !== OWNER);
  return said.filter((m) => !(result && m === lastWord && (m.text ?? "").trim() === result)).slice(-max);
}

/** A run's log rather than an output: a "Browser log" note, a page capture, a `T-12.md` or `.log` file. */
export function isLogArtifact(art: Pick<TaskArtifact, "name" | "caption">): boolean {
  const caption = art.caption ?? "";
  return (
    /\b(browser )?log\b/i.test(caption) ||
    /^opened https?:\/\//i.test(caption) ||
    /\.log$/i.test(art.name) ||
    /^[a-z]{1,5}-\d+\.md$/i.test(art.name)
  );
}

const imageName = /\.(png|jpe?g|gif|webp|svg|avif|heic)$/i;
const videoName = /\.(mp4|mov|webm|m4v)$/i;

/** An output that is a picture or a video, by its kind (a MIME type or a word) or its file name; else null. */
export function mediaKind(art: Pick<TaskArtifact, "kind" | "name">): "image" | "video" | null {
  const kind = art.kind.toLowerCase();
  if (kind === "video" || kind.startsWith("video/") || videoName.test(art.name)) return "video";
  if (kind === "image" || kind.startsWith("image/") || imageName.test(art.name)) return "image";
  return null;
}

/**
 * What a task produced, for the top of its page: an HTML deliverable first, its pictures and videos for the gallery, the
 * other files, and its run logs apart.
 */
export function splitOutputs(artifacts: readonly TaskArtifact[]): {
  outputs: TaskArtifact[];
  media: TaskArtifact[];
  logs: TaskArtifact[];
} {
  const logs = artifacts.filter((a) => isLogArtifact(a));
  const rest = artifacts.filter((a) => !isLogArtifact(a));
  const isHtml = (a: TaskArtifact) => a.kind === "html" || /\.html?$/i.test(a.name);
  const isMedia = (a: TaskArtifact) => !a.x && !isHtml(a) && mediaKind(a) !== null;
  return { outputs: [...rest.filter(isHtml), ...rest.filter((a) => !isHtml(a) && !isMedia(a))], media: rest.filter(isMedia), logs };
}

/** What the task came to: its latest word from the assistant, else its last line. */
export function resultText(task: Pick<Issue, "last">, history: readonly TaskMoment[]): string | null {
  for (let i = history.length - 1; i >= 0; i -= 1) {
    const m = history[i]!;
    const text = (m.text ?? "").trim();
    if (m.who !== OWNER && !isSystemMoment(m) && text) return text;
  }
  return task.last?.trim() || null;
}

const calloutMark = /\[(confirm|check|verify|todo|decide)\]/i;

/** The lines of a result that ask you to confirm or check something, without their markers. */
export function resultCallouts(text: string | null): string[] {
  if (!text) return [];
  return text
    .split("\n")
    .filter((line) => calloutMark.test(line))
    .map((line) =>
      line
        .replace(calloutMark, "")
        .replace(/^[\s>*-]+/, "")
        .trim(),
    )
    .filter(Boolean);
}

/** The composer's invitation: steer it while it runs, follow up once it's back. */
export function composerPlaceholder(state: ThreadState): string {
  if (state === "running") return "Steer this task...";
  if (state === "waiting") return "Answer in your own words...";
  return "Ask for a revision or follow up...";
}

/** How long it has run, short: "now", "14m", "1h 4m". */
export function elapsedWords(since: Date | null, now: Date = new Date()): string | null {
  if (!since) return null;
  const min = Math.max(0, Math.floor((now.getTime() - since.getTime()) / 60_000));
  if (min < 1) return "now";
  if (min < 60) return `${min}m`;
  const hr = Math.floor(min / 60);
  return min % 60 ? `${hr}h ${min % 60}m` : `${hr}h`;
}

/** The hero's step line: "Step 3 of 5 · 14m elapsed". */
export function stepMeta(done: number, total: number, elapsed: string | null, state: ThreadState): string {
  const parts: string[] = [];
  if (total > 0) parts.push(`Step ${Math.min(done + (state === "running" || state === "waiting" ? 1 : 0), total)} of ${total}`);
  if (elapsed) parts.push(elapsed === "now" ? "just started" : `${elapsed} elapsed`);
  return parts.join(" · ");
}
