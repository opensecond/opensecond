import { describe, expect, it } from "vitest";
import {
  ADAPTIVE_PONG_TIMEOUT_MIN_MS,
  ADAPTIVE_TIMEOUT_MAX_MS,
  ADAPTIVE_TIMEOUT_MIN_MS,
  computeAdaptiveTimeoutMs,
  RttEstimator,
} from "./rtt";

describe("RttEstimator and adaptive timeouts", () => {
  it("returns fallback timeout before any valid RTT sample is observed", () => {
    const estimator = new RttEstimator();
    expect(estimator.snapshot()).toEqual({ srttMs: null, jitterMs: null, lastRttMs: null, sampleCount: 0 });
    expect(computeAdaptiveTimeoutMs(estimator.snapshot(), { fallbackMs: 6_000 })).toBe(6_000);

    estimator.observe(Number.NaN);
    estimator.observe(Number.POSITIVE_INFINITY);
    estimator.observe(-50);
    expect(estimator.snapshot().sampleCount).toBe(0);
    expect(computeAdaptiveTimeoutMs(estimator.snapshot(), { fallbackMs: 5_000 })).toBe(5_000);
  });

  it("converges using Jacobson/Karels EWMA and reacts to jitter spikes", () => {
    const estimator = new RttEstimator();
    const first = estimator.observe(400);
    expect(first).toEqual({ srttMs: 400, jitterMs: 200, lastRttMs: 400, sampleCount: 1 });
    expect(computeAdaptiveTimeoutMs(first, { fallbackMs: 5_000 })).toBe(ADAPTIVE_TIMEOUT_MIN_MS);

    // Simulate steady high-RTT link with jitter swings (bufferbloat).
    const samples = [1_600, 2_400, 1_500, 2_600, 1_800, 2_500, 1_900, 2_300];
    let latest = first;
    for (const sample of samples) {
      latest = estimator.observe(sample);
    }
    expect(latest.sampleCount).toBe(9);
    expect(latest.lastRttMs).toBe(2_300);
    expect(latest.srttMs!).toBeGreaterThan(1_200);
    expect(latest.jitterMs!).toBeGreaterThan(300);

    const adaptive = computeAdaptiveTimeoutMs(latest, { fallbackMs: 5_000 });
    expect(adaptive).toBeGreaterThan(5_000);
    expect(adaptive).toBeLessThanOrEqual(ADAPTIVE_TIMEOUT_MAX_MS);
  });

  it("clamps computed timeouts to configured min and max bounds and resets cleanly", () => {
    const estimator = new RttEstimator();
    estimator.observe(20);
    estimator.observe(25);
    expect(computeAdaptiveTimeoutMs(estimator.snapshot(), { fallbackMs: 6_000 })).toBe(ADAPTIVE_TIMEOUT_MIN_MS);
    expect(
      computeAdaptiveTimeoutMs(estimator.snapshot(), {
        fallbackMs: 12_000,
        minMs: ADAPTIVE_PONG_TIMEOUT_MIN_MS,
        maxMs: ADAPTIVE_TIMEOUT_MAX_MS,
      }),
    ).toBe(ADAPTIVE_PONG_TIMEOUT_MIN_MS);

    for (let i = 0; i < 20; i += 1) {
      estimator.observe(5_000 + (i % 2 === 0 ? 1_000 : -1_000));
    }
    expect(computeAdaptiveTimeoutMs(estimator.snapshot(), { fallbackMs: 6_000 })).toBe(ADAPTIVE_TIMEOUT_MAX_MS);

    estimator.reset();
    expect(estimator.snapshot()).toEqual({ srttMs: null, jitterMs: null, lastRttMs: null, sampleCount: 0 });
    expect(computeAdaptiveTimeoutMs(estimator.snapshot(), { fallbackMs: 6_000 })).toBe(6_000);
  });
});
