import { describe, expect, it } from "vitest";
import { DEFAULT_PERF_BUFFER_CAPACITY, createClientPerfBuffer } from "./index.js";

describe("createClientPerfBuffer", () => {
  it("uses default capacity 256 and normalizes invalid custom capacities", () => {
    expect(DEFAULT_PERF_BUFFER_CAPACITY).toBe(256);
    expect(createClientPerfBuffer().snapshot().capacity).toBe(256);
    expect(createClientPerfBuffer({ capacity: 3.9 }).snapshot().capacity).toBe(3);
    expect(createClientPerfBuffer({ capacity: 0 }).snapshot().capacity).toBe(1);
    expect(createClientPerfBuffer({ capacity: -5 }).snapshot().capacity).toBe(1);
    expect(createClientPerfBuffer({ capacity: Number.NaN }).snapshot().capacity).toBe(256);
    expect(createClientPerfBuffer({ capacity: Number.POSITIVE_INFINITY }).snapshot().capacity).toBe(256);
  });

  it("evicts oldest samples in ring-buffer order once capacity is exceeded", () => {
    let tick = 100;
    const perf = createClientPerfBuffer({ capacity: 3, now: () => (tick += 10) });

    perf.recordSpan("room_switch_mirror", 1, { seq: 1 });
    perf.recordSpan("room_switch_mirror", 2, { seq: 2 });
    perf.recordSpan("room_switch_mirror", 3, { seq: 3 });
    perf.recordSpan("room_switch_mirror", 4, { seq: 4 });
    perf.recordSpan("room_switch_mirror", 5, { seq: 5 });

    const snap = perf.snapshot();
    expect(snap.capacity).toBe(3);
    expect(snap.totalRecorded).toBe(5);
    expect(snap.spans).toEqual([
      { kind: "room_switch_mirror", durationMs: 3, at: 130, meta: { seq: 3 } },
      { kind: "room_switch_mirror", durationMs: 4, at: 140, meta: { seq: 4 } },
      { kind: "room_switch_mirror", durationMs: 5, at: 150, meta: { seq: 5 } },
    ]);
    expect(snap.summaryByKind.room_switch_mirror).toEqual({
      count: 3,
      minMs: 3,
      p50Ms: 4,
      p95Ms: 5,
      maxMs: 5,
      avgMs: 4,
    });
  });

  it("computes min, p50, p95, max, avg across single, small, and large distributions and clamps invalid durations", () => {
    const perf = createClientPerfBuffer({ capacity: 256, now: () => 1_000 });

    perf.recordSpan("cold_boot", 42);
    for (const d of [50, 10, 40, 20, 30]) perf.recordSpan("fts_search", d);
    for (let i = 1; i <= 20; i += 1) perf.recordSpan("pagination_local", i);
    for (let i = 1; i <= 100; i += 1) perf.recordSpan("custom_metric", i);

    perf.recordSpan("clamped", -12);
    perf.recordSpan("clamped", -0);
    perf.recordSpan("clamped", Number.NaN);
    perf.recordSpan("clamped", Number.POSITIVE_INFINITY);

    const { summaryByKind } = perf.snapshot();
    expect(summaryByKind.cold_boot).toEqual({ count: 1, minMs: 42, p50Ms: 42, p95Ms: 42, maxMs: 42, avgMs: 42 });
    expect(summaryByKind.fts_search).toEqual({ count: 5, minMs: 10, p50Ms: 30, p95Ms: 50, maxMs: 50, avgMs: 30 });
    expect(summaryByKind.pagination_local).toEqual({ count: 20, minMs: 1, p50Ms: 10, p95Ms: 19, maxMs: 20, avgMs: 10.5 });
    expect(summaryByKind.custom_metric).toEqual({ count: 100, minMs: 1, p50Ms: 50, p95Ms: 95, maxMs: 100, avgMs: 50.5 });
    expect(summaryByKind.clamped).toEqual({ count: 4, minMs: 0, p50Ms: 0, p95Ms: 0, maxMs: 0, avgMs: 0 });
  });

  it("measures elapsed spans with custom clock, merges metadata, clamps clock regression, and is idempotent", () => {
    const times = [100, 135, 500, 480];
    let idx = 0;
    const perf = createClientPerfBuffer({
      now: () => {
        const value = times[idx] ?? 999;
        idx += 1;
        return value;
      },
    });

    const end = perf.startSpan("send_ack", { roomId: 7, phase: "start" });
    const first = end({ phase: "done", ok: true });
    const second = end({ phase: "ignored", ok: false });

    expect(first).toEqual({
      kind: "send_ack",
      durationMs: 35,
      at: 135,
      meta: { roomId: 7, phase: "done", ok: true },
    });
    expect(second).toEqual(first);
    expect(idx).toBe(2);

    const regressed = perf.startSpan("sse_reconnect")();
    expect(regressed).toEqual({ kind: "sse_reconnect", durationMs: 0, at: 480 });
    expect(idx).toBe(4);
    expect("meta" in regressed).toBe(false);

    const snap = perf.snapshot();
    expect(snap.totalRecorded).toBe(2);
    expect(snap.spans).toHaveLength(2);
  });

  it("tracks counters, omits empty metadata, isolates snapshots, and clears cleanly", () => {
    const perf = createClientPerfBuffer({ capacity: 10, now: () => 50 });

    expect(perf.getCounter("sse_drops")).toBe(0);
    expect(perf.incrementCounter("sse_drops")).toBe(1);
    expect(perf.incrementCounter("sse_drops", 4)).toBe(5);
    expect(perf.incrementCounter("sse_drops", Number.NaN)).toBe(5);
    expect(perf.getCounter("sse_drops")).toBe(5);

    const inputMeta: Record<string, string | number | boolean | null> = { roomId: 9, hit: true };
    const recorded = perf.recordSpan("room_switch_network", 25, inputMeta);
    inputMeta.roomId = 999;
    if (recorded.meta) recorded.meta.hit = false;

    const emptyMetaSample = perf.recordSpan("pagination_network", 12, {});
    expect("meta" in emptyMetaSample).toBe(false);

    const snap1 = perf.snapshot();
    expect(snap1.counters).toEqual({ sse_drops: 5 });
    expect(snap1.spans[0]?.meta).toEqual({ roomId: 9, hit: true });

    // Mutating snapshot must not affect subsequent reads.
    snap1.counters.sse_drops = 0;
    snap1.spans[0]!.meta!.roomId = -1;
    snap1.spans.pop();
    snap1.summaryByKind.room_switch_network!.maxMs = 9999;

    const snap2 = perf.snapshot();
    expect(snap2.counters).toEqual({ sse_drops: 5 });
    expect(snap2.spans).toHaveLength(2);
    expect(snap2.spans[0]?.meta).toEqual({ roomId: 9, hit: true });
    expect(snap2.summaryByKind.room_switch_network?.maxMs).toBe(25);

    perf.clear();
    expect(perf.getCounter("sse_drops")).toBe(0);
    const cleared = perf.snapshot();
    expect(cleared).toEqual({
      capturedAt: 50,
      capacity: 10,
      totalRecorded: 0,
      counters: {},
      spans: [],
      summaryByKind: {},
    });

    perf.recordSpan("send_optimistic", 8);
    expect(perf.snapshot().totalRecorded).toBe(1);
    expect(perf.snapshot().capacity).toBe(10);
  });
});
