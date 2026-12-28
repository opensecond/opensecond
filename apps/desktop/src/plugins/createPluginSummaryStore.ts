import { useEffect, useSyncExternalStore } from "react";
import type { OpenSecondApiClient } from "@/api/client.ts";
import type { PluginLiveEvent } from "@/api/types.ts";
import { useWorkspace } from "@/state/WorkspaceContext.tsx";

export interface PluginSummarySnapshot<TSummary> {
  summary: TSummary | null;
  loading: boolean;
  error: string | null;
}

export interface PluginSummaryStore<TSummary, TConfig> {
  readonly pluginId: string;
  subscribe: (listener: () => void) => () => void;
  getSnapshot: () => PluginSummarySnapshot<TSummary>;
  reset: () => void;
  setConfig: (config: TConfig) => void;
  shouldFetch: (client: OpenSecondApiClient) => boolean;
  refresh: (client: OpenSecondApiClient) => Promise<void>;
}

/** Creates an external summary cache store for a plugin slot (no hooks inside). */
export function createPluginSummaryStore<TSummary, TConfig>(options: {
  pluginId: string;
  fallbackError: string;
  fetchSummary: (client: OpenSecondApiClient) => Promise<TSummary>;
  applyConfig: (summary: TSummary, config: TConfig) => TSummary;
}): PluginSummaryStore<TSummary, TConfig> {
  let snapshot: PluginSummarySnapshot<TSummary> = { summary: null, loading: false, error: null };
  let lastClient: OpenSecondApiClient | null = null;
  let inFlight: Promise<void> | null = null;
  const listeners = new Set<() => void>();
  const emit = () => {
    for (const listener of listeners) listener();
  };

  return {
    pluginId: options.pluginId,
    subscribe: (listener) => {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
    getSnapshot: () => snapshot,
    reset: () => {
      snapshot = { summary: null, loading: false, error: null };
      lastClient = null;
      inFlight = null;
      emit();
    },
    setConfig: (config) => {
      if (!snapshot.summary) return;
      snapshot = { ...snapshot, summary: options.applyConfig(snapshot.summary, config) };
      emit();
    },
    shouldFetch: (client) => lastClient !== client || (!snapshot.summary && !snapshot.loading && !snapshot.error),
    refresh: (client) => {
      if (lastClient !== client) {
        lastClient = client;
        inFlight = null;
      }
      if (inFlight) return inFlight;
      snapshot = { ...snapshot, loading: true, error: null };
      emit();
      inFlight = options
        .fetchSummary(client)
        .then((data) => {
          if (lastClient === client) snapshot = { summary: data, loading: false, error: null };
        })
        .catch((err: unknown) => {
          if (lastClient === client) {
            snapshot = { ...snapshot, loading: false, error: err instanceof Error ? err.message : options.fallbackError };
          }
        })
        .finally(() => {
          inFlight = null;
          emit();
        });
      return inFlight;
    },
  };
}

function latestPluginEventKey(pluginId: string, events: readonly PluginLiveEvent[]): string {
  for (let i = events.length - 1; i >= 0; i -= 1) {
    const evt = events[i];
    if (evt?.pluginId === pluginId) return `${evt.emittedAt}:${evt.topic}:${i}`;
  }
  return "";
}

/** Shared React hook subscribing to a plugin summary store and refreshing on live SSE events. */
export function usePluginSummary<TSummary, TConfig>(
  store: PluginSummaryStore<TSummary, TConfig>,
  events: readonly PluginLiveEvent[],
): PluginSummarySnapshot<TSummary> {
  const client = useWorkspace((s) => s.getClient());
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const current = useSyncExternalStore(store.subscribe, store.getSnapshot, store.getSnapshot);
  const eventKey = latestPluginEventKey(store.pluginId, events);

  useEffect(() => {
    if (!client || connectionMode === "preview") return;
    if (store.shouldFetch(client) || eventKey) {
      store.refresh(client).catch(() => undefined);
    }
  }, [store, client, connectionMode, eventKey]);

  return current;
}

/** Maps plugin health status strings to design-system badge tones. */
export function pluginHealthTone(status: string): "success" | "warn" | "danger" | "neutral" {
  return status === "healthy"
    ? "success"
    : status === "degraded"
      ? "warn"
      : status === "failed" || status === "circuit_open"
        ? "danger"
        : "neutral";
}
