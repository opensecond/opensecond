import type { WakeConfigView, WakeSummaryResponse, WakeWindowQuery } from "@opensecond/api-types";
import type { HostHttpClient } from "@opensecond/client-kernel";
import { createWakeClient } from "./api";

/** Default range query passed when refreshing the Wake summary store. */
export const DEFAULT_WAKE_SUMMARY_QUERY: Readonly<WakeWindowQuery> = Object.freeze({ days: 7 });

/** Immutable snapshot emitted by [`WakeSummaryStore`]. */
export interface WakeSummarySnapshot {
  readonly summary: WakeSummaryResponse | null;
  readonly loading: boolean;
  readonly error: string | null;
}

/** Framework-neutral external store caching the workspace Wake plugin summary. */
export interface WakeSummaryStore {
  subscribe(listener: () => void): () => void;
  getSnapshot(): WakeSummarySnapshot;
  shouldFetch(http: HostHttpClient, queryOverride?: WakeWindowQuery): boolean;
  refresh(httpOverride?: HostHttpClient, signal?: AbortSignal, queryOverride?: WakeWindowQuery): Promise<void>;
  setConfig(config: WakeConfigView): void;
  reset(): void;
}

const INITIAL_SNAPSHOT: WakeSummarySnapshot = Object.freeze({
  summary: null,
  loading: false,
  error: null,
});

const FALLBACK_ERROR_MESSAGE = "Failed to load Wake summary";

function toQueryKey(query: WakeWindowQuery): string {
  return `${query.days ?? ""}:${query.limit ?? ""}`;
}

function cloneQuery(query: WakeWindowQuery): WakeWindowQuery {
  return {
    ...(query.days !== undefined ? { days: query.days } : {}),
    ...(query.limit !== undefined ? { limit: query.limit } : {}),
  };
}

/** Creates a deduplicating, generation-guarded store for the Wake plugin summary. */
export function createWakeSummaryStore(
  getHttp?: () => HostHttpClient | undefined,
  defaultQuery: WakeWindowQuery = DEFAULT_WAKE_SUMMARY_QUERY,
): WakeSummaryStore {
  const baseQuery = cloneQuery(defaultQuery);
  let snapshot: WakeSummarySnapshot = INITIAL_SNAPSHOT;
  let lastClient: HostHttpClient | null = null;
  let lastQueryKey: string | null = null;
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

  const getSnapshot = (): WakeSummarySnapshot => snapshot;

  const resolveQuery = (queryOverride?: WakeWindowQuery): WakeWindowQuery => (queryOverride ? cloneQuery(queryOverride) : baseQuery);

  const shouldFetch = (http: HostHttpClient, queryOverride?: WakeWindowQuery): boolean => {
    const queryKey = toQueryKey(resolveQuery(queryOverride));
    return lastClient !== http || lastQueryKey !== queryKey || (!snapshot.summary && !snapshot.loading && !snapshot.error);
  };

  const reset = (): void => {
    generation += 1;
    lastClient = null;
    lastQueryKey = null;
    inFlight = null;
    snapshot = INITIAL_SNAPSHOT;
    emit();
  };

  const setConfig = (config: WakeConfigView): void => {
    if (!snapshot.summary) return;
    snapshot = {
      ...snapshot,
      summary: {
        ...snapshot.summary,
        config: {
          ...config,
          alwaysWakeKinds: [...config.alwaysWakeKinds],
        },
      },
    };
    emit();
  };

  const refresh = (httpOverride?: HostHttpClient, signal?: AbortSignal, queryOverride?: WakeWindowQuery): Promise<void> => {
    const http = httpOverride ?? getHttp?.();
    if (!http) {
      return Promise.resolve();
    }
    const effectiveQuery = resolveQuery(queryOverride);
    const queryKey = toQueryKey(effectiveQuery);
    if (lastClient !== http || lastQueryKey !== queryKey) {
      generation += 1;
      lastClient = http;
      lastQueryKey = queryKey;
      inFlight = null;
    }
    if (inFlight) {
      return inFlight;
    }

    generation += 1;
    const requestGen = generation;
    snapshot = { ...snapshot, loading: true, error: null };
    emit();

    let request: Promise<WakeSummaryResponse>;
    try {
      request = createWakeClient(http).getSummary(effectiveQuery, signal);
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
