import type { OpsConfigResponse } from "@opensecond/api-types";
import type { HostHttpClient } from "@opensecond/client-kernel";
import { createOpsExtensionClient } from "./api";

/** Immutable snapshot emitted by [`OpsConfigStore`]. */
export interface OpsConfigSnapshot {
  readonly config: OpsConfigResponse | null;
  readonly loading: boolean;
  readonly error: string | null;
}

/** Framework-neutral external store caching the workspace Ops plugin configuration. */
export interface OpsConfigStore {
  subscribe(listener: () => void): () => void;
  getSnapshot(): OpsConfigSnapshot;
  shouldFetch(http: HostHttpClient): boolean;
  refresh(httpOverride?: HostHttpClient, signal?: AbortSignal): Promise<void>;
  setConfig(config: OpsConfigResponse): void;
  reset(): void;
}

const INITIAL_SNAPSHOT: OpsConfigSnapshot = Object.freeze({
  config: null,
  loading: false,
  error: null,
});

const FALLBACK_ERROR_MESSAGE = "Failed to load Ops config";

/** Creates a deduplicating, generation-guarded store for the Ops plugin configuration. */
export function createOpsConfigStore(getHttp?: () => HostHttpClient | undefined): OpsConfigStore {
  let snapshot: OpsConfigSnapshot = INITIAL_SNAPSHOT;
  let lastClient: HostHttpClient | null = null;
  let inFlight: Promise<void> | null = null;
  let generation = 0;
  let dataVersion = 0;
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

  const getSnapshot = (): OpsConfigSnapshot => snapshot;

  const shouldFetch = (http: HostHttpClient): boolean => lastClient !== http || (!snapshot.config && !snapshot.loading && !snapshot.error);

  const reset = (): void => {
    generation += 1;
    dataVersion += 1;
    lastClient = null;
    inFlight = null;
    snapshot = INITIAL_SNAPSHOT;
    emit();
  };

  const setConfig = (config: OpsConfigResponse): void => {
    dataVersion += 1;
    snapshot = {
      ...snapshot,
      config: { ...config },
      error: null,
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
    const requestDataVersion = dataVersion;
    snapshot = { ...snapshot, loading: true, error: null };
    emit();

    let request: Promise<OpsConfigResponse>;
    try {
      request = createOpsExtensionClient(http).getConfig(signal);
    } catch (err: unknown) {
      request = Promise.reject(err instanceof Error ? err : new Error(FALLBACK_ERROR_MESSAGE));
    }

    const pending = request
      .then((data) => {
        if (requestGen !== generation) return;
        inFlight = null;
        if (requestDataVersion !== dataVersion) {
          snapshot = { ...snapshot, loading: false, error: null };
        } else {
          snapshot = { config: data, loading: false, error: null };
        }
        emit();
      })
      .catch((err: unknown) => {
        if (requestGen !== generation) return;
        inFlight = null;
        snapshot = {
          ...snapshot,
          loading: false,
          error: err instanceof Error && err.message.length > 0 ? err.message : FALLBACK_ERROR_MESSAGE,
        };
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
