/** Normalized OS network interface category. */
export type NetworkLinkKind = "wifi" | "cellular" | "ethernet" | "vpn" | "other" | "none" | "unknown";

/** Snapshot of device connectivity reported by an OS network monitor source. */
export interface NetworkSnapshot {
  connected: boolean;
  internetReachable: boolean | null;
  kind: NetworkLinkKind;
}

/** Platform-agnostic OS network state provider (implemented natively via `expo-network`). */
export interface NetworkMonitorSource {
  getState(): Promise<NetworkSnapshot>;
  subscribe(listener: (state: NetworkSnapshot) => void): () => void;
}

export interface NetworkMonitorOptions {
  source: NetworkMonitorSource;
  onNetworkChanged?: (next: NetworkSnapshot, prev: NetworkSnapshot | null) => void;
  onLinkKindChanged?: (kind: NetworkLinkKind, prev: NetworkLinkKind | null) => void;
  onConnectivityChanged?: (connected: boolean, prev: boolean | null) => void;
}

function sameSnapshot(a: NetworkSnapshot, b: NetworkSnapshot): boolean {
  return a.connected === b.connected && a.internetReachable === b.internetReachable && a.kind === b.kind;
}

/** Returns true when an OS network snapshot reports an active link without explicit offline reachability. */
export function isNetworkSnapshotOnline(snapshot: NetworkSnapshot): boolean {
  return snapshot.connected && snapshot.internetReachable !== false;
}

/**
 * Tracks OS network transitions (Wi-Fi <-> cellular, offline <-> online) and triggers transport
 * reset and sync catch-up exactly when meaningful state changes occur.
 */
export function createNetworkMonitor(options: NetworkMonitorOptions) {
  let current: NetworkSnapshot | null = null;
  let unsubscribe: (() => void) | null = null;
  let started = false;

  function apply(next: NetworkSnapshot): void {
    const prev = current;
    if (prev && sameSnapshot(prev, next)) return;
    current = next;

    if (!prev || prev.kind !== next.kind) {
      options.onLinkKindChanged?.(next.kind, prev?.kind ?? null);
    }
    const prevOnline = prev ? isNetworkSnapshotOnline(prev) : null;
    const nextOnline = isNetworkSnapshotOnline(next);
    if (prevOnline === null || prevOnline !== nextOnline) {
      options.onConnectivityChanged?.(nextOnline, prevOnline);
    }
    // Notify networkChanged on real transitions after initial state (or when coming online).
    if (
      prev !== null &&
      (prev.kind !== next.kind || prev.connected !== next.connected || prev.internetReachable !== next.internetReachable)
    ) {
      options.onNetworkChanged?.(next, prev);
    }
  }

  async function start(): Promise<NetworkSnapshot | null> {
    if (started) return current;
    started = true;
    unsubscribe = options.source.subscribe((snapshot) => {
      apply(snapshot);
    });
    try {
      const initial = await options.source.getState();
      apply(initial);
      return initial;
    } catch {
      return current;
    }
  }

  function stop(): void {
    unsubscribe?.();
    unsubscribe = null;
    started = false;
  }

  return {
    start,
    stop,
    getSnapshot: () => current,
    isCellular: () => current?.kind === "cellular",
    isOnline: () => current === null || isNetworkSnapshotOnline(current),
  };
}

export type NetworkMonitor = ReturnType<typeof createNetworkMonitor>;
