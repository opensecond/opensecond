import type { CloudVmSnapshot, CloudVmsPage } from "@opensecond/api-types";
import type { HostHttpClient } from "@opensecond/client-kernel";
import { createCloudVmClient } from "./api";

/** Immutable snapshot emitted by [`CloudVmStore`]. */
export interface CloudVmStoreSnapshot {
  readonly vms: readonly CloudVmSnapshot[];
  readonly loaded: boolean;
  readonly loading: boolean;
  readonly error: string | null;
}

/** Framework-neutral external store caching tracked Cloud VMs. */
export interface CloudVmStore {
  subscribe(listener: () => void): () => void;
  getSnapshot(): CloudVmStoreSnapshot;
  shouldFetch(http: HostHttpClient): boolean;
  refresh(httpOverride?: HostHttpClient, signal?: AbortSignal): Promise<void>;
  upsertVm(vm: CloudVmSnapshot): void;
  reset(): void;
}

const INITIAL_SNAPSHOT: CloudVmStoreSnapshot = Object.freeze({
  vms: Object.freeze([]),
  loaded: false,
  loading: false,
  error: null,
});

const FALLBACK_ERROR_MESSAGE = "Failed to load Cloud VMs";

function sortById(vms: readonly CloudVmSnapshot[]): CloudVmSnapshot[] {
  return [...vms].sort((a, b) => (a.id < b.id ? -1 : a.id > b.id ? 1 : 0));
}

/** Creates a deduplicating, generation-guarded store for tracked Cloud VMs. */
export function createCloudVmStore(getHttp?: () => HostHttpClient | undefined): CloudVmStore {
  let snapshot: CloudVmStoreSnapshot = INITIAL_SNAPSHOT;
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

  const getSnapshot = (): CloudVmStoreSnapshot => snapshot;

  const shouldFetch = (http: HostHttpClient): boolean => lastClient !== http || (!snapshot.loaded && !snapshot.loading && !snapshot.error);

  const reset = (): void => {
    generation += 1;
    dataVersion += 1;
    lastClient = null;
    inFlight = null;
    snapshot = INITIAL_SNAPSHOT;
    emit();
  };

  const upsertVm = (vm: CloudVmSnapshot): void => {
    dataVersion += 1;
    const exists = snapshot.vms.some((item) => item.id === vm.id);
    const updated = exists ? snapshot.vms.map((item) => (item.id === vm.id ? vm : item)) : [...snapshot.vms, vm];
    snapshot = {
      ...snapshot,
      vms: sortById(updated),
      loaded: true,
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

    let request: Promise<CloudVmsPage>;
    try {
      request = createCloudVmClient(http).list(signal);
    } catch (err: unknown) {
      request = Promise.reject(err instanceof Error ? err : new Error(FALLBACK_ERROR_MESSAGE));
    }

    const pending = request
      .then((page) => {
        if (requestGen !== generation) return;
        inFlight = null;
        if (requestDataVersion !== dataVersion) {
          snapshot = { ...snapshot, loading: false, error: null };
        } else {
          snapshot = { vms: sortById(page.vms), loaded: true, loading: false, error: null };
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
    upsertVm,
    reset,
  };
}
