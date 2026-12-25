import { classifyServerFailure, isLoopbackUrl, type ServerFailureKind } from "@opensecond/connect/reachability";
import { ApiError, OpenSecondApiClient } from "./client.ts";
import type { AuthHandler } from "./sessionKeeper.ts";

export type FailoverRole = "primary" | "fallback";
export type FailoverHealth = "healthy" | "degraded" | "slow_connecting" | "offline" | "no_internet";

export const NO_INTERNET_ERROR = "No internet connection";
export const SLOW_CONNECTION_ERROR = "Slow connection · Reconnecting…";

export function isTransportFailure(err: unknown): boolean {
  return (
    !(err instanceof ApiError) ||
    err.status === 0 ||
    err.status === 502 ||
    err.status === 503 ||
    err.status === 504 ||
    classifyServerFailure(err) === "timeout"
  );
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

/**
 * Primary/fallback server health controller.
 * Once switched to fallback, stays on fallback until explicit `tryPrimary()` recovery succeeds
 * so work is never split silently between two servers.
 */
export class FailoverController {
  private readonly primaryClient: OpenSecondApiClient;
  private readonly fallbackClient: OpenSecondApiClient | null;
  private readonly everyMs: number;
  private readonly failureThreshold: number;
  private readonly primaryIsLoopback: boolean;
  private readonly isOsOnline: () => boolean;
  private readonly probeInternet?: () => Promise<boolean>;
  private readonly onChange?: (snapshot: FailoverSnapshot) => void;

  private role: FailoverRole;
  private health: FailoverHealth = "healthy";
  private consecutiveFailures = 0;
  private failureKind: ServerFailureKind | null = null;
  private lastError: string | null = null;
  private checkedAt: number | null = null;
  private timer: ReturnType<typeof setInterval> | null = null;
  private stopped = false;

  constructor(options: FailoverOptions) {
    this.primaryClient = new OpenSecondApiClient({
      baseUrl: options.primary.baseUrl,
      accessToken: options.primary.accessToken,
      auth: options.primary.auth,
      fetchImpl: options.fetchImpl,
    });
    this.fallbackClient = options.fallback
      ? new OpenSecondApiClient({
          baseUrl: options.fallback.baseUrl,
          accessToken: options.fallback.accessToken,
          auth: options.fallback.auth,
          fetchImpl: options.fetchImpl,
        })
      : null;
    this.everyMs = options.everyMs ?? 15_000;
    this.failureThreshold = options.failureThreshold ?? 3;
    this.primaryIsLoopback = isLoopbackUrl(options.primary.baseUrl);
    this.isOsOnline = options.isOsOnline ?? defaultIsOsOnline;
    this.probeInternet = options.probeInternet;
    this.role = options.initialRole === "fallback" && this.fallbackClient ? "fallback" : "primary";
    this.onChange = options.onChange;
  }

  getActiveClient(): OpenSecondApiClient {
    return this.role === "fallback" && this.fallbackClient ? this.fallbackClient : this.primaryClient;
  }

  getPrimaryClient(): OpenSecondApiClient {
    return this.primaryClient;
  }

  getSnapshot(): FailoverSnapshot {
    return {
      role: this.role,
      health: this.health,
      activeUrl: this.getActiveClient().getBaseUrl(),
      primaryUrl: this.primaryClient.getBaseUrl(),
      fallbackUrl: this.fallbackClient?.getBaseUrl() ?? null,
      consecutiveFailures: this.consecutiveFailures,
      failureKind: this.failureKind,
      lastError: this.lastError,
      checkedAt: this.checkedAt,
    };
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

  private setNoInternet(): FailoverSnapshot {
    this.consecutiveFailures = 0;
    this.health = "no_internet";
    this.failureKind = null;
    this.lastError = NO_INTERNET_ERROR;
    this.emit();
    return this.getSnapshot();
  }

  /** Updates OS online/offline status for non-loopback servers; re-probes immediately on reconnect. */
  setOsOnline(online: boolean): void {
    if (this.stopped || this.primaryIsLoopback) return;
    if (!online) {
      this.setNoInternet();
      return;
    }
    if (this.health === "no_internet") {
      this.checkOnce().catch(() => undefined);
    }
  }

  /** Probes whichever endpoint is currently serving and switches to fallback after repeated primary failures. */
  async checkOnce(): Promise<FailoverSnapshot> {
    if (this.stopped) return this.getSnapshot();
    const target = this.getActiveClient();
    this.checkedAt = Date.now();
    if (!this.primaryIsLoopback && !this.isOsOnline()) {
      return this.setNoInternet();
    }
    try {
      await target.health();
      this.consecutiveFailures = 0;
      this.health = "healthy";
      this.failureKind = null;
      this.lastError = null;
      this.emit();
      return this.getSnapshot();
    } catch (err) {
      const kind = classifyServerFailure(err);
      if (!this.primaryIsLoopback && isTransportFailure(err)) {
        if (!this.isOsOnline()) {
          return this.setNoInternet();
        }
        if (this.probeInternet && !(await this.probeInternet().catch(() => false))) {
          return this.setNoInternet();
        }
      }
      this.consecutiveFailures += 1;
      this.failureKind = kind;
      if (kind === "timeout") {
        this.health = "slow_connecting";
        this.lastError = SLOW_CONNECTION_ERROR;
        this.emit();
        return this.getSnapshot();
      }
      this.lastError = err instanceof Error ? err.message : "Health probe failed";
      if (!this.primaryIsLoopback && kind === "transport" && !this.fallbackClient) {
        this.health = this.consecutiveFailures >= this.failureThreshold ? "slow_connecting" : "degraded";
        this.emit();
        return this.getSnapshot();
      }
      this.health = this.consecutiveFailures >= this.failureThreshold ? "offline" : "degraded";
      if (this.role === "primary" && this.fallbackClient && this.consecutiveFailures >= this.failureThreshold) {
        try {
          await this.fallbackClient.health();
          this.role = "fallback";
          this.health = "healthy";
          this.consecutiveFailures = 0;
          this.failureKind = null;
          this.lastError = null;
        } catch (fallbackErr) {
          this.lastError = fallbackErr instanceof Error ? fallbackErr.message : this.lastError;
        }
      } else if (this.role === "fallback" && this.consecutiveFailures >= this.failureThreshold) {
        // Fallback also went down: probe primary and return only when primary answers.
        try {
          await this.primaryClient.health();
          this.role = "primary";
          this.health = "healthy";
          this.consecutiveFailures = 0;
          this.failureKind = null;
          this.lastError = null;
        } catch {
          // Keep current state
        }
      }
      this.emit();
      return this.getSnapshot();
    }
  }

  /** Explicitly checks primary when on fallback and returns to primary only if it answers `/health`. */
  async tryPrimary(): Promise<{ switched: boolean; snapshot: FailoverSnapshot }> {
    this.checkedAt = Date.now();
    try {
      await this.primaryClient.health();
      const switched = this.role !== "primary";
      this.role = "primary";
      this.health = "healthy";
      this.consecutiveFailures = 0;
      this.failureKind = null;
      this.lastError = null;
      this.emit();
      return { switched, snapshot: this.getSnapshot() };
    } catch (err) {
      this.failureKind = classifyServerFailure(err);
      this.lastError = err instanceof Error ? err.message : "Primary server unreachable";
      this.emit();
      return { switched: false, snapshot: this.getSnapshot() };
    }
  }

  private emit(): void {
    this.onChange?.(this.getSnapshot());
  }
}
