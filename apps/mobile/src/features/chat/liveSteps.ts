import { LIVE_STEP_KIND, LIVE_STEP_STATUS, type LiveActivityGroup, type LivePlanItem, type LiveStep } from "@/api";

/** How a step or group of the working line is marked: ✓ done, ! failed, pulsing dot while running. */
export type StepMark = "done" | "failed" | "running";

export const stepMark = (step: Pick<LiveStep, "status">): StepMark =>
  step.status === LIVE_STEP_STATUS.done ? "done" : step.status === LIVE_STEP_STATUS.failed ? "failed" : "running";

/** Filters out legacy `thinking` filler rows that duplicate the primary thinking header. */
export function visibleTrailSteps(steps: readonly LiveStep[] | undefined): LiveStep[] {
  return (steps ?? []).filter((step) => step.kind !== LIVE_STEP_KIND.thinking);
}

/** How many real work steps the working line counts once at least one has ended. */
export const trailCount = (steps: readonly LiveStep[]): number | null => {
  const real = visibleTrailSteps(steps);
  return real.some((step) => stepMark(step) !== "running") ? real.length : null;
};

/** "1 step", "3 steps". */
export const stepsWord = (count: number): string => (count === 1 ? "1 step" : `${count} steps`);

/** What a screen reader hears for one step: its label and where it is. */
export const stepSpoken = (step: Pick<LiveStep, "label" | "status">): string => `${step.label}, ${stepMark(step)}`;

/** Chooses a single calm Chronicle Spine heading, never duplicating "Thinking" underneath "Thinking…". */
export function chronicleHeaderLabel(doing: string | null | undefined, thinkingHeading: string | null | undefined): string {
  const rawDoing = doing?.trim() ?? "";
  const rawHeading = thinkingHeading?.trim() ?? "";
  const isGenericThinking = rawDoing === "" || rawDoing === "Thinking…" || rawDoing === "Thinking...";
  if (isGenericThinking && rawHeading !== "") return rawHeading;
  if (rawDoing !== "") return rawDoing;
  if (rawHeading !== "") return rawHeading;
  return "Thinking…";
}

function classifyClientStep(step: LiveStep): string {
  if (step.kind === LIVE_STEP_KIND.subagent) return "subagent";
  if (step.kind === LIVE_STEP_KIND.system) return "system";
  const label = step.label;
  if (step.detail?.files?.some((f) => f.edited) || label.startsWith("Editing ")) return "edit";
  if (step.detail?.command || label.startsWith("Running: ")) return "run";
  if (label.startsWith("Searching the web") || label === "Using the browser") return "web";
  if (label.startsWith("Searching for ") || label.startsWith("Finding ") || label.startsWith("Looking ")) return "search";
  if ((step.detail?.files?.length ?? 0) > 0 || (label.startsWith("Reading ") && !/^Reading T-\d+/.test(label))) return "read";
  return "tool";
}

/** Returns server `groups` when present, else cleanly folds `steps` on the client for backwards compatibility. */
export function resolveActivityGroups(
  groups: readonly LiveActivityGroup[] | undefined,
  steps: readonly LiveStep[] | undefined,
): LiveActivityGroup[] {
  if (groups && groups.length > 0) return [...groups];
  const filtered = visibleTrailSteps(steps);
  if (filtered.length === 0) return [];
  const foldable = new Set(["read", "search", "edit", "web"]);
  const out: LiveActivityGroup[] = [];
  let batch: LiveStep[] = [];
  let batchKind = "";

  const flush = () => {
    if (batch.length === 0) return;
    const first = batch[0]!;
    const hasRun = batch.some((s) => stepMark(s) === "running");
    const hasFail = batch.some((s) => stepMark(s) === "failed");
    const status = hasRun ? "running" : hasFail ? "failed" : "done";
    const summary =
      batch.length === 1
        ? first.label
        : batchKind === "read"
          ? `${hasRun ? "Reading" : "Read"} ${batch.length} files`
          : batchKind === "edit"
            ? `${hasRun ? "Editing" : "Edited"} ${batch.length} files`
            : batchKind === "search"
              ? `${hasRun ? "Searching code" : "Searched code"} (${batch.length} queries)`
              : `${hasRun ? "Browsing" : "Checked"} ${batch.length} web sources`;
    out.push({
      id: `grp-${batchKind}-${first.id}`,
      kind: batchKind,
      summary,
      status,
      count: batch.length,
      stepIds: batch.map((s) => s.id),
      files: batch.flatMap((s) => s.detail?.files ?? []),
    });
    batch = [];
    batchKind = "";
  };

  for (const step of filtered) {
    const kind = classifyClientStep(step);
    if (foldable.has(kind) && kind === batchKind) {
      batch.push(step);
    } else {
      flush();
      if (foldable.has(kind)) {
        batchKind = kind;
        batch = [step];
      } else {
        batchKind = kind;
        batch = [step];
        flush();
      }
    }
  }
  flush();
  return out;
}

export interface PlanDockSummary {
  done: number;
  total: number;
  activeLabel: string;
  allDone: boolean;
}

/** Summarizes `LivePlanItem[]` into counts and the active item title for the bottom-docked plan bar. */
export function summarizePlanDock(items: readonly LivePlanItem[] | undefined): PlanDockSummary | null {
  if (!items || items.length === 0) return null;
  const total = items.length;
  const done = items.filter((i) => i.status === "done" || i.status === "skipped").length;
  const active = items.find((i) => i.status === "in_progress");
  const nextPending = items.find((i) => i.status === "pending");
  const allDone = done === total && !active;
  const activeLabel = allDone
    ? `All ${total} steps complete`
    : (active?.activeLabel ?? active?.title ?? nextPending?.title ?? items[0]!.title);
  return { done, total, activeLabel, allDone };
}

/** The plan card's heading: "Plan · 4 of 5 steps", or "Plan · all 5 steps done" once every step is. */
export function planHeading(summary: Pick<PlanDockSummary, "done" | "total" | "allDone">): string {
  if (summary.allDone) return `Plan · all ${summary.total} ${summary.total === 1 ? "step" : "steps"} done`;
  return `Plan · ${summary.done} of ${summary.total} ${summary.total === 1 ? "step" : "steps"}`;
}

/** The plain word at a step's right, where there is one to say: it stopped, or it was skipped. */
export function planRowMeta(item: Pick<LivePlanItem, "status">): string | null {
  if (item.status === "failed") return "Stopped";
  if (item.status === "skipped") return "Skipped";
  return null;
}

/** The glyph a tool line leads with, by what its group did. */
export function groupGlyph(
  kind: string,
): "document-outline" | "search-outline" | "terminal-outline" | "globe-outline" | "people-outline" | "construct-outline" {
  if (kind === "read" || kind === "edit") return "document-outline";
  if (kind === "search") return "search-outline";
  if (kind === "run") return "terminal-outline";
  if (kind === "web") return "globe-outline";
  if (kind === "subagent") return "people-outline";
  return "construct-outline";
}

/**
 * The short word at a tool line's right: "Running…" while it runs, "Failed" when it failed, then what it did when it is
 * known: the lines an edit added and took out ("+64 −12"), or how a command ended ("exit 0" in green, another code in
 * red). Nothing when there is nothing to say.
 */
export function groupMeta(
  group: Pick<LiveActivityGroup, "status">,
  steps: readonly Pick<LiveStep, "detail">[],
): { text: string; tone: "faint" | "ok" | "danger" } | null {
  const mark = stepMark(group);
  if (mark === "running") return { text: "Running…", tone: "faint" };
  if (mark === "failed") return { text: "Failed", tone: "danger" };
  let added = 0;
  let removed = 0;
  let edited = false;
  let exit: number | null = null;
  for (const step of steps) {
    for (const f of step.detail?.files ?? []) {
      if (!f.edited) continue;
      edited = true;
      added += f.added ?? 0;
      removed += f.removed ?? 0;
    }
    if (typeof step.detail?.exit === "number") exit = step.detail.exit;
  }
  if (edited && (added > 0 || removed > 0)) return { text: `+${added} \u2212${removed}`, tone: "faint" };
  if (exit !== null) return { text: `exit ${exit}`, tone: exit === 0 ? "ok" : "danger" };
  return null;
}
