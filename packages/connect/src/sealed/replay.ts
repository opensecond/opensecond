import { toHex } from "../bytes";

export const DEFAULT_REPLAY_CAPACITY = 16_384;
export const DEFAULT_MAX_PAST_MS = 30_000;
export const DEFAULT_MAX_FUTURE_MS = 10_000;

export type ReplayRejection = "replayed_ephemeral" | "timestamp_expired" | "timestamp_in_future" | "cache_full" | "unconfigured";

export interface ReplayConfig {
  maxEntries?: number;
  maxPastMs?: number;
  maxFutureMs?: number;
}

const ALLOWED_0RTT_PATHS = new Set<string>(["/api/sync", "/api/history", "/api/state", "/api/health"]);

/** Returns true strictly for idempotent read-only GET requests allowed in `Noise_IK` 0-RTT early data. */
export function isSafe0RttRequest(method: string, target: string): boolean {
  if (method.toUpperCase() !== "GET") return false;
  const qIdx = target.indexOf("?");
  const hashIdx = target.indexOf("#");
  let end = target.length;
  if (qIdx !== -1 && qIdx < end) end = qIdx;
  if (hashIdx !== -1 && hashIdx < end) end = hashIdx;
  const path = target.slice(0, end);
  return ALLOWED_0RTT_PATHS.has(path);
}

/**
 * Deterministic, bounded anti-replay cache keyed by `(clientStatic, ephemeralPublic)` with an
 * injected clock (`nowMs`). Never reads ambient wall clock and fails closed when full of unexpired entries.
 */
export class ReplayCache {
  readonly maxEntries: number;
  readonly maxPastMs: number;
  readonly maxFutureMs: number;
  private readonly entries = new Map<string, number>();

  constructor(config: ReplayConfig = {}) {
    this.maxEntries = config.maxEntries ?? DEFAULT_REPLAY_CAPACITY;
    this.maxPastMs = config.maxPastMs ?? DEFAULT_MAX_PAST_MS;
    this.maxFutureMs = config.maxFutureMs ?? DEFAULT_MAX_FUTURE_MS;
  }

  get size(): number {
    return this.entries.size;
  }

  checkAndRecord(clientStatic: Uint8Array, ephemeralPublic: Uint8Array, clientTimeMs: number, nowMs: number): ReplayRejection | null {
    this.prune(nowMs);
    if (clientTimeMs + this.maxPastMs < nowMs) return "timestamp_expired";
    if (clientTimeMs > nowMs + this.maxFutureMs) return "timestamp_in_future";
    const key = `${toHex(clientStatic)}:${toHex(ephemeralPublic)}`;
    if (this.entries.has(key)) return "replayed_ephemeral";
    if (this.entries.size >= this.maxEntries) return "cache_full";
    this.entries.set(key, clientTimeMs + this.maxPastMs);
    return null;
  }

  private prune(nowMs: number): void {
    for (const [key, expiresAt] of this.entries) {
      if (expiresAt < nowMs) {
        this.entries.delete(key);
      }
    }
  }
}
