import type { BriefingsConfigView, BriefingsPrepView, BriefingsSummaryResponse } from "@opensecond/api-types";

const DIGEST_KIND_LABELS: Readonly<Record<string, string>> = {
  morning_brief: "Morning brief",
  evening_wrap: "Evening wrap",
  nightly_preview: "Nightly preview",
  meeting_prep_preview: "Meeting prep preview",
  weekly_digest: "Weekly digest",
  report_digest: "Report digest",
};

/** Sums pending trial rules, untriaged candidates, and pending facts shown on the Briefings card. */
export function countBriefingsPendingReviews(
  summary: Pick<BriefingsSummaryResponse, "pendingTrialsCount" | "untriagedCandidatesCount" | "pendingFactsCount">,
): number {
  return summary.pendingTrialsCount + summary.untriagedCandidatesCount + summary.pendingFactsCount;
}

/** Formats active vs. total meeting preps, matching Desktop's Briefings settings KPI. */
export function formatBriefingsActivePrepsLabel(summary: Pick<BriefingsSummaryResponse, "activePrepsCount" | "totalPrepsCount">): string {
  return `${summary.activePrepsCount} / ${summary.totalPrepsCount}`;
}

/** Formats the last nightly review badge label when present, or `null` otherwise. */
export function formatBriefingsLastNightlyLabel(config: Pick<BriefingsConfigView, "lastNightlyRunDay">): string | null {
  const trimmed = config.lastNightlyRunDay?.trim();
  if (!trimmed) return null;
  return `Last nightly: ${trimmed}`;
}

/** Formats a digest kind identifier into a human-readable label. */
export function formatBriefingsDigestKindLabel(kind: string): string {
  const known = DIGEST_KIND_LABELS[kind];
  if (known) return known;
  const fallback = kind.replaceAll("_", " ").trim();
  return fallback.length > 0 ? fallback : "Digest";
}

/** Formats a meeting prep subtitle from its local time and optional location, matching Desktop's sidebar row. */
export function formatBriefingsPrepSubtitle(prep: Pick<BriefingsPrepView, "localTime" | "location">): string {
  const location = prep.location?.trim();
  return location ? `${prep.localTime} · ${location}` : prep.localTime;
}

/** Formats the Briefings sidebar status line for loading, empty, and active states. */
export function formatBriefingsSidebarStatusLabel(summary: Pick<BriefingsSummaryResponse, "activePrepsCount"> | null | undefined): string {
  if (!summary) {
    return "Checking briefings…";
  }
  const count = summary.activePrepsCount;
  if (count <= 0) {
    return "No upcoming meeting briefs scheduled yet.";
  }
  return `${count} active meeting brief${count === 1 ? "" : "s"}`;
}

/** Returns `true` when at least one active meeting prep is present in the summary. */
export function hasActiveBriefingsPreps(summary: Pick<BriefingsSummaryResponse, "activePreps"> | null | undefined): boolean {
  return (summary?.activePreps.length ?? 0) > 0;
}
