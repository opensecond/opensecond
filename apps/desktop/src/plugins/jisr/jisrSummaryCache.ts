import { createJisrStatusStore, type JisrStatusSnapshot, type JisrStatusStore } from "@opensecond/ext-connectors/store";
import type { OpenSecondApiClient } from "@/api/client.ts";
import type { JisrConfigView, PluginLiveEvent } from "@/api/types.ts";
import { getDesktopHostHttpForClient } from "@/plugins/hostHttp.ts";
import { useExtensionSummaryStore } from "@/plugins/useExtensionSummaryStore.ts";

export type { JisrStatusSnapshot, JisrStatusStore };

/** Shared singleton backing Jisr settings and `@opensecond/ext-connectors` live refreshes. */
export const desktopJisrStatusStore: JisrStatusStore = createJisrStatusStore();

/** Clears cached Jisr status state (for test isolation). */
export function resetJisrSummaryCache(): void {
  desktopJisrStatusStore.reset();
}

/** Updates cached configuration immediately after a `POST /api/plugins/jisr/config` call. */
export function setJisrConfigInCache(config: JisrConfigView): void {
  desktopJisrStatusStore.setConfig(config);
}

/** Fetches the latest Jisr status using `client`, deduplicating concurrent requests. */
export function refreshJisrStatus(client: OpenSecondApiClient): Promise<void> {
  return desktopJisrStatusStore.refresh(getDesktopHostHttpForClient(client));
}

/** Shared hook subscribing to the workspace Jisr status and refreshing on live SSE events. */
export function useJisrStatus(events: readonly PluginLiveEvent[]): JisrStatusSnapshot {
  return useExtensionSummaryStore("jisr", desktopJisrStatusStore, events);
}
