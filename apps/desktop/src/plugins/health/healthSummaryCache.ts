import { createHealthSummaryStore, type HealthSummarySnapshot, type HealthSummaryStore } from "@opensecond/ext-health/store";
import type { PluginLiveEvent } from "@/api/types.ts";
import { useExtensionSummaryStore } from "@/plugins/useExtensionSummaryStore.ts";

export type { HealthSummarySnapshot, HealthSummaryStore };

/** Shared singleton backing Health sidebar, settings, and `@opensecond/ext-health` live refreshes. */
export const desktopHealthSummaryStore: HealthSummaryStore = createHealthSummaryStore();

/** Clears cached Health summary state (for test isolation). */
export function resetHealthSummaryCache(): void {
  desktopHealthSummaryStore.reset();
}

/** Shared hook subscribing to the workspace Health plugin summary and refreshing on live SSE events. */
export function useHealthSummary(events: readonly PluginLiveEvent[]): HealthSummarySnapshot {
  return useExtensionSummaryStore("health", desktopHealthSummaryStore, events);
}
