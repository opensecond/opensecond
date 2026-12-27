import { QueryClient } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createApi, OpenSecondHttp, type ChatMsg } from "@/api";
import { createMirrorDb } from "@/mirror";
import { createNodeSqliteAdapter } from "@/mirror/nodeSqliteAdapter";
import { createChatStore } from "@/state/chat";
import { getMobilePerfSnapshot, mobilePerf } from "@/state/clientPerf";
import { createSyncEngine } from "@/sync/syncEngine";
import { fakeApi, json } from "@/test/fakes";

const msg = (id: number, text = `m${id}`): ChatMsg => ({
  id,
  mine: id % 2 === 0,
  text,
  time: "10:00",
  at: "2026-12-27T10:00:00Z",
});

const range = (from: number, to: number) => Array.from({ length: to - from + 1 }, (_, i) => msg(from + i));

describe("mobilePerf", () => {
  beforeEach(() => mobilePerf.clear());
  afterEach(() => mobilePerf.clear());

  it("exposes a capacity-256 buffer with snapshots, percentile summaries, counters, and clear()", () => {
    const empty = getMobilePerfSnapshot();
    expect(empty.capacity).toBe(256);
    expect(empty.totalRecorded).toBe(0);
    expect(empty.spans).toEqual([]);
    expect(empty.counters).toEqual({});

    mobilePerf.recordSpan("cold_boot", 42, { signedIn: true, hydrated: true });
    mobilePerf.recordSpan("pagination_local", 12, { room: 1, count: 5 });
    mobilePerf.recordSpan("pagination_local", 24, { room: 1, count: 5 });
    mobilePerf.incrementCounter("sse_reconnect");
    mobilePerf.incrementCounter("sse_reconnect", 2);

    const snap = getMobilePerfSnapshot();
    expect(snap.capacity).toBe(256);
    expect(snap.totalRecorded).toBe(3);
    expect(snap.spans).toHaveLength(3);
    expect(snap.summaryByKind.cold_boot).toEqual({
      count: 1,
      minMs: 42,
      p50Ms: 42,
      p95Ms: 42,
      maxMs: 42,
      avgMs: 42,
    });
    expect(snap.summaryByKind.pagination_local).toEqual({
      count: 2,
      minMs: 12,
      p50Ms: 12,
      p95Ms: 24,
      maxMs: 24,
      avgMs: 18,
    });
    expect(snap.counters).toEqual({ sse_reconnect: 3 });

    mobilePerf.clear();
    expect(getMobilePerfSnapshot().totalRecorded).toBe(0);
    expect(getMobilePerfSnapshot().counters).toEqual({});
  });

  it("records pagination_local on SQLite hit and pagination_network on local miss or failure", async () => {
    const { server, api } = fakeApi();
    let fail = false;
    server.on("GET", "/api/history", () => {
      if (fail) return json(500, { error: "boom" });
      return json(200, { chat: range(40, 99) });
    });

    const localHitStore = createChatStore(api, {
      readLocalEarlier: () => [msg(95), msg(96)],
    });
    localHitStore.getState().hold(4, range(100, 105));
    await localHitStore.getState().loadEarlier(4);

    let snap = getMobilePerfSnapshot();
    expect(snap.spans).toHaveLength(1);
    expect(snap.spans[0]).toMatchObject({
      kind: "pagination_local",
      meta: { room: 4, count: 2 },
    });
    expect(snap.summaryByKind.pagination_network).toBeUndefined();

    mobilePerf.clear();
    const netStore = createChatStore(api, {
      readLocalEarlier: () => [],
    });
    netStore.getState().hold(6, range(100, 105));
    await netStore.getState().loadEarlier(6);

    snap = getMobilePerfSnapshot();
    expect(snap.spans).toHaveLength(1);
    expect(snap.spans[0]).toMatchObject({
      kind: "pagination_network",
      meta: { room: 6, ok: true, count: 60, hasEarlier: true },
    });
    expect(snap.summaryByKind.pagination_local).toBeUndefined();

    mobilePerf.clear();
    fail = true;
    const failStore = createChatStore(api, {
      readLocalEarlier: () => [],
    });
    failStore.getState().hold(9, range(100, 105));
    await expect(failStore.getState().loadEarlier(9)).rejects.toThrow();

    snap = getMobilePerfSnapshot();
    expect(snap.spans).toHaveLength(1);
    expect(snap.spans[0]).toMatchObject({
      kind: "pagination_network",
      meta: { room: 9, ok: false },
    });
  });

  it("increments sse_reconnect only after an initial Home SSE connection drops and reconnects, resetting on server switch and stopping on dispose()", async () => {
    const adapter = createNodeSqliteAdapter(":memory:");
    const mirror = createMirrorDb(adapter);
    const http = new OpenSecondHttp({
      baseUrl: () => "https://home.example.com",
      fetch: vi.fn(async () => json(404, {})),
      auth: {
        accessToken: () => Promise.resolve("tok"),
        currentAccess: () => "tok",
        noteResponse: () => undefined,
      },
    });
    const api = createApi(http);
    const engine = createSyncEngine({
      mirror,
      api,
      queryClient: new QueryClient(),
      chatStore: createChatStore(api),
    });

    try {
      engine.mirrorStore.setState({ serverId: "machine:a", homeFollowing: false });

      // Initial connection is not counted as a reconnect.
      engine.mirrorStore.setState({ homeFollowing: true });
      expect(mobilePerf.getCounter("sse_reconnect")).toBe(0);

      // Drop then reconnect increments to 1.
      engine.mirrorStore.setState({ homeFollowing: false });
      engine.mirrorStore.setState({ homeFollowing: true });
      expect(mobilePerf.getCounter("sse_reconnect")).toBe(1);

      // Second drop then reconnect increments to 2.
      engine.mirrorStore.setState({ homeFollowing: false });
      engine.mirrorStore.setState({ homeFollowing: true });
      expect(mobilePerf.getCounter("sse_reconnect")).toBe(2);

      // Server wipe resets connection tracking so the next server's initial connect does not increment.
      await engine.wipeServer("machine:a");
      engine.mirrorStore.setState({ serverId: "machine:b", homeFollowing: false });
      engine.mirrorStore.setState({ homeFollowing: true });
      expect(mobilePerf.getCounter("sse_reconnect")).toBe(2);

      // Subsequent drop+reconnect on the new server counts.
      engine.mirrorStore.setState({ homeFollowing: false });
      engine.mirrorStore.setState({ homeFollowing: true });
      expect(mobilePerf.getCounter("sse_reconnect")).toBe(3);

      // dispose() unsubscribes so future changes do not increment.
      engine.dispose();
      engine.mirrorStore.setState({ homeFollowing: false });
      engine.mirrorStore.setState({ homeFollowing: true });
      expect(mobilePerf.getCounter("sse_reconnect")).toBe(3);
    } finally {
      adapter.closeSync();
    }
  });
});
