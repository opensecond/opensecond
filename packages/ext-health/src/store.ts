import type { HealthConfigView, HealthPluginSummaryResponse } from "@opensecond/api-types";
import type { HostHttpClient } from "@opensecond/client-kernel";
import { createHealthClient } from "./api";

/** Immutable snapshot emitted by [`HealthSummaryStore`]. */
export interface HealthSummarySnapshot {
  readonly summary: HealthPluginSummaryResponse | null;
  readonly loading: boolean;
  readonly error: string | null;
}

/** Framework-neutral external store caching the workspace Health plugin summary. */
export interface HealthSummaryStore {
  subscribe(listener: () => void): () => void;
  getSnapshot(): HealthSummarySnapshot;
  shouldFetch(http: HostHttpClient): boolean;
  refresh(httpOverride?: HostHttpClient, signal?: AbortSignal): Promise<void>;
  setConfig(config: HealthConfigView): void;
  reset(): void;
}

const INITIAL_SNAPSHOT: HealthSummarySnapshot = Object.freeze({
  summary: null,
  loading: false,
  error: null,
});

const FALLBACK_ERROR_MESSAGE = "Failed to load Health summary";

/** Creates a deduplicating, generation-guarded store for the Health plugin summary. */
export function createHealthSummaryStore(getHttp?: () => HostHttpClient | undefined): HealthSummaryStore {
  let snapshot: HealthSummarySnapshot = INITIAL_SNAPSHOT;
  let lastClient: HostHttpClient | null = null;
  let inFlight: Promise<void> | null = null;
  let generation = 0;
  const listeners = new Set<() => void>();

  const emit = (): void => {
    for (const listener of [...listeners]) {
      listener();
    }
  };

  const subscribe = (listener: () => void): (() => void) => {
    listeners.add(listener);
    return () => {
      listeners.delete(listener);
    };
  };

  const getSnapshot = (): HealthSummarySnapshot => snapshot;

  const shouldFetch = (http: HostHttpClient): boolean => lastClient !== http || (!snapshot.summary && !snapshot.loading && !snapshot.error);

  const reset = (): void => {
    generation += 1;
    lastClient = null;
    inFlight = null;
    snapshot = INITIAL_SNAPSHOT;
    emit();
  };

  const setConfig = (config: HealthConfigView): void => {
    if (!snapshot.summary) return;
    snapshot = {
      ...snapshot,
      summary: {
        ...snapshot.summary,
        config: { ...config },
      },
    };
    emit();
  };

  const refresh = (httpOverride?: HostHttpClient, signal?: AbortSignal): Promise<void> => {
    const http = httpOverride ?? getHttp?.();
    if (!http) {
      return Promise.resolve();
    }
    if (lastClient !== http) {
      generation += 1;
      lastClient = http;
      inFlight = null;
    }
    if (inFlight) {
      return inFlight;
    }

    generation += 1;
    const requestGen = generation;
    snapshot = { ...snapshot, loading: true, error: null };
    emit();

    let request: Promise<HealthPluginSummaryResponse>;
    try {
      request = createHealthClient(http).getSummary(signal);
    } catch (err: unknown) {
      request = Promise.reject(err instanceof Error ? err : new Error(FALLBACK_ERROR_MESSAGE));
    }

    const pending = request
      .then((data) => {
        if (requestGen !== generation) return;
        snapshot = { summary: data, loading: false, error: null };
        inFlight = null;
        emit();
      })
      .catch((err: unknown) => {
        if (requestGen !== generation) return;
        snapshot = {
          ...snapshot,
          loading: false,
          error: err instanceof Error && err.message.length > 0 ? err.message : FALLBACK_ERROR_MESSAGE,
        };
        inFlight = null;
        emit();
      });

    inFlight = pending;
    return pending;
  };

  return {
    subscribe,
    getSnapshot,
    shouldFetch,
    refresh,
    setConfig,
    reset,
  };
}
