import { useEffect, useRef, useSyncExternalStore } from "react";
import { createHealthSummaryStore, type HealthSummarySnapshot, type HealthSummaryStore } from "@opensecond/ext-health/store";
import type { OpenSecondApiClient } from "@/api/client.ts";
import type { HealthConfigView, PluginLiveEvent } from "@/api/types.ts";
import { getDesktopHostHttpForClient } from "@/plugins/hostHttp.ts";
import { isDesktopKernelBoundToStore } from "@/plugins/kernelRef.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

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

function latestHealthEventKey(events: readonly PluginLiveEvent[]): string {
  for (let i = events.length - 1; i >= 0; i -= 1) {
    const evt = events[i];
    if (evt && evt.pluginId === "health") {
      return `${evt.emittedAt}:${evt.topic}:${i}`;
    }
  }
  return "";
}

const subscribeDesktopHealthSummary = (listener: () => void): (() => void) => desktopHealthSummaryStore.subscribe(listener);
const getDesktopHealthSummarySnapshot = (): HealthSummarySnapshot => desktopHealthSummaryStore.getSnapshot();

/** Shared hook subscribing to the workspace Health plugin summary and refreshing on live SSE events. */
export function useHealthSummary(events: readonly PluginLiveEvent[]): HealthSummarySnapshot {
  const store = useWorkspaceStoreApi();
  const client = useWorkspace((s) => s.getClient());
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const current = useSyncExternalStore(subscribeDesktopHealthSummary, getDesktopHealthSummarySnapshot, getDesktopHealthSummarySnapshot);
  const eventKey = latestHealthEventKey(events);
  const lastEventKeyRef = useRef(eventKey);

  useEffect(() => {
    if (!client || connectionMode === "preview") {
      return;
    }
    const http = getDesktopHostHttpForClient(client);
    if (desktopHealthSummaryStore.shouldFetch(http)) {
      desktopHealthSummaryStore.refresh(http).catch(() => undefined);
    }
  }, [client, connectionMode]);

  useEffect(() => {
    if (eventKey === lastEventKeyRef.current) {
      return;
    }
    lastEventKeyRef.current = eventKey;
    if (!client || connectionMode === "preview" || !eventKey || isDesktopKernelBoundToStore(store)) {
      return;
    }
    desktopHealthSummaryStore.refresh(getDesktopHostHttpForClient(client)).catch(() => undefined);
  }, [client, connectionMode, eventKey, store]);

  return current;
}
