import { createBriefingsSummaryStore, type BriefingsSummarySnapshot, type BriefingsSummaryStore } from "@opensecond/ext-briefings/store";
import type { PluginLiveEvent } from "@/api/types.ts";
import { useExtensionSummaryStore } from "@/plugins/useExtensionSummaryStore.ts";

export type { BriefingsSummarySnapshot, BriefingsSummaryStore };

/** Shared singleton backing Briefings sidebar, settings, and `@opensecond/ext-briefings` live refreshes. */
export const desktopBriefingsSummaryStore: BriefingsSummaryStore = createBriefingsSummaryStore();

/** Clears cached Briefings summary state (for test isolation). */
export function resetBriefingsSummaryCache(): void {
  desktopBriefingsSummaryStore.reset();
}

/** Shared hook subscribing to the workspace Briefings summary and refreshing on live SSE events. */
export function useBriefingsSummary(events: readonly PluginLiveEvent[]): BriefingsSummarySnapshot {
  return useExtensionSummaryStore("briefings", desktopBriefingsSummaryStore, events);
}
