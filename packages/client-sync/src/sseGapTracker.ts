/** Grace period before issuing a coalesced delta catch-up after an SSE sequence gap. */
export const DEFAULT_GAP_GRACE_MS = 250;

export type ReceiveOutcome = "applied" | "duplicate" | "buffered";

export interface SseGapTrackerOptions<TEvent> {
  initialSeq?: number;
  gapGraceMs?: number;
  onApply: (event: TEvent, seq: number | null) => void;
  onGapDetected: (lastAppliedSeq: number) => void;
  timers?: Pick<typeof globalThis, "setTimeout" | "clearTimeout">;
}

/**
 * Enforces monotonic `seq` idempotency on SSE `v=5` entity frames with a 250 ms reorder grace window.
 * Out-of-order frames that arrive inside the grace window apply in strict order without a catch-up request;
 * persistent gaps trigger exactly one coalesced `/api/sync?since=<last_seq>`.
 */
export function createSseGapTracker<TEvent>(options: SseGapTrackerOptions<TEvent>) {
  const gapGraceMs = options.gapGraceMs ?? DEFAULT_GAP_GRACE_MS;
  const timers = options.timers ?? globalThis;

  let appliedSeq = options.initialSeq ?? 0;
  const buffered = new Map<number, TEvent>();
  let gapTimer: ReturnType<typeof setTimeout> | undefined;

  function clearGapTimer(): void {
    if (gapTimer !== undefined) {
      timers.clearTimeout(gapTimer);
      gapTimer = undefined;
    }
  }

  function scheduleGapCheck(): void {
    if (gapTimer !== undefined) return;
    gapTimer = timers.setTimeout(() => {
      gapTimer = undefined;
      if (buffered.size > 0) {
        options.onGapDetected(appliedSeq);
      }
    }, gapGraceMs);
  }

  function drainContiguous(): void {
    while (buffered.has(appliedSeq + 1)) {
      const nextSeq = appliedSeq + 1;
      const nextEvent = buffered.get(nextSeq)!;
      buffered.delete(nextSeq);
      appliedSeq = nextSeq;
      options.onApply(nextEvent, nextSeq);
    }
    if (buffered.size === 0) {
      clearGapTimer();
    }
  }

  function setAppliedSeq(seq: number): void {
    if (seq > appliedSeq) {
      appliedSeq = seq;
    }
    for (const key of [...buffered.keys()]) {
      if (key <= appliedSeq) {
        buffered.delete(key);
      }
    }
    drainContiguous();
    if (buffered.size === 0) {
      clearGapTimer();
    }
  }

  function receive(seq: number | null, event: TEvent): ReceiveOutcome {
    if (seq === null) {
      options.onApply(event, null);
      return "applied";
    }
    if (seq <= appliedSeq) {
      return "duplicate";
    }
    if (appliedSeq === 0 || seq === appliedSeq + 1) {
      appliedSeq = seq;
      options.onApply(event, seq);
      drainContiguous();
      return "applied";
    }
    if (!buffered.has(seq)) {
      buffered.set(seq, event);
    }
    scheduleGapCheck();
    return "buffered";
  }

  function reset(nextSeq = 0): void {
    clearGapTimer();
    buffered.clear();
    appliedSeq = nextSeq;
  }

  return {
    getAppliedSeq: () => appliedSeq,
    getBufferedCount: () => buffered.size,
    setAppliedSeq,
    receive,
    reset,
    dispose: () => {
      clearGapTimer();
      buffered.clear();
    },
  };
}

export type SseGapTracker<TEvent> = ReturnType<typeof createSseGapTracker<TEvent>>;
