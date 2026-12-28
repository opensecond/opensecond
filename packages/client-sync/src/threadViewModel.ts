export type ThreadGroupKey = "waiting" | "working" | "paused" | "idle" | "resolved";

export const THREAD_GROUP_RANK: Readonly<Record<ThreadGroupKey, number>> = {
  waiting: 0,
  working: 1,
  paused: 2,
  idle: 3,
  resolved: 4,
};

export interface ClassifyThreadGroupInput {
  threadGroup?: string | null;
  status?: string | null;
  live?: string | null;
  section?: string | null;
  hasDecision?: boolean;
  busy?: boolean;
  needs?: number;
}

export interface FormatThreadStatusLabelInput extends ClassifyThreadGroupInput {
  group?: ThreadGroupKey | null;
  statusLabel?: string | null;
}

export interface ThreadCountsSummary {
  waiting: number;
  working: number;
  paused: number;
  idle: number;
  resolved: number;
  activeCount: number;
  totalCount: number;
}

export type ThreadGroupLike = ThreadGroupKey | { group: ThreadGroupKey } | ClassifyThreadGroupInput;

const GROUP_LABELS: Readonly<Record<ThreadGroupKey, string>> = {
  waiting: "Waiting for you",
  working: "Working",
  paused: "Paused",
  idle: "Idle",
  resolved: "Done",
};

function parseCanonicalGroup(value: string | null | undefined): ThreadGroupKey | null {
  const normalized = value?.trim().toLowerCase();
  if (
    normalized === "waiting" ||
    normalized === "working" ||
    normalized === "paused" ||
    normalized === "idle" ||
    normalized === "resolved"
  ) {
    return normalized;
  }
  return null;
}

function classifyStatusString(value: string): ThreadGroupKey {
  const canonical = parseCanonicalGroup(value);
  if (canonical) return canonical;
  const normalized = value.trim().toLowerCase();
  if (normalized === "asking" || normalized === "needs_you" || normalized === "needs-you") return "waiting";
  if (normalized === "running" || normalized === "active" || normalized === "queued") return "working";
  if (normalized === "parked") return "paused";
  if (
    normalized === "done" ||
    normalized === "completed" ||
    normalized === "canceled" ||
    normalized === "cancelled" ||
    normalized === "stopped" ||
    normalized === "failed" ||
    normalized === "error" ||
    normalized === "archived"
  ) {
    return "resolved";
  }
  return "idle";
}

/** Classifies a thread status string or structured state payload into a canonical {@link ThreadGroupKey}. */
export function classifyThreadGroup(input: ClassifyThreadGroupInput | string | null | undefined): ThreadGroupKey {
  if (input == null) return "idle";
  if (typeof input === "string") return classifyStatusString(input);

  const canonical = parseCanonicalGroup(input.threadGroup);
  if (canonical) return canonical;

  const status = input.status?.trim().toLowerCase() ?? "";
  const live = input.live?.trim().toLowerCase() ?? "";
  const section = input.section?.trim().toLowerCase() ?? "";

  if (
    status === "done" ||
    status === "completed" ||
    status === "canceled" ||
    status === "cancelled" ||
    status === "archived" ||
    status === "resolved" ||
    status === "stopped" ||
    status === "failed" ||
    status === "error" ||
    section === "done" ||
    section === "archived"
  ) {
    return "resolved";
  }

  if (
    status === "waiting" ||
    status === "asking" ||
    status === "needs_you" ||
    status === "needs-you" ||
    live === "waiting" ||
    section === "needs_you" ||
    input.hasDecision === true ||
    (typeof input.needs === "number" && input.needs > 0)
  ) {
    return "waiting";
  }

  if (
    live === "running" ||
    live === "queued" ||
    status === "running" ||
    status === "queued" ||
    status === "active" ||
    section === "running" ||
    input.busy === true
  ) {
    return "working";
  }

  if (status === "paused" || status === "parked" || live === "paused") {
    return "paused";
  }

  if (status === "working") {
    if (input.live === null || (typeof input.live === "string" && input.live.trim() !== "")) {
      return "paused";
    }
    return "working";
  }

  return "idle";
}

/** Returns true when the thread group represents active work or owner input needed. */
export function isThreadActiveGroup(group: ThreadGroupKey): boolean {
  return group === "waiting" || group === "working";
}

/** Comparator ordering thread groups from highest attention (`waiting`) to lowest (`resolved`). */
export function compareThreadGroups(a: ThreadGroupKey, b: ThreadGroupKey): number {
  return THREAD_GROUP_RANK[a] - THREAD_GROUP_RANK[b];
}

/** Formats a reply count as `"1 reply"` or `"<n> replies"` (clamping invalid/negative values to 0). */
export function formatThreadReplyCount(count: number): string {
  const safe = Number.isFinite(count) && count > 0 ? Math.floor(count) : 0;
  return safe === 1 ? "1 reply" : `${safe} replies`;
}

/** Resolves a display status label for a thread group or status payload. */
export function formatThreadStatusLabel(input: ThreadGroupKey | FormatThreadStatusLabelInput): string {
  if (typeof input === "string") return GROUP_LABELS[input];
  const explicit = input.statusLabel?.trim();
  if (explicit) return explicit;
  const group = input.group ?? classifyThreadGroup(input);
  return GROUP_LABELS[group];
}

/** Tallies thread counts by group alongside `activeCount` (`waiting + working`) and `totalCount`. */
export function summarizeThreadCounts(threads: readonly ThreadGroupLike[]): ThreadCountsSummary {
  const summary: ThreadCountsSummary = {
    waiting: 0,
    working: 0,
    paused: 0,
    idle: 0,
    resolved: 0,
    activeCount: 0,
    totalCount: threads.length,
  };
  for (const thread of threads) {
    const group: ThreadGroupKey = typeof thread === "string" ? thread : "group" in thread ? thread.group : classifyThreadGroup(thread);
    summary[group] += 1;
  }
  summary.activeCount = summary.waiting + summary.working;
  return summary;
}
