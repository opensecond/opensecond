import { createMemorySummaryStore, type MemorySummarySnapshot, type MemorySummaryStore } from "@opensecond/ext-memory/store";
import type { OpenSecondApiClient } from "@/api/client.ts";
import type { MemoryConfigView, PluginLiveEvent } from "@/api/types.ts";
import { getDesktopHostHttpForClient } from "@/plugins/hostHttp.ts";
import { useExtensionSummaryStore } from "@/plugins/useExtensionSummaryStore.ts";

export type { MemorySummarySnapshot, MemorySummaryStore };

/** Shared singleton backing Memory sidebar, settings, and `@opensecond/ext-memory` live refreshes. */
export const desktopMemorySummaryStore: MemorySummaryStore = createMemorySummaryStore();

/** Clears cached Memory summary state (for test isolation). */
export function resetMemorySummaryCache(): void {
  desktopMemorySummaryStore.reset();
}

/** Updates cached configuration immediately after a `POST /api/plugins/memory/config` call. */
export function setMemoryConfigInCache(config: MemoryConfigView): void {
  desktopMemorySummaryStore.setConfig(config);
}

/** Fetches the latest Memory summary using `client`, deduplicating concurrent requests. */
export function refreshMemorySummary(client: OpenSecondApiClient): Promise<void> {
  return desktopMemorySummaryStore.refresh(getDesktopHostHttpForClient(client));
}

/** Shared hook subscribing to the workspace Memory summary and refreshing on live SSE events. */
export function useMemorySummary(events: readonly PluginLiveEvent[]): MemorySummarySnapshot {
  return useExtensionSummaryStore("memory", desktopMemorySummaryStore, events);
}
