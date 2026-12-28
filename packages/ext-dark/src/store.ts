import type { DarkConfigView, DarkSummaryResponse } from "@opensecond/api-types";
import type { HostHttpClient } from "@opensecond/client-kernel";
import { createDarkClient } from "./api";

/** Immutable snapshot emitted by [`DarkSummaryStore`]. */
export interface DarkSummarySnapshot {
  readonly summary: DarkSummaryResponse | null;
  readonly loading: boolean;
  readonly error: string | null;
}

/** Framework-neutral external store caching the workspace Dark Room plugin summary. */
export interface DarkSummaryStore {
  subscribe(listener: () => void): () => void;
  getSnapshot(): DarkSummarySnapshot;
  shouldFetch(http: HostHttpClient): boolean;
  refresh(httpOverride?: HostHttpClient, signal?: AbortSignal): Promise<void>;
  setConfig(config: DarkConfigView): void;
  reset(): void;
}

const INITIAL_SNAPSHOT: DarkSummarySnapshot = Object.freeze({
  summary: null,
  loading: false,
  error: null,
});

const FALLBACK_ERROR_MESSAGE = "Failed to load Dark Room status";

/** Creates a deduplicating, generation-guarded store for the Dark Room plugin summary. */
export function createDarkSummaryStore(getHttp?: () => HostHttpClient | undefined): DarkSummaryStore {
  let snapshot: DarkSummarySnapshot = INITIAL_SNAPSHOT;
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

  const getSnapshot = (): DarkSummarySnapshot => snapshot;

  const shouldFetch = (http: HostHttpClient): boolean => lastClient !== http || (!snapshot.summary && !snapshot.loading && !snapshot.error);

  const reset = (): void => {
    generation += 1;
    lastClient = null;
    inFlight = null;
    snapshot = INITIAL_SNAPSHOT;
    emit();
  };

  const setConfig = (config: DarkConfigView): void => {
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

    let request: Promise<DarkSummaryResponse>;
    try {
      request = createDarkClient(http).getSummary(signal);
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
