import { createClientPerfBuffer, type ClientPerfBuffer, type ClientPerfSnapshot } from "@opensecond/client-kernel/perf";

/** Shared passive performance ring buffer for Desktop renderer latency spans and counters. */
export const desktopPerf: ClientPerfBuffer = createClientPerfBuffer({ capacity: 256 });

/** Returns an immutable snapshot of Desktop perf spans, percentile summaries, and counters. */
export function getDesktopPerfSnapshot(): ClientPerfSnapshot {
  return desktopPerf.snapshot();
}
