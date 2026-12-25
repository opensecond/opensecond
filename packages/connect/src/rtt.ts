export const RTT_EWMA_ALPHA = 0.125;
export const RTT_EWMA_BETA = 0.25;
export const ADAPTIVE_TIMEOUT_MIN_MS = 2_500;
export const ADAPTIVE_PONG_TIMEOUT_MIN_MS = 4_000;
export const ADAPTIVE_TIMEOUT_MAX_MS = 12_000;

export interface RttSnapshot {
  srttMs: number | null;
  jitterMs: number | null;
  lastRttMs: number | null;
  sampleCount: number;
}

export interface AdaptiveTimeoutBounds {
  fallbackMs: number;
  minMs?: number;
  maxMs?: number;
  rttMultiplier?: number;
  jitterMultiplier?: number;
}

/**
 * Tracks smoothed round-trip time (SRTT) and jitter variance using Jacobson/Karels EWMA updates.
 * Used to adapt liveness, pong, and direct route probe deadlines to high-latency cellular links.
 */
export class RttEstimator {
  private srttMs: number | null = null;
  private jitterMs: number | null = null;
  private lastRttMs: number | null = null;
  private sampleCount = 0;

  observe(sampleMs: number): RttSnapshot {
    if (!Number.isFinite(sampleMs) || sampleMs < 0) {
      return this.snapshot();
    }
    if (this.srttMs === null || this.jitterMs === null) {
      this.srttMs = sampleMs;
      this.jitterMs = sampleMs / 2;
    } else {
      const err = Math.abs(sampleMs - this.srttMs);
      this.jitterMs = (1 - RTT_EWMA_BETA) * this.jitterMs + RTT_EWMA_BETA * err;
      this.srttMs = (1 - RTT_EWMA_ALPHA) * this.srttMs + RTT_EWMA_ALPHA * sampleMs;
    }
    this.lastRttMs = sampleMs;
    this.sampleCount += 1;
    return this.snapshot();
  }

  snapshot(): RttSnapshot {
    return {
      srttMs: this.srttMs,
      jitterMs: this.jitterMs,
      lastRttMs: this.lastRttMs,
      sampleCount: this.sampleCount,
    };
  }

  reset(): void {
    this.srttMs = null;
    this.jitterMs = null;
    this.lastRttMs = null;
    this.sampleCount = 0;
  }
}

/**
 * Computes a bounded timeout from observed RTT + jitter variance, defaulting to `bounds.fallbackMs`
 * until at least one sample is recorded.
 */
export function computeAdaptiveTimeoutMs(snapshot: RttSnapshot | null | undefined, bounds: AdaptiveTimeoutBounds): number {
  if (!snapshot || snapshot.sampleCount === 0 || snapshot.srttMs === null || snapshot.jitterMs === null) {
    return bounds.fallbackMs;
  }
  const minMs = bounds.minMs ?? ADAPTIVE_TIMEOUT_MIN_MS;
  const maxMs = bounds.maxMs ?? ADAPTIVE_TIMEOUT_MAX_MS;
  const rttMultiplier = bounds.rttMultiplier ?? 4;
  const jitterMultiplier = bounds.jitterMultiplier ?? 2;
  const raw = rttMultiplier * snapshot.srttMs + jitterMultiplier * snapshot.jitterMs;
  return Math.round(Math.min(maxMs, Math.max(minMs, raw)));
}
