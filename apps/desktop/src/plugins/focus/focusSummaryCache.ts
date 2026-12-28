import { createFocusSummaryStore, type FocusSummarySnapshot, type FocusSummaryStore } from "@opensecond/ext-focus/desktop";
import type { OpenSecondApiClient } from "@/api/client.ts";
import { getDesktopHostHttpForClient } from "@/plugins/hostHttp.ts";

export type { FocusSummarySnapshot, FocusSummaryStore };

/** Shared singleton backing Focus settings, task badges, and Spotlight commands. */
export const desktopFocusSummaryStore: FocusSummaryStore = createFocusSummaryStore();

/** Clears cached Focus summary state (for test isolation). */
export function resetFocusSummaryCache(): void {
  desktopFocusSummaryStore.reset?.();
}

/** Fetches the latest Focus summary using `client`, deduplicating concurrent requests. */
export function refreshFocusSummary(client: OpenSecondApiClient): Promise<void> {
  return desktopFocusSummaryStore.refresh(getDesktopHostHttpForClient(client));
}
