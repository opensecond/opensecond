import { createBriefingsSummaryStore, type BriefingsSummarySnapshot, type BriefingsSummaryStore } from "@opensecond/ext-briefings/store";
import type { OpenSecondApiClient } from "@/api/client.ts";
import type { BriefingsConfigView, PluginLiveEvent } from "@/api/types.ts";
import { getDesktopHostHttpForClient } from "@/plugins/hostHttp.ts";
import { useExtensionSummaryStore } from "@/plugins/useExtensionSummaryStore.ts";

export type { BriefingsSummarySnapshot, BriefingsSummaryStore };

/** Shared singleton backing Briefings sidebar, settings, and `@opensecond/ext-briefings` live refreshes. */
export const desktopBriefingsSummaryStore: BriefingsSummaryStore = createBriefingsSummaryStore();

/** Clears cached Briefings summary state (for test isolation). */
export function resetBriefingsSummaryCache(): void {
  desktopBriefingsSummaryStore.reset();
}

/** Updates cached configuration immediately after a `POST /api/plugins/briefings/config` call. */
export function setBriefingsConfigInCache(config: BriefingsConfigView): void {
  desktopBriefingsSummaryStore.setConfig(config);
}

/** Fetches the latest Briefings summary using `client`, deduplicating concurrent requests. */
export function refreshBriefingsSummary(client: OpenSecondApiClient): Promise<void> {
  return desktopBriefingsSummaryStore.refresh(getDesktopHostHttpForClient(client));
}

/** Shared hook subscribing to the workspace Briefings summary and refreshing on live SSE events. */
export function useBriefingsSummary(events: readonly PluginLiveEvent[]): BriefingsSummarySnapshot {
  return useExtensionSummaryStore("briefings", desktopBriefingsSummaryStore, events);
}
