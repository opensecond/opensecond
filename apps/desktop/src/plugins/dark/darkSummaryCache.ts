import { createDarkSummaryStore, type DarkSummarySnapshot, type DarkSummaryStore } from "@opensecond/ext-dark/store";
import type { OpenSecondApiClient } from "@/api/client.ts";
import type { DarkConfigView, PluginLiveEvent } from "@/api/types.ts";
import { getDesktopHostHttpForClient } from "@/plugins/hostHttp.ts";
import { useExtensionSummaryStore } from "@/plugins/useExtensionSummaryStore.ts";

export type { DarkSummarySnapshot, DarkSummaryStore };

/** Shared singleton backing Dark Room policy status and `@opensecond/ext-dark` live refreshes. */
export const desktopDarkSummaryStore: DarkSummaryStore = createDarkSummaryStore();

/** Clears cached Dark Room summary state (for test isolation). */
export function resetDarkSummaryCache(): void {
  desktopDarkSummaryStore.reset();
}

/** Updates cached configuration immediately after a `POST /api/plugins/dark/config` call. */
export function setDarkConfigInCache(config: DarkConfigView): void {
  desktopDarkSummaryStore.setConfig(config);
}

/** Fetches the latest non-sensitive Dark Room summary using `client`. */
export function refreshDarkSummary(client: OpenSecondApiClient): Promise<void> {
  return desktopDarkSummaryStore.refresh(getDesktopHostHttpForClient(client));
}

/** Shared hook subscribing to Dark Room non-sensitive status and refreshing on live SSE events. */
export function useDarkSummary(events: readonly PluginLiveEvent[]): DarkSummarySnapshot {
  return useExtensionSummaryStore("dark", desktopDarkSummaryStore, events);
}
