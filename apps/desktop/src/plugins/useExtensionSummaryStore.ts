import { useCallback, useEffect, useRef, useSyncExternalStore } from "react";
import type { HostHttpClient } from "@opensecond/client-kernel/host";
import type { PluginLiveEvent } from "@/api/types.ts";
import { getDesktopHostHttpForClient } from "@/plugins/hostHttp.ts";
import { isDesktopKernelBoundToStore } from "@/plugins/kernelRef.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";

export interface ExtensionSummaryStorePort<TSnapshot> {
  subscribe(listener: () => void): () => void;
  getSnapshot(): TSnapshot;
  shouldFetch(http: HostHttpClient): boolean;
  refresh(httpOverride?: HostHttpClient): Promise<void>;
}

function latestPluginEventKey(pluginId: string, events: readonly PluginLiveEvent[]): string {
  for (let i = events.length - 1; i >= 0; i -= 1) {
    const evt = events[i];
    if (evt && evt.pluginId === pluginId) {
      return `${evt.emittedAt}:${evt.topic}:${i}`;
    }
  }
  return "";
}

/** Subscribes to a framework-neutral `@opensecond/ext-*` summary store and refreshes on live SSE events when unbound. */
export function useExtensionSummaryStore<TSnapshot>(
  pluginId: string,
  extStore: ExtensionSummaryStorePort<TSnapshot>,
  events: readonly PluginLiveEvent[],
): TSnapshot {
  const store = useWorkspaceStoreApi();
  const client = useWorkspace((s) => s.getClient());
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const subscribe = useCallback((listener: () => void): (() => void) => extStore.subscribe(listener), [extStore]);
  const getSnapshot = useCallback((): TSnapshot => extStore.getSnapshot(), [extStore]);
  const current = useSyncExternalStore(subscribe, getSnapshot, getSnapshot);
  const eventKey = latestPluginEventKey(pluginId, events);
  const lastEventKeyRef = useRef(eventKey);

  useEffect(() => {
    if (!client || connectionMode === "preview") {
      return;
    }
    const http = getDesktopHostHttpForClient(client);
    if (extStore.shouldFetch(http)) {
      extStore.refresh(http).catch(() => undefined);
    }
  }, [extStore, client, connectionMode]);

  useEffect(() => {
    if (eventKey === lastEventKeyRef.current) {
      return;
    }
    lastEventKeyRef.current = eventKey;
    if (!client || connectionMode === "preview" || !eventKey || isDesktopKernelBoundToStore(store)) {
      return;
    }
    extStore.refresh(getDesktopHostHttpForClient(client)).catch(() => undefined);
  }, [extStore, client, connectionMode, eventKey, store]);

  return current;
}
