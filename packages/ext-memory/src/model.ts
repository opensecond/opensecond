import type {
  MemoryCueView,
  MemoryFactsStatsView,
  MemoryLearningStatsView,
  MemoryMnemonicSummaryView,
  MemoryRetentionItemView,
  MemorySummaryResponse,
} from "@opensecond/api-types";

/** Platform-neutral semantic tone for Memory grounding, revision, and retention statuses. */
export type MemoryStatusTone = "success" | "warn" | "danger" | "neutral";

const GROUNDING_STATUS_LABELS: Readonly<Record<string, string>> = {
  grounded: "Grounded",
  low_trust: "Low trust",
  ungrounded: "Ungrounded",
  held: "Held",
  superseded: "Superseded",
  contested: "Contested",
};

/** Formats confirmed vs. total facts, matching Desktop's Memory settings KPI. */
export function formatMemoryFactsKpi(facts: Pick<MemoryFactsStatsView, "confirmed" | "total">): string {
  return `${facts.confirmed} / ${facts.total}`;
}

/** Formats lesson and active trial rule counts, matching Desktop's Memory settings KPI. */
export function formatMemoryLearningKpi(learning: Pick<MemoryLearningStatsView, "lessons" | "activeTrials">): string {
  return `${learning.lessons} + ${learning.activeTrials}`;
}

/** Formats active cue count and served frame count, matching Desktop's Memory settings KPI. */
export function formatMemoryActiveCuesKpi(summary: Pick<MemorySummaryResponse, "cuesCount" | "contextFramesServed">): string {
  return `${summary.cuesCount} (${summary.contextFramesServed} served)`;
}

/** Filters memory cues visible in the active Space, matching Desktop's Memory sidebar section. */
export function filterVisibleMemoryCues(cues: readonly MemoryCueView[], activeSpaceId?: number | null): MemoryCueView[] {
  return cues.filter((cue) => cue.includeInContext && (cue.spaceId == null || cue.spaceId === activeSpaceId || Boolean(cue.shared)));
}

/** Formats a memory cue subtitle from its linked fact or room scope. */
export function formatMemoryCueSubtitle(cue: Pick<MemoryCueView, "factId" | "roomId">): string {
  if (cue.factId) return `fact: ${cue.factId}`;
  if (cue.roomId) return `room #${cue.roomId}`;
  return "all rooms";
}

/** Formats the open conflicts badge label with singular/plural grammar. */
export function formatMemoryOpenConflictsLabel(openConflicts: number): string {
  return `${openConflicts} open conflict${openConflicts === 1 ? "" : "s"}`;
}

/** Formats the FSRS-5 due and fading alert badge label. */
export function formatMemoryRetentionAlertLabel(mnemonic: Pick<MemoryMnemonicSummaryView, "dueItems" | "belowThresholdItems">): string {
  return `${mnemonic.dueItems} due · ${mnemonic.belowThresholdItems} fading`;
}

/** Returns `true` when the Memory summary contains open conflicts, due/fading items, or superseded facts. */
export function hasMemoryCognitionAlerts(
  summary: Pick<MemorySummaryResponse, "cognition" | "mnemonic" | "facts"> | null | undefined,
): boolean {
  if (!summary) return false;
  return (
    (summary.cognition?.openConflicts ?? 0) > 0 ||
    (summary.mnemonic?.dueItems ?? 0) > 0 ||
    (summary.mnemonic?.belowThresholdItems ?? 0) > 0 ||
    (summary.facts.superseded ?? 0) > 0
  );
}

/** Formats the Memory sidebar empty/loading line. */
export function formatMemorySidebarEmptyLabel(summary: Pick<MemorySummaryResponse, "facts"> | null | undefined): string {
  if (!summary) return "Checking memory…";
  if (summary.facts.confirmed > 0) {
    return `${summary.facts.confirmed} remembered facts · no pinned cues`;
  }
  return "No pinned memory cues yet.";
}

/** Maps a grounding, revision, or retention status string onto a semantic tone. */
export function getMemoryStatusTone(status: string): MemoryStatusTone {
  if (status === "grounded" || status === "solid" || status === "conflict_resolved" || status === "reinforced") return "success";
  if (status === "low_trust" || status === "fading" || status === "due" || status === "contested" || status === "superseded") return "warn";
  if (status === "ungrounded" || status === "rejected_by_entrenchment") return "danger";
  return "neutral";
}

/** Formats a 0..1 ratio as a rounded percentage string, or `"—"` when unavailable. */
export function formatMemoryPercent(value: number | null | undefined): string {
  return typeof value === "number" && Number.isFinite(value) ? `${Math.round(value * 100)}%` : "—";
}

/** Formats a grounding status identifier into a human-readable label. */
export function formatMemoryGroundingStatusLabel(status: string): string {
  const known = GROUNDING_STATUS_LABELS[status];
  if (known) return known;
  const fallback = status.replaceAll("_", " ").trim();
  return fallback.length > 0 ? fallback : "Unknown";
}

/** Formats retrievability, priority floor, stability, and difficulty metrics for an FSRS-5 retention item. */
export function formatMemoryRetentionMetricsLabel(
  item: Pick<MemoryRetentionItemView, "retrievability" | "priorityFloor" | "stabilityDays" | "difficulty">,
): string {
  const parts = [`R ${formatMemoryPercent(item.retrievability)} / floor ${formatMemoryPercent(item.priorityFloor)}`];
  if (item.stabilityDays != null) {
    parts.push(`S ${item.stabilityDays.toFixed(1)}d`);
  }
  if (item.difficulty != null) {
    parts.push(`D ${item.difficulty.toFixed(1)}`);
  }
  return parts.join(" · ");
}

/** Formats review count, lapses, and optional overdue duration for an FSRS-5 retention item. */
export function formatMemoryRetentionReviewSummary(item: Pick<MemoryRetentionItemView, "reviewCount" | "lapses" | "overdueDays">): string {
  const base = `${item.reviewCount} rev · ${item.lapses} lapses`;
  return item.overdueDays > 0 ? `${base} · ${item.overdueDays.toFixed(1)}d overdue` : base;
}
