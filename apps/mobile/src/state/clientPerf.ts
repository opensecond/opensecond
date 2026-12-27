import { createClientPerfBuffer, type ClientPerfSnapshot } from "@opensecond/client-kernel/perf";

export type { ClientPerfSnapshot } from "@opensecond/client-kernel/perf";

/** Bounded passive performance ring buffer for Mobile latency spans and counters. */
export const mobilePerf = createClientPerfBuffer({ capacity: 256 });

/** Returns a point-in-time snapshot of Mobile performance spans, percentiles, and counters. */
export function getMobilePerfSnapshot(): ClientPerfSnapshot {
  return mobilePerf.snapshot();
}
