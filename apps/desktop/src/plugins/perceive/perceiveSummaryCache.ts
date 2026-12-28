import { createPerceiveSummaryStore, type PerceiveSummarySnapshot, type PerceiveSummaryStore } from "@opensecond/ext-perceive/store";
import type { OpenSecondApiClient } from "@/api/client.ts";
import type { PerceiveConfigView, PluginLiveEvent } from "@/api/types.ts";
import { getDesktopHostHttpForClient } from "@/plugins/hostHttp.ts";
import { useExtensionSummaryStore } from "@/plugins/useExtensionSummaryStore.ts";

export type { PerceiveSummarySnapshot, PerceiveSummaryStore };

/** Shared singleton backing Perceive settings and `@opensecond/ext-perceive` live refreshes. */
export const desktopPerceiveSummaryStore: PerceiveSummaryStore = createPerceiveSummaryStore();

/** Clears cached Perceive summary state (for test isolation). */
export function resetPerceiveSummaryCache(): void {
  desktopPerceiveSummaryStore.reset();
}

/** Updates cached configuration immediately after a `POST /api/plugins/perceive/config` call. */
export function setPerceiveConfigInCache(config: PerceiveConfigView): void {
  desktopPerceiveSummaryStore.setConfig(config);
}

/** Fetches the latest Perceive summary using `client`, deduplicating concurrent requests. */
export function refreshPerceiveSummary(client: OpenSecondApiClient): Promise<void> {
  return desktopPerceiveSummaryStore.refresh(getDesktopHostHttpForClient(client));
}

/** Shared hook subscribing to the workspace Perceive summary and refreshing on live SSE events. */
export function usePerceiveSummary(events: readonly PluginLiveEvent[]): PerceiveSummarySnapshot {
  return useExtensionSummaryStore("perceive", desktopPerceiveSummaryStore, events);
}
