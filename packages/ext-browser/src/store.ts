import type { BrowserSession } from "@opensecond/api-types";
import type { HostHttpClient } from "@opensecond/client-kernel";
import { createBrowserClient } from "./api";

/** Immutable per-device snapshot emitted by [`BrowserSessionStore`]. */
export interface BrowserDeviceSessionSnapshot {
  readonly device: string;
  readonly session: BrowserSession | null;
  readonly loading: boolean;
  readonly error: string | null;
}

/** Framework-neutral external store caching remote Browser sessions keyed by device id. */
export interface BrowserSessionStore {
  subscribe(listener: () => void): () => void;
  getSnapshot(device: string): BrowserDeviceSessionSnapshot;
  shouldFetch(device: string, http: HostHttpClient): boolean;
  refresh(device: string, httpOverride?: HostHttpClient, signal?: AbortSignal): Promise<BrowserSession | null>;
  refreshAllLoaded(httpOverride?: HostHttpClient, signal?: AbortSignal): Promise<void>;
  getLoadedDevices(): readonly string[];
  setSession(device: string, session: BrowserSession | null): void;
  reset(): void;
}

const FALLBACK_ERROR_MESSAGE = "Failed to load Browser session";

/** Creates a per-device deduplicating, generation-guarded store for remote Browser sessions. */
export function createBrowserSessionStore(getHttp?: () => HostHttpClient | undefined): BrowserSessionStore {
  const snapshots = new Map<string, BrowserDeviceSessionSnapshot>();
  const idleSnapshots = new Map<string, BrowserDeviceSessionSnapshot>();
  const lastClients = new Map<string, HostHttpClient>();
  const inFlight = new Map<string, Promise<BrowserSession | null>>();
  const deviceGenerations = new Map<string, number>();
  let storeGeneration = 0;
  const listeners = new Set<() => void>();

  const emit = (): void => {
    for (const listener of [...listeners]) {
      listener();
    }
  };

  const getIdleSnapshot = (device: string): BrowserDeviceSessionSnapshot => {
    const cached = idleSnapshots.get(device);
    if (cached) return cached;
    const created: BrowserDeviceSessionSnapshot = Object.freeze({
      device,
      session: null,
      loading: false,
      error: null,
    });
    idleSnapshots.set(device, created);
    return created;
  };

  const getSnapshot = (device: string): BrowserDeviceSessionSnapshot => snapshots.get(device) ?? getIdleSnapshot(device);

  const nextDeviceGen = (device: string): number => {
    const next = (deviceGenerations.get(device) ?? 0) + 1;
    deviceGenerations.set(device, next);
    return next;
  };

  const subscribe = (listener: () => void): (() => void) => {
    listeners.add(listener);
    return () => {
      listeners.delete(listener);
    };
  };

  const shouldFetch = (device: string, http: HostHttpClient): boolean => {
    const current = getSnapshot(device);
    return lastClients.get(device) !== http || (!current.session && !current.loading && !current.error);
  };

  const reset = (): void => {
    storeGeneration += 1;
    snapshots.clear();
    idleSnapshots.clear();
    lastClients.clear();
    inFlight.clear();
    deviceGenerations.clear();
    emit();
  };

  const setSession = (device: string, session: BrowserSession | null): void => {
    nextDeviceGen(device);
    inFlight.delete(device);
    const current = snapshots.get(device);
    if (session === null) {
      if (!current || (current.session === null && !current.loading && current.error === null)) {
        return;
      }
      snapshots.set(device, getIdleSnapshot(device));
      emit();
      return;
    }
    if (current && Object.is(current.session, session) && !current.loading && current.error === null) {
      return;
    }
    snapshots.set(device, {
      device,
      session,
      loading: false,
      error: null,
    });
    emit();
  };

  const refresh = (device: string, httpOverride?: HostHttpClient, signal?: AbortSignal): Promise<BrowserSession | null> => {
    const http = httpOverride ?? getHttp?.();
    if (!http) {
      return Promise.resolve(getSnapshot(device).session);
    }
    if (lastClients.get(device) !== http) {
      nextDeviceGen(device);
      lastClients.set(device, http);
      inFlight.delete(device);
    }
    const active = inFlight.get(device);
    if (active) {
      return active;
    }

    const requestStoreGen = storeGeneration;
    const requestDeviceGen = nextDeviceGen(device);
    const previous = getSnapshot(device);
    snapshots.set(device, { ...previous, loading: true, error: null });
    emit();

    let request: Promise<BrowserSession>;
    try {
      request = createBrowserClient(http).session(device, signal);
    } catch (err: unknown) {
      request = Promise.reject(err instanceof Error ? err : new Error(FALLBACK_ERROR_MESSAGE));
    }

    const pending = request
      .then((session) => {
        if (requestStoreGen !== storeGeneration || deviceGenerations.get(device) !== requestDeviceGen) {
          return null;
        }
        inFlight.delete(device);
        snapshots.set(device, { device, session, loading: false, error: null });
        emit();
        return session;
      })
      .catch((err: unknown) => {
        if (requestStoreGen !== storeGeneration || deviceGenerations.get(device) !== requestDeviceGen) {
          return null;
        }
        inFlight.delete(device);
        const current = getSnapshot(device);
        snapshots.set(device, {
          ...current,
          loading: false,
          error: err instanceof Error && err.message.length > 0 ? err.message : FALLBACK_ERROR_MESSAGE,
        });
        emit();
        return null;
      });

    inFlight.set(device, pending);
    return pending;
  };

  const getLoadedDevices = (): readonly string[] => {
    const devices: string[] = [];
    for (const [device, snap] of snapshots) {
      if (snap.session !== null) {
        devices.push(device);
      }
    }
    return devices;
  };

  const refreshAllLoaded = async (httpOverride?: HostHttpClient, signal?: AbortSignal): Promise<void> => {
    const devices = getLoadedDevices();
    await Promise.all(devices.map((device) => refresh(device, httpOverride, signal)));
  };

  return {
    subscribe,
    getSnapshot,
    shouldFetch,
    refresh,
    refreshAllLoaded,
    getLoadedDevices,
    setSession,
    reset,
  };
}
