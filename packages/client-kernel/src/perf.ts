/** Default maximum number of retained samples in the client perf ring buffer. */
export const DEFAULT_PERF_BUFFER_CAPACITY = 256;

/** Named performance span categories recorded passively across clients (open union for extension). */
export type ClientPerfSpanKind =
  | "cold_boot"
  | "room_switch_mirror"
  | "room_switch_network"
  | "send_optimistic"
  | "send_ack"
  | "pagination_local"
  | "pagination_network"
  | "fts_search"
  | "sse_reconnect"
  | (string & {});

export type ClientPerfMetaValue = string | number | boolean | null;
export type ClientPerfMeta = Record<string, ClientPerfMetaValue>;

export interface ClientPerfSample {
  kind: ClientPerfSpanKind;
  durationMs: number;
  at: number;
  meta?: ClientPerfMeta;
}

export interface ClientPerfSummary {
  count: number;
  minMs: number;
  p50Ms: number;
  p95Ms: number;
  maxMs: number;
  avgMs: number;
}

export interface ClientPerfSnapshot {
  capturedAt: number;
  capacity: number;
  totalRecorded: number;
  counters: Record<string, number>;
  spans: ClientPerfSample[];
  summaryByKind: Record<string, ClientPerfSummary>;
}

export interface ClientPerfBufferOptions {
  capacity?: number;
  now?: () => number;
}

export type ClientPerfSpanEnd = (extraMeta?: ClientPerfMeta) => ClientPerfSample;

export interface ClientPerfBuffer {
  recordSpan: (kind: ClientPerfSpanKind, durationMs: number, meta?: ClientPerfMeta) => ClientPerfSample;
  startSpan: (kind: ClientPerfSpanKind, meta?: ClientPerfMeta) => ClientPerfSpanEnd;
  incrementCounter: (name: string, by?: number) => number;
  getCounter: (name: string) => number;
  snapshot: () => ClientPerfSnapshot;
  clear: () => void;
}

function normalizeCapacity(capacity: number | undefined): number {
  if (capacity !== undefined && Number.isFinite(capacity)) {
    return Math.max(1, Math.floor(capacity));
  }
  return DEFAULT_PERF_BUFFER_CAPACITY;
}

function normalizeDuration(durationMs: number): number {
  return Number.isFinite(durationMs) && durationMs > 0 ? durationMs : 0;
}

function cloneMeta(meta: ClientPerfMeta | undefined): ClientPerfMeta | undefined {
  if (!meta) return undefined;
  const keys = Object.keys(meta);
  if (keys.length === 0) return undefined;
  const copy: ClientPerfMeta = {};
  for (const key of keys) {
    copy[key] = meta[key]!;
  }
  return copy;
}

function mergeMeta(base: ClientPerfMeta | undefined, extra: ClientPerfMeta | undefined): ClientPerfMeta | undefined {
  if (!base && !extra) return undefined;
  const merged: ClientPerfMeta = {};
  let hasKeys = false;
  if (base) {
    for (const key of Object.keys(base)) {
      merged[key] = base[key]!;
      hasKeys = true;
    }
  }
  if (extra) {
    for (const key of Object.keys(extra)) {
      merged[key] = extra[key]!;
      hasKeys = true;
    }
  }
  return hasKeys ? merged : undefined;
}

function cloneSample(sample: ClientPerfSample): ClientPerfSample {
  if (sample.meta === undefined) {
    return { kind: sample.kind, durationMs: sample.durationMs, at: sample.at };
  }
  return { kind: sample.kind, durationMs: sample.durationMs, at: sample.at, meta: { ...sample.meta } };
}

function nearestRankPercentile(sorted: number[], fraction: number): number {
  const rank = Math.ceil(sorted.length * fraction);
  const index = Math.min(sorted.length - 1, Math.max(0, rank - 1));
  return sorted[index]!;
}

/** Creates a bounded zero-dependency passive ring buffer for client latency spans and counters. */
export function createClientPerfBuffer(options?: ClientPerfBufferOptions): ClientPerfBuffer {
  const capacity = normalizeCapacity(options?.capacity);
  const now = options?.now ?? (() => Date.now());
  const ring: (ClientPerfSample | undefined)[] = new Array<ClientPerfSample | undefined>(capacity);
  const counters = new Map<string, number>();

  let writeIndex = 0;
  let size = 0;
  let totalRecorded = 0;

  const pushSample = (kind: ClientPerfSpanKind, durationMs: number, at: number, meta: ClientPerfMeta | undefined): ClientPerfSample => {
    const sample: ClientPerfSample =
      meta === undefined
        ? { kind, durationMs: normalizeDuration(durationMs), at }
        : { kind, durationMs: normalizeDuration(durationMs), at, meta };
    ring[writeIndex] = sample;
    writeIndex = (writeIndex + 1) % capacity;
    if (size < capacity) size += 1;
    totalRecorded += 1;
    return cloneSample(sample);
  };

  const recordSpan = (kind: ClientPerfSpanKind, durationMs: number, meta?: ClientPerfMeta): ClientPerfSample => {
    return pushSample(kind, durationMs, now(), cloneMeta(meta));
  };

  const startSpan = (kind: ClientPerfSpanKind, meta?: ClientPerfMeta): ClientPerfSpanEnd => {
    const startedAt = now();
    const initialMeta = cloneMeta(meta);
    let finished: ClientPerfSample | undefined;
    return (extraMeta?: ClientPerfMeta): ClientPerfSample => {
      if (finished !== undefined) return cloneSample(finished);
      const endedAt = now();
      const recorded = pushSample(kind, endedAt - startedAt, endedAt, mergeMeta(initialMeta, extraMeta));
      finished = cloneSample(recorded);
      return recorded;
    };
  };

  const incrementCounter = (name: string, by = 1): number => {
    const delta = Number.isFinite(by) ? by : 0;
    const next = (counters.get(name) ?? 0) + delta;
    counters.set(name, next);
    return next;
  };

  const getCounter = (name: string): number => counters.get(name) ?? 0;

  const snapshot = (): ClientPerfSnapshot => {
    const capturedAt = now();
    const spans: ClientPerfSample[] = [];
    const byKind = new Map<string, number[]>();
    const startIndex = size < capacity ? 0 : writeIndex;

    for (let i = 0; i < size; i += 1) {
      const sample = ring[(startIndex + i) % capacity]!;
      spans.push(cloneSample(sample));
      let bucket = byKind.get(sample.kind);
      if (!bucket) {
        bucket = [];
        byKind.set(sample.kind, bucket);
      }
      bucket.push(sample.durationMs);
    }

    const countersObj: Record<string, number> = {};
    for (const [key, value] of counters) {
      countersObj[key] = value;
    }

    const summaryByKind: Record<string, ClientPerfSummary> = {};
    for (const [kind, durations] of byKind) {
      durations.sort((a, b) => a - b);
      let sum = 0;
      for (const value of durations) sum += value;
      summaryByKind[kind] = {
        count: durations.length,
        minMs: durations[0]!,
        p50Ms: nearestRankPercentile(durations, 0.5),
        p95Ms: nearestRankPercentile(durations, 0.95),
        maxMs: durations[durations.length - 1]!,
        avgMs: sum / durations.length,
      };
    }

    return {
      capturedAt,
      capacity,
      totalRecorded,
      counters: countersObj,
      spans,
      summaryByKind,
    };
  };

  const clear = (): void => {
    ring.fill(undefined);
    writeIndex = 0;
    size = 0;
    totalRecorded = 0;
    counters.clear();
  };

  return {
    recordSpan,
    startSpan,
    incrementCounter,
    getCounter,
    snapshot,
    clear,
  };
}
