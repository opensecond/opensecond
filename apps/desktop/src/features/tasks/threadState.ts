import type { Issue, PlanStep, TaskArtifact, TaskMoment } from "@/api/types.ts";

/** The one state a Task Thread shows, everywhere on its page. */
export type ThreadState = "running" | "waiting" | "ready" | "done" | "failed";

/** Quiet pill phases shared across Desktop ThreadsListView and Mobile ThreadPillBar. */
export type ThreadPhaseKind = "running" | "waiting" | "ci" | "merging" | "blocked" | "ready" | "done";

export interface ThreadPhase {
  kind: ThreadPhaseKind;
  label: string;
  /** Optional progress fraction (0..1) for `In CI · 5/7`. */
  progress?: number;
}

/**
 * Classifies a thread into one quiet phase pill:
 * Waiting for you, Blocked, In CI · X/Y, Merging…, Running, Ready, or Done.
 */
export function resolveThreadPhase(input: {
  group?: "waiting" | "working" | "paused" | "idle" | "resolved";
  state?: ThreadState;
  subtitle?: string | null;
  statusLabel?: string | null;
  progressFraction?: number | null;
}): ThreadPhase {
  const text = [input.statusLabel, input.subtitle].filter(Boolean).join(" ").trim();
  if (input.group === "resolved" || input.state === "done") {
    return { kind: "done", label: "Done" };
  }
  if (input.group === "waiting" || input.state === "waiting") {
    return { kind: "waiting", label: "Waiting for you" };
  }
  if (input.group === "paused") {
    return { kind: "ready", label: "Paused" };
  }
  if (input.state === "failed" || /\b(blocked|blocker|failed|failing|error|crashed)\b/i.test(text)) {
    return { kind: "blocked", label: "Blocked" };
  }
  if (/\bmerg(e|ing)\b/i.test(text)) {
    return { kind: "merging", label: "Merging…" };
  }
  if (/\bci\b|\bchecks?\b/i.test(text)) {
    const m = /(\d+)\s*\/\s*(\d+)/.exec(text);
    if (m) {
      const done = Number(m[1]);
      const total = Number(m[2]);
      const progress = total > 0 ? Math.max(0, Math.min(1, done / total)) : undefined;
      return { kind: "ci", label: `In CI · ${done}/${total}`, progress };
    }
    return { kind: "ci", label: "In CI", progress: input.progressFraction ?? undefined };
  }
  if (input.group === "working" || input.state === "running") {
    return { kind: "running", label: "Running" };
  }
  return { kind: "ready", label: input.statusLabel?.trim() || "Idle" };
}

export interface ThreadStatus {
  state: ThreadState;
  /** The badge's words. */
  label: string;
  planDone: number;
  planTotal: number;
  /** Every counted step is done. */
  complete: boolean;
}

const FAILED_LIVE = new Set(["failed", "error", "crashed"]);

/** Whether the task currently has an attached live session or worker run. */
export function hasActiveRun(task: Pick<Issue, "live">): boolean {
  return Boolean(task.live?.run);
}

/** Whether a working task is actively carried by a watch or detached unit runner. */
export function hasActiveRunner(task: Pick<Issue, "status" | "live">): boolean {
  if (task.status !== "working") return false;
  if (task.live?.watch) return true;
  const r = task.live?.runner ?? "";
  if (r.startsWith("unit:") && r.length > 5) return true;
  return r.startsWith("watch:") && r.length > 6 && (task.live?.state === "running" || task.live?.state === "scheduled");
}

function canonicalThreadState(value: string | null | undefined): ThreadState | null {
  if (value === "running" || value === "waiting" || value === "ready" || value === "done" || value === "failed") return value;
  return null;
}

/**
 * One honest state from everything the task says about itself: trusts the canonical
 * server-computed projection when present, falling back to local rules only for older servers.
 */
export function threadState(task: Pick<Issue, "status" | "live" | "plan" | "section">): ThreadStatus {
  const planTotal = task.plan?.total ?? 0;
  const planDone = Math.min(task.plan?.done ?? 0, planTotal || Infinity);
  const complete = planTotal > 0 && planDone >= planTotal;
  const canonical = canonicalThreadState(task.live?.threadState);
  const liveState = task.live?.state ?? "";
  const open = task.status === "todo" || task.status === "working";
  const activeRun = hasActiveRun(task);
  const activeRunner = hasActiveRunner(task);

  let state: ThreadState;
  if (canonical) state = canonical;
  else if (task.status === "done") state = "done";
  else if (task.status === "canceled" || task.section === "archived") state = "done";
  else if (task.status === "waiting") state = "waiting";
  else if (activeRunner) state = "running";
  else if (open && (liveState === "running" || liveState === "queued") && (!complete || activeRun)) state = "running";
  else if (FAILED_LIVE.has(liveState)) state = "failed";
  else state = "ready";

  const canonicalLabel = task.live?.statusLabel?.trim();
  const label =
    canonicalLabel ||
    (state === "running"
      ? "Working"
      : state === "waiting"
        ? "Needs you"
        : state === "done"
          ? task.status === "canceled" || task.section === "archived"
            ? "Archived"
            : "Done"
          : state === "failed"
            ? "Failed"
            : complete
              ? "Ready for review"
              : "Not running");
  return { state, label, planDone, planTotal, complete };
}

/**
 * Plain machine bookkeeping on a task ("Plan set", "Ticked …", "Requested by …", "A worker started on it",
 * "Re-checked: …", "Note on …", a runner session's own line), which belongs in Activity & logs, not the conversation.
 */
const TRACE_TEXT =
  /^(created\b|plan\b|ticked\b|step\b|started\b|stopped\b|run\b|moved\b|linked\b|branched\b|parked\b|archived\b|reopened\b|renamed\b|changed the description\b|turned ultra mode\b|note on\b|runner session\b|replied in runner session\b|(started|finished|stopped|failed|done) runner session\b|now (done|working|waiting|to do|todo|canceled|archived|checked|fixed|open)\b|all its subtasks are done\b|filed as a finding\b|looked at\b|stopped driving\b|task .+ opened|requested by\b|an? (worker|run)\b.*\b(started|finished|stopped|ended)\b|re-?checked\b)/i;

/** Engineering detail in an older line: code, a path, a commit, a command or a STATUS line. */
const TECHNICAL_TEXT =
  /(`[^`]+`|(^|\s)(\/|~\/)[\w.-]+\/[\w./-]+|\b[0-9a-f]{7,40}\b|\b(cargo|pnpm|npm|npx|vitest|jest|clippy|pubguard|gitleaks|git (commit|push|rebase|worktree))\b|\bSTATUS:|\bPR #?\d+|\bexit (code )?\d+)/;

/** Where a line of a task's history belongs: the conversation (people and checkpoints) or Activity & logs. */
export function momentPlace(moment: Pick<TaskMoment, "who" | "text" | "kind">): "conversation" | "activity" {
  switch (moment.kind) {
    case "trace":
    case "ask":
      return "activity";
    case "checkpoint":
    case "message":
      return "conversation";
    default:
      break;
  }
  // A line from before kinds: the owner's own words stay; bookkeeping and engineering detail go to the log.
  const text = (moment.text ?? "").trim();
  if (moment.who === "system" || TRACE_TEXT.test(text)) return "activity";
  if (moment.who === "owner") return "conversation";
  return TECHNICAL_TEXT.test(text) ? "activity" : "conversation";
}

export function isTraceMoment(moment: Pick<TaskMoment, "who" | "text" | "kind">): boolean {
  return momentPlace(moment) === "activity";
}

/** The top-level steps a journey track shows, in order. */
export function journeySteps(steps: readonly PlanStep[] | null | undefined): PlanStep[] {
  return (steps ?? []).filter((s) => s.parent == null && s.state !== "skipped");
}

/** Lines of a result that ask for a check: "[confirm] …", "[check] …", "[todo] …". */
export function calloutOf(line: string): { kind: "confirm"; text: string } | null {
  const m = /^\s*(?:[-*]\s*)?\[(confirm|check|verify|todo)\]\s*(.*)$/i.exec(line);
  return m ? { kind: "confirm", text: m[2] ?? "" } : null;
}

/** A run's log rather than an output: a "Browser log" note, a page capture, a `T-12.md` / `.log` file. */
export function isLogArtifact(art: Pick<TaskArtifact, "name" | "caption">): boolean {
  const caption = art.caption ?? "";
  return (
    /\b(browser )?log\b/i.test(caption) ||
    /^opened https?:\/\//i.test(caption) ||
    /\.log$/i.test(art.name) ||
    /^[a-z]{1,5}-\d+\.md$/i.test(art.name)
  );
}

const IMAGE_NAME = /\.(png|jpe?g|gif|webp|svg|avif|heic)$/i;
const VIDEO_NAME = /\.(mp4|mov|webm|m4v)$/i;

/** An output that is a picture or a video, by its kind (a MIME type or a word) or its file name; else null. */
export function mediaKind(art: Pick<TaskArtifact, "kind" | "name">): "image" | "video" | null {
  const kind = art.kind.toLowerCase();
  if (kind === "video" || kind.startsWith("video/") || VIDEO_NAME.test(art.name)) return "video";
  if (kind === "image" || kind.startsWith("image/") || IMAGE_NAME.test(art.name)) return "image";
  return null;
}

/** What a task produced, split for the output canvas: one live HTML preview, the media gallery, other files, X reply sets, and logs. */
export function splitOutputs(artifacts: readonly TaskArtifact[] | null | undefined) {
  const html: TaskArtifact[] = [];
  const media: TaskArtifact[] = [];
  const files: TaskArtifact[] = [];
  const x: TaskArtifact[] = [];
  const logs: TaskArtifact[] = [];
  for (const art of artifacts ?? []) {
    if (art.x) x.push(art);
    else if (isLogArtifact(art)) logs.push(art);
    else if (art.kind === "html" || /\.html?$/i.test(art.name)) html.push(art);
    else if (mediaKind(art)) media.push(art);
    else files.push(art);
  }
  return { preview: html[0] ?? null, media, files: [...html.slice(1), ...files], x, logs };
}
