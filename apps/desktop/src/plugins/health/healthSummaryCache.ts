import { createHealthSummaryStore, type HealthSummarySnapshot, type HealthSummaryStore } from "@opensecond/ext-health/store";
import type { OpenSecondApiClient } from "@/api/client.ts";
import type { HealthConfigView, PluginLiveEvent } from "@/api/types.ts";
import { getDesktopHostHttpForClient } from "@/plugins/hostHttp.ts";
import { useExtensionSummaryStore } from "@/plugins/useExtensionSummaryStore.ts";

export type { HealthSummarySnapshot, HealthSummaryStore };

/** Shared singleton backing Health sidebar, settings, and `@opensecond/ext-health` live refreshes. */
export const desktopHealthSummaryStore: HealthSummaryStore = createHealthSummaryStore();

/** Clears cached Health summary state (for test isolation). */
export function resetHealthSummaryCache(): void {
  desktopHealthSummaryStore.reset();
}

/** Updates cached configuration immediately after a `POST /api/plugins/health/config` call. */
export function setHealthConfigInCache(config: HealthConfigView): void {
  desktopHealthSummaryStore.setConfig(config);
}

/** Fetches the latest Health plugin summary using `client`, deduplicating concurrent requests. */
export function refreshHealthSummary(client: OpenSecondApiClient): Promise<void> {
  return desktopHealthSummaryStore.refresh(getDesktopHostHttpForClient(client));
}

/** Shared hook subscribing to the workspace Health plugin summary and refreshing on live SSE events. */
export function useHealthSummary(events: readonly PluginLiveEvent[]): HealthSummarySnapshot {
  return useExtensionSummaryStore("health", desktopHealthSummaryStore, events);
}
