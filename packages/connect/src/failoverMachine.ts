import { classifyServerFailure, isLoopbackUrl, type ServerFailureKind } from "./reachability";

export const NO_INTERNET_ERROR = "No internet connection";
export const SLOW_CONNECTION_ERROR = "Slow connection · Reconnecting…";
export const DEFAULT_FAILURE_THRESHOLD = 3;

export type FailoverRole = "primary" | "fallback";
export type FailoverHealth = "healthy" | "degraded" | "slow_connecting" | "offline" | "no_internet";

export interface FailoverMachineOptions {
  primaryUrl: string;
  fallbackUrl?: string | null;
  failureThreshold?: number;
  initialRole?: FailoverRole;
  now?: () => number;
}

export interface FailoverMachineSnapshot {
  readonly role: FailoverRole;
  readonly health: FailoverHealth;
  readonly activeUrl: string;
  readonly primaryUrl: string;
  readonly fallbackUrl: string | null;
  readonly consecutiveFailures: number;
  readonly failureKind: ServerFailureKind | null;
  readonly lastError: string | null;
  readonly checkedAt: number | null;
  readonly generation: number;
}

export interface RecordFailureOptions {
  error: unknown;
  status?: number | null;
  internetReachable?: boolean;
  at?: number;
}

export interface UpdateEndpointsOptions {
  primaryUrl: string;
  fallbackUrl?: string | null;
  resetRole?: boolean;
}

export interface FailoverMachine {
  getSnapshot(): FailoverMachineSnapshot;
  subscribe(listener: (snap: FailoverMachineSnapshot) => void): () => void;
  recordSuccess(at?: number): FailoverMachineSnapshot;
  recordFailure(opts: RecordFailureOptions): FailoverMachineSnapshot;
  setOsOnline(online: boolean, at?: number): FailoverMachineSnapshot;
  switchToFallback(at?: number): FailoverMachineSnapshot;
  commitPrimaryRecovery(at?: number): FailoverMachineSnapshot;
  updateEndpoints(opts: UpdateEndpointsOptions): FailoverMachineSnapshot;
}

function normalizeUrl(url: string): string {
  return url.trim().replace(/\/+$/, "");
}

function normalizeOptionalUrl(url: string | null | undefined): string | null {
  if (typeof url !== "string") return null;
  const normalized = normalizeUrl(url);
  return normalized.length > 0 ? normalized : null;
}

function extractErrorStatus(err: unknown, explicitStatus?: number | null): number | null {
  if (typeof explicitStatus === "number" && Number.isFinite(explicitStatus)) {
    return explicitStatus;
  }
  if (typeof err === "object" && err !== null && "status" in err) {
    const candidate = (err as { status?: unknown }).status;
    if (typeof candidate === "number" && Number.isFinite(candidate)) {
      return candidate;
    }
  }
  return null;
}

function classifyFailure(err: unknown, status?: number | null): ServerFailureKind {
  if (typeof status !== "number" || !Number.isFinite(status)) {
    return classifyServerFailure(err);
  }
  if (typeof err === "object" && err !== null) {
    const rec = err as Record<string, unknown>;
    return classifyServerFailure({
      name: rec.name,
      message: rec.message,
      code: rec.code,
      timedOut: rec.timedOut,
      body: rec.body,
      cause: rec.cause,
      status,
    });
  }
  return classifyServerFailure({
    message: typeof err === "string" ? err : undefined,
    status,
  });
}

function extractErrorMessage(err: unknown): string {
  if (typeof err === "object" && err !== null && "message" in err) {
    const message = (err as { message?: unknown }).message;
    if (typeof message === "string") {
      const trimmed = message.trim();
      if (trimmed.length > 0) return trimmed;
    }
  }
  if (typeof err === "string") {
    const trimmed = err.trim();
    if (trimmed.length > 0) return trimmed;
  }
  return "Health probe failed";
}

function snapshotsEqual(a: FailoverMachineSnapshot, b: FailoverMachineSnapshot): boolean {
  return (
    a.role === b.role &&
    a.health === b.health &&
    a.activeUrl === b.activeUrl &&
    a.primaryUrl === b.primaryUrl &&
    a.fallbackUrl === b.fallbackUrl &&
    a.consecutiveFailures === b.consecutiveFailures &&
    a.failureKind === b.failureKind &&
    a.lastError === b.lastError &&
    a.checkedAt === b.checkedAt &&
    a.generation === b.generation
  );
}

/** Returns true when a failed request reflects a transport, timeout, or confirmed home-offline failure. */
export function isTransportFailure(err: unknown, status?: number | null): boolean {
  const resolvedStatus = extractErrorStatus(err, status);
  if (resolvedStatus !== null) {
    if (resolvedStatus === 0 || resolvedStatus === 408 || resolvedStatus === 502 || resolvedStatus === 503 || resolvedStatus === 504) {
      return true;
    }
    const kind = classifyFailure(err, resolvedStatus);
    return kind === "timeout" || kind === "home_offline";
  }
  return true;
}

/**
 * Pure, framework-neutral primary/fallback connection health state machine.
 * Once switched to fallback, `recordSuccess` never silently reverts to primary;
 * only `commitPrimaryRecovery()` (or `updateEndpoints` with `resetRole: true`) does.
 */
export function createFailoverMachine(options: FailoverMachineOptions): FailoverMachine {
  const primaryUrl = normalizeUrl(options.primaryUrl);
  const fallbackUrl = normalizeOptionalUrl(options.fallbackUrl);
  const failureThreshold =
    typeof options.failureThreshold === "number" && Number.isFinite(options.failureThreshold)
      ? Math.max(1, Math.floor(options.failureThreshold))
      : DEFAULT_FAILURE_THRESHOLD;
  const now = options.now ?? (() => Date.now());
  const initialRole: FailoverRole = options.initialRole === "fallback" && fallbackUrl !== null ? "fallback" : "primary";

  let osOnline = true;
  let snapshot: FailoverMachineSnapshot = Object.freeze({
    role: initialRole,
    health: "healthy",
    activeUrl: initialRole === "fallback" && fallbackUrl !== null ? fallbackUrl : primaryUrl,
    primaryUrl,
    fallbackUrl,
    consecutiveFailures: 0,
    failureKind: null,
    lastError: null,
    checkedAt: null,
    generation: 0,
  });

  const listeners = new Set<(snap: FailoverMachineSnapshot) => void>();

  function commit(next: FailoverMachineSnapshot): FailoverMachineSnapshot {
    if (snapshotsEqual(snapshot, next)) {
      return snapshot;
    }
    snapshot = Object.freeze(next);
    for (const listener of [...listeners]) {
      listener(snapshot);
    }
    return snapshot;
  }

  return {
    getSnapshot(): FailoverMachineSnapshot {
      return snapshot;
    },

    subscribe(listener: (snap: FailoverMachineSnapshot) => void): () => void {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },

    recordSuccess(at?: number): FailoverMachineSnapshot {
      const ts = at ?? now();
      if (!isLoopbackUrl(snapshot.activeUrl)) {
        osOnline = true;
      }
      return commit({
        ...snapshot,
        health: "healthy",
        consecutiveFailures: 0,
        failureKind: null,
        lastError: null,
        checkedAt: ts,
      });
    },

    recordFailure(opts: RecordFailureOptions): FailoverMachineSnapshot {
      const ts = opts.at ?? now();
      const activeLoopback = isLoopbackUrl(snapshot.activeUrl);
      const transportFailure = isTransportFailure(opts.error, opts.status);

      if (!activeLoopback && (!osOnline || (opts.internetReachable === false && transportFailure))) {
        return commit({
          ...snapshot,
          health: "no_internet",
          consecutiveFailures: 0,
          failureKind: null,
          lastError: NO_INTERNET_ERROR,
          checkedAt: ts,
        });
      }

      const kind = classifyFailure(opts.error, opts.status);
      const nextFailures = snapshot.consecutiveFailures + 1;

      if (kind === "timeout") {
        return commit({
          ...snapshot,
          health: "slow_connecting",
          consecutiveFailures: nextFailures,
          failureKind: "timeout",
          lastError: SLOW_CONNECTION_ERROR,
          checkedAt: ts,
        });
      }

      if (nextFailures < failureThreshold) {
        return commit({
          ...snapshot,
          health: "degraded",
          consecutiveFailures: nextFailures,
          failureKind: kind,
          lastError: extractErrorMessage(opts.error),
          checkedAt: ts,
        });
      }

      if (snapshot.role === "primary" && snapshot.fallbackUrl !== null) {
        return commit({
          ...snapshot,
          role: "fallback",
          activeUrl: snapshot.fallbackUrl,
          health: "healthy",
          consecutiveFailures: 0,
          failureKind: null,
          lastError: null,
          checkedAt: ts,
          generation: snapshot.generation + 1,
        });
      }

      return commit({
        ...snapshot,
        health: "offline",
        consecutiveFailures: nextFailures,
        failureKind: kind,
        lastError: extractErrorMessage(opts.error),
        checkedAt: ts,
      });
    },

    setOsOnline(online: boolean, at?: number): FailoverMachineSnapshot {
      const activeLoopback = isLoopbackUrl(snapshot.activeUrl);
      if (!online) {
        if (activeLoopback) return snapshot;
        if (!osOnline && snapshot.health === "no_internet") return snapshot;
        osOnline = false;
        return commit({
          ...snapshot,
          health: "no_internet",
          consecutiveFailures: 0,
          failureKind: null,
          lastError: NO_INTERNET_ERROR,
          checkedAt: at ?? now(),
        });
      }

      if (osOnline && snapshot.health !== "no_internet") return snapshot;
      osOnline = true;
      if (snapshot.health === "no_internet") {
        return commit({
          ...snapshot,
          health: "healthy",
          consecutiveFailures: 0,
          failureKind: null,
          lastError: null,
          checkedAt: at ?? now(),
        });
      }
      return snapshot;
    },

    switchToFallback(at?: number): FailoverMachineSnapshot {
      if (snapshot.fallbackUrl === null || snapshot.role === "fallback") {
        return snapshot;
      }
      const nextUrl = snapshot.fallbackUrl;
      const offlineNoInternet = !osOnline && !isLoopbackUrl(nextUrl);
      return commit({
        ...snapshot,
        role: "fallback",
        activeUrl: nextUrl,
        health: offlineNoInternet ? "no_internet" : "healthy",
        consecutiveFailures: 0,
        failureKind: null,
        lastError: offlineNoInternet ? NO_INTERNET_ERROR : null,
        checkedAt: at ?? now(),
        generation: snapshot.generation + 1,
      });
    },

    commitPrimaryRecovery(at?: number): FailoverMachineSnapshot {
      if (
        snapshot.role === "primary" &&
        snapshot.health === "healthy" &&
        snapshot.consecutiveFailures === 0 &&
        snapshot.failureKind === null &&
        snapshot.lastError === null
      ) {
        return snapshot;
      }
      if (!isLoopbackUrl(snapshot.primaryUrl)) {
        osOnline = true;
      }
      const switchedRole = snapshot.role !== "primary";
      return commit({
        ...snapshot,
        role: "primary",
        activeUrl: snapshot.primaryUrl,
        health: "healthy",
        consecutiveFailures: 0,
        failureKind: null,
        lastError: null,
        checkedAt: at ?? now(),
        generation: switchedRole ? snapshot.generation + 1 : snapshot.generation,
      });
    },

    updateEndpoints(opts: UpdateEndpointsOptions): FailoverMachineSnapshot {
      const nextPrimaryUrl = normalizeUrl(opts.primaryUrl);
      const nextFallbackUrl = normalizeOptionalUrl(opts.fallbackUrl);
      const nextRole: FailoverRole =
        opts.resetRole === true ? "primary" : snapshot.role === "fallback" && nextFallbackUrl !== null ? "fallback" : "primary";
      const nextActiveUrl = nextRole === "fallback" && nextFallbackUrl !== null ? nextFallbackUrl : nextPrimaryUrl;
      const roleChanged = nextRole !== snapshot.role;
      const activeUrlChanged = nextActiveUrl !== snapshot.activeUrl;

      if (!roleChanged && !activeUrlChanged && nextPrimaryUrl === snapshot.primaryUrl && nextFallbackUrl === snapshot.fallbackUrl) {
        return snapshot;
      }

      if (activeUrlChanged || roleChanged) {
        const offlineNoInternet = !osOnline && !isLoopbackUrl(nextActiveUrl);
        return commit({
          ...snapshot,
          role: nextRole,
          activeUrl: nextActiveUrl,
          primaryUrl: nextPrimaryUrl,
          fallbackUrl: nextFallbackUrl,
          health: offlineNoInternet ? "no_internet" : "healthy",
          consecutiveFailures: 0,
          failureKind: null,
          lastError: offlineNoInternet ? NO_INTERNET_ERROR : null,
          generation: snapshot.generation + 1,
        });
      }

      return commit({
        ...snapshot,
        primaryUrl: nextPrimaryUrl,
        fallbackUrl: nextFallbackUrl,
      });
    },
  };
}
