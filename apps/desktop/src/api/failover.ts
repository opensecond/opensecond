import { isLoopbackUrl } from "@opensecond/connect/reachability";
import { ApiError, OpenSecondApiClient } from "./client.ts";
import type { AuthHandler } from "./sessionKeeper.ts";

export type FailoverRole = "primary" | "fallback";
export type FailoverHealth = "healthy" | "degraded" | "offline" | "no_internet";

export const NO_INTERNET_ERROR = "No internet connection";

export function isTransportFailure(err: unknown): boolean {
  return !(err instanceof ApiError) || err.status === 0 || err.status === 502 || err.status === 503 || err.status === 504;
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

  /** Updates OS online/offline status for non-loopback servers; re-probes immediately on reconnect. */
  setOsOnline(online: boolean): void {
    if (this.stopped || this.primaryIsLoopback) return;
    if (!online) {
      this.consecutiveFailures = 0;
      this.health = "no_internet";
      this.lastError = NO_INTERNET_ERROR;
      this.emit();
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
      this.consecutiveFailures = 0;
      this.health = "no_internet";
      this.lastError = NO_INTERNET_ERROR;
      this.emit();
      return this.getSnapshot();
    }
    try {
      await target.health();
      this.consecutiveFailures = 0;
      this.health = "healthy";
      this.lastError = null;
      this.emit();
      return this.getSnapshot();
    } catch (err) {
      if (!this.primaryIsLoopback && isTransportFailure(err)) {
        if (!this.isOsOnline()) {
          this.consecutiveFailures = 0;
          this.health = "no_internet";
          this.lastError = NO_INTERNET_ERROR;
          this.emit();
          return this.getSnapshot();
        }
        if (this.probeInternet) {
          const hasInternet = await this.probeInternet().catch(() => false);
          if (!hasInternet) {
            this.consecutiveFailures = 0;
            this.health = "no_internet";
            this.lastError = NO_INTERNET_ERROR;
            this.emit();
            return this.getSnapshot();
          }
        }
      }
      this.consecutiveFailures += 1;
      this.lastError = err instanceof Error ? err.message : "Health probe failed";
      this.health = this.consecutiveFailures >= this.failureThreshold ? "offline" : "degraded";
      if (this.role === "primary" && this.fallbackClient && this.consecutiveFailures >= this.failureThreshold) {
        try {
          await this.fallbackClient.health();
          this.role = "fallback";
          this.health = "healthy";
          this.consecutiveFailures = 0;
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
      this.lastError = null;
      this.emit();
      return { switched, snapshot: this.getSnapshot() };
    } catch (err) {
      this.lastError = err instanceof Error ? err.message : "Primary server unreachable";
      this.emit();
      return { switched: false, snapshot: this.getSnapshot() };
    }
  }

  private emit(): void {
    this.onChange?.(this.getSnapshot());
  }
}
