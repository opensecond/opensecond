import {
  createFailoverMachine,
  isTransportFailure as isSharedTransportFailure,
  NO_INTERNET_ERROR,
  SLOW_CONNECTION_ERROR,
  type FailoverHealth,
  type FailoverMachine,
  type FailoverRole,
} from "@opensecond/connect/failover";
import { classifyServerFailure, isLoopbackUrl, type ServerFailureKind } from "@opensecond/connect/reachability";
import { ApiError, OpenSecondApiClient } from "./client.ts";
import type { AuthHandler } from "./sessionKeeper.ts";

export { NO_INTERNET_ERROR, SLOW_CONNECTION_ERROR, type FailoverHealth, type FailoverRole };

export function isTransportFailure(err: unknown): boolean {
  return isSharedTransportFailure(err, err instanceof ApiError ? err.status : undefined);
}

export interface FailoverEndpoint {
  baseUrl: string;
  accessToken?: string | null;
  /** The session to send and renew on this server. */
  auth?: AuthHandler | null;
}

export interface FailoverSnapshot {
  role: FailoverRole;
  health: FailoverHealth;
  activeUrl: string;
  primaryUrl: string;
  fallbackUrl: string | null;
  consecutiveFailures: number;
  failureKind: ServerFailureKind | null;
  lastError: string | null;
  checkedAt: number | null;
}

export interface FailoverOptions {
  primary: FailoverEndpoint;
  fallback?: FailoverEndpoint | null;
  fetchImpl?: typeof fetch;
  everyMs?: number;
  failureThreshold?: number;
  initialRole?: FailoverRole;
  isOsOnline?: () => boolean;
  probeInternet?: () => Promise<boolean>;
  onChange?: (snapshot: FailoverSnapshot) => void;
}

const defaultIsOsOnline = (): boolean =>
  typeof navigator === "undefined" || typeof navigator.onLine !== "boolean" ? true : navigator.onLine;

type SnapshotPatch = Partial<Pick<FailoverSnapshot, "health" | "consecutiveFailures" | "failureKind" | "lastError" | "checkedAt">>;

/**
 * Primary/fallback server health controller backed by `@opensecond/connect/failover`.
 * Once switched to fallback, stays on fallback until explicit `tryPrimary()` recovery succeeds
 * so work is never split silently between two servers.
 */
export class FailoverController {
  private readonly primaryClient: OpenSecondApiClient;
  private readonly fallbackClient: OpenSecondApiClient | null;
  private readonly machine: FailoverMachine;
  private readonly everyMs: number;
  private readonly failureThreshold: number;
  private readonly primaryIsLoopback: boolean;
  private readonly isOsOnline: () => boolean;
  private readonly probeInternet?: () => Promise<boolean>;
  private readonly onChange?: (snapshot: FailoverSnapshot) => void;

  private patch: SnapshotPatch | null = null;
  private timer: ReturnType<typeof setInterval> | null = null;
  private stopped = false;

  constructor(options: FailoverOptions) {
    const mk = (ep: FailoverEndpoint) => new OpenSecondApiClient({ ...ep, fetchImpl: options.fetchImpl });
    this.primaryClient = mk(options.primary);
    this.fallbackClient = options.fallback ? mk(options.fallback) : null;
    this.everyMs = options.everyMs ?? 15_000;
    this.failureThreshold = options.failureThreshold ?? 3;
    this.primaryIsLoopback = isLoopbackUrl(options.primary.baseUrl);
    this.isOsOnline = options.isOsOnline ?? defaultIsOsOnline;
    this.probeInternet = options.probeInternet;
    this.onChange = options.onChange;
    this.machine = createFailoverMachine({
      primaryUrl: this.primaryClient.getBaseUrl(),
      fallbackUrl: this.fallbackClient?.getBaseUrl() ?? null,
      failureThreshold: this.failureThreshold,
      initialRole: options.initialRole,
    });
  }

  getActiveClient(): OpenSecondApiClient {
    return this.machine.getSnapshot().role === "fallback" && this.fallbackClient ? this.fallbackClient : this.primaryClient;
  }

  getPrimaryClient(): OpenSecondApiClient {
    return this.primaryClient;
  }

  getSnapshot(): FailoverSnapshot {
    const { generation, ...base } = this.machine.getSnapshot();
    void generation;
    return this.patch ? { ...base, ...this.patch } : base;
  }

  start(): void {
    if (this.timer || this.stopped) return;
    this.timer = setInterval(() => {
      this.checkOnce().catch(() => undefined);
    }, this.everyMs);
  }

  stop(): void {
    this.stopped = true;
    if (this.timer !== null) {
      clearInterval(this.timer);
      this.timer = null;
    }
  }

  private noInternet(at = Date.now()): FailoverSnapshot {
    this.patch = null;
    this.machine.setOsOnline(false, at);
    return this.emit();
  }

  private record(error: unknown, at: number, internetReachable = true) {
    this.patch = null;
    return this.machine.recordFailure({
      error,
      status: error instanceof ApiError ? error.status : undefined,
      internetReachable,
      at,
    });
  }

  /** Updates OS online/offline status for non-loopback servers; re-probes immediately on reconnect. */
  setOsOnline(online: boolean): void {
    if (this.stopped || this.primaryIsLoopback) return;
    if (!online) {
      this.noInternet();
      return;
    }
    if (this.getSnapshot().health === "no_internet") {
      this.checkOnce().catch(() => undefined);
    }
  }

  /** Probes whichever endpoint is currently serving and switches to fallback after repeated primary failures. */
  async checkOnce(): Promise<FailoverSnapshot> {
    if (this.stopped) return this.getSnapshot();
    const target = this.getActiveClient();
    const at = Date.now();
    if (!this.primaryIsLoopback && !this.isOsOnline()) return this.noInternet(at);
    try {
      await target.health();
      this.patch = null;
      this.machine.recordSuccess(at);
      return this.emit();
    } catch (err) {
      const kind = classifyServerFailure(err);
      if (!this.primaryIsLoopback && isTransportFailure(err)) {
        if (!this.isOsOnline()) return this.noInternet(at);
        if (this.probeInternet && !(await this.probeInternet().catch(() => false))) {
          this.record(err, at, false);
          return this.emit();
        }
      }
      if (!this.primaryIsLoopback && this.machine.getSnapshot().health === "no_internet") {
        this.machine.setOsOnline(true, at);
      }
      if (kind === "timeout") {
        this.record(err, at);
        return this.emit();
      }
      if (!this.primaryIsLoopback && kind === "transport" && !this.fallbackClient) {
        const snap = this.record(err, at);
        if (snap.consecutiveFailures >= this.failureThreshold) this.patch = { health: "slow_connecting" };
        return this.emit();
      }
      const cur = this.getSnapshot();
      const nextFailures = cur.consecutiveFailures + 1;
      if (cur.role === "primary" && this.fallbackClient && nextFailures >= this.failureThreshold) {
        try {
          await this.fallbackClient.health();
          this.patch = null;
          this.machine.switchToFallback(at);
        } catch (fallbackErr) {
          this.patch = {
            health: "offline",
            consecutiveFailures: nextFailures,
            failureKind: kind,
            lastError: fallbackErr instanceof Error ? fallbackErr.message : err instanceof Error ? err.message : "Health probe failed",
            checkedAt: at,
          };
        }
        return this.emit();
      }
      const snap = this.record(err, at);
      if (snap.role === "fallback" && snap.consecutiveFailures >= this.failureThreshold) {
        // Fallback also went down: probe primary and return only when primary answers.
        try {
          await this.primaryClient.health();
          this.machine.commitPrimaryRecovery(at);
        } catch {
          // Keep current state
        }
      }
      return this.emit();
    }
  }

  /** Explicitly checks primary when on fallback and returns to primary only if it answers `/health`. */
  async tryPrimary(): Promise<{ switched: boolean; snapshot: FailoverSnapshot }> {
    const at = Date.now();
    try {
      await this.primaryClient.health();
      const switched = this.machine.getSnapshot().role !== "primary";
      this.patch = null;
      if (switched) this.machine.commitPrimaryRecovery(at);
      else this.machine.recordSuccess(at);
      return { switched, snapshot: this.emit() };
    } catch (err) {
      this.patch = {
        ...(this.patch ?? {}),
        failureKind: classifyServerFailure(err),
        lastError: err instanceof Error ? err.message : "Primary server unreachable",
        checkedAt: at,
      };
      return { switched: false, snapshot: this.emit() };
    }
  }

  private emit(): FailoverSnapshot {
    const snapshot = this.getSnapshot();
    this.onChange?.(snapshot);
    return snapshot;
  }
}
