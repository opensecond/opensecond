import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiError, type RequestOptions } from "@opensecond/client-api";
import { createDeltaSyncCoordinator } from "./deltaCoordinator";
import type { MirrorRoomRecord } from "./mappers";
import type { SyncHttp } from "./syncEndpoint";
import type { SyncEnvelope, SyncSseEvent } from "./syncTypes";

interface MockCall {
  path: string;
  options: RequestOptions | undefined;
}

function makeHttp(handler: (path: string, options?: RequestOptions) => Response | Promise<Response>) {
  const calls: MockCall[] = [];
  const http: SyncHttp = {
    send: vi.fn((path: string, options?: RequestOptions) => {
      calls.push({ path, options });
      return Promise.resolve(handler(path, options));
    }),
    readBody: (response: Response) => response.json().catch(() => undefined) as Promise<unknown>,
  };
  return { http, calls };
}

function jsonResponse(status: number, body: unknown, headers: Record<string, string> = {}): Response {
  return new Response(body === undefined ? null : JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json", ...headers },
  });
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function makeRoomEvent(seq: number | null, roomId = 1, name = `room-${seq ?? "null"}`): SyncSseEvent {
  return {
    kind: "room_updated",
    seq,
    roomId,
    room: { id: roomId, name, active: true, busy: false, needs: 0, project: null, unread: 0 },
  };
}

function makeMirrorRoom(id: number, overrides: Partial<MirrorRoomRecord> = {}): MirrorRoomRecord {
  const data = {
    id,
    name: `Room ${id}`,
    active: true,
    busy: false,
    needs: 0,
    project: null,
    unread: 0,
  };
  return {
    serverId: "s1",
    id,
    spaceId: 0,
    parentId: null,
    taskId: null,
    name: data.name,
    kind: "channel",
    visibility: "public",
    archived: false,
    starred: false,
    unreadCount: 0,
    needsCount: 0,
    lastMessageId: 10 + id,
    lastMessagePreview: "hi",
    lastMessageAt: "2026-12-01T12:00:00.000Z",
    lastMine: false,
    leadAgentId: null,
    groupBrief: null,
    groupBriefVersion: 0,
    groupBriefUpdatedBy: null,
    notificationMode: null,
    oldestLoadedMsgId: null,
    newestLoadedMsgId: null,
    hasEarlier: false,
    data,
    updatedAt: "2026-12-01T12:00:00.000Z",
    deletedAt: null,
    ...overrides,
  };
}

describe("createDeltaSyncCoordinator", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it("bootstraps from since=0, passes optional query/zstd flags, and updates lastSeq and etag", async () => {
    const { http, calls } = makeHttp(() => jsonResponse(200, { seq: 5, hasMore: false }, { ETag: 'W/"5"' }));
    const applyEnvelope = vi.fn(() => undefined);
    const coordinator = createDeltaSyncCoordinator({
      http,
      applyEnvelope,
      onSseEvent: vi.fn(),
      supportsZstdDictV1: () => true,
    });

    coordinator.setServer("s1");
    const result = await coordinator.syncOnce({
      rooms: [1, 2],
      limit: 50,
      roomsLimit: 8,
      messagesPerRoom: 25,
      includeSummaries: true,
    });

    expect(result).toEqual({ kind: "ok", pages: 1, lastSeq: 5, reset: false, etag: 'W/"5"' });
    expect(coordinator.getState()).toEqual({
      serverId: "s1",
      lastSeq: 5,
      etag: 'W/"5"',
      syncSupported: true,
      bufferedCount: 0,
    });
    expect(applyEnvelope).toHaveBeenCalledWith("s1", { seq: 5, hasMore: false }, 'W/"5"');
    expect(calls[0]?.options).toMatchObject({
      query: { since: 0, rooms: "1,2", limit: 50, roomsLimit: 8, messagesPerRoom: 25, includeSummaries: true },
      headers: { "X-OpenSecond-Zstd-Dict": "v1" },
    });
  });

  it("loops across multiple hasMore pages and respects maxDeltaPages", async () => {
    let page = 0;
    const { http, calls } = makeHttp(() => {
      page += 1;
      if (page === 1) return jsonResponse(200, { seq: 10, hasMore: true }, { ETag: 'W/"10"' });
      if (page === 2) return jsonResponse(200, { seq: 20, hasMore: true }, { ETag: 'W/"20"' });
      return jsonResponse(200, { seq: 30, hasMore: false }, { ETag: 'W/"30"' });
    });

    const applied: Array<{ seq: number; etag: string | null }> = [];
    const coordinator = createDeltaSyncCoordinator({
      http,
      applyEnvelope: (_sid, env, etag) => {
        applied.push({ seq: env.seq, etag });
        return { appliedSeq: env.seq };
      },
      onSseEvent: vi.fn(),
    });

    coordinator.setServer("s1", { lastSeq: 3, etag: 'W/"3"' });
    const res = await coordinator.syncOnce();
    expect(res).toEqual({ kind: "ok", pages: 3, lastSeq: 30, reset: false, etag: 'W/"30"' });
    expect(applied).toEqual([
      { seq: 10, etag: 'W/"10"' },
      { seq: 20, etag: 'W/"20"' },
      { seq: 30, etag: 'W/"30"' },
    ]);
    // Only page 1 sends If-None-Match.
    expect(calls[0]?.options?.headers).toEqual({ "If-None-Match": 'W/"3"' });
    expect(calls[1]?.options?.headers).toEqual({});
    expect(calls[1]?.options?.query).toEqual({ since: 10 });
    expect(calls[2]?.options?.query).toEqual({ since: 20 });

    // Respect maxDeltaPages cap.
    const cappedHttp = makeHttp(() => jsonResponse(200, { seq: 100, hasMore: true }));
    const capped = createDeltaSyncCoordinator({
      http: cappedHttp.http,
      applyEnvelope: () => undefined,
      onSseEvent: vi.fn(),
      maxDeltaPages: 2,
    });
    capped.setServer("s2");
    const cappedRes = await capped.syncOnce();
    expect(cappedRes).toEqual({ kind: "ok", pages: 2, lastSeq: 100, reset: false, etag: null });
    expect(cappedHttp.calls).toHaveLength(2);
  });

  it("handles 304 not_modified while preserving etag and lastSeq", async () => {
    const { http, calls } = makeHttp(() => new Response(null, { status: 304 }));
    const applyEnvelope = vi.fn();
    const coordinator = createDeltaSyncCoordinator({
      http,
      applyEnvelope,
      onSseEvent: vi.fn(),
    });

    coordinator.setServer("s1", { lastSeq: 12, etag: 'W/"12"' });
    const res = await coordinator.syncOnce();
    expect(res).toEqual({ kind: "not_modified", lastSeq: 12, etag: 'W/"12"' });
    expect(coordinator.getState().etag).toBe('W/"12"');
    expect(coordinator.getState().lastSeq).toBe(12);
    expect(applyEnvelope).not.toHaveBeenCalled();
    expect(calls[0]?.options?.headers).toEqual({ "If-None-Match": 'W/"12"' });
  });

  it("marks syncSupported false stickily on 404 or 405 and skips subsequent syncs", async () => {
    for (const status of [404, 405]) {
      const { http, calls } = makeHttp(() => jsonResponse(status, { error: "missing" }));
      const coordinator = createDeltaSyncCoordinator({
        http,
        applyEnvelope: vi.fn(),
        onSseEvent: vi.fn(),
      });

      coordinator.setServer(`srv-${status}`);
      expect(await coordinator.syncOnce()).toEqual({ kind: "unsupported" });
      expect(coordinator.getState().syncSupported).toBe(false);
      expect(await coordinator.syncOnce()).toEqual({ kind: "skipped" });
      expect(calls).toHaveLength(1);
    }
  });

  it("reorders out-of-order SSE frames within 250ms and drops duplicate seq <= lastSeq with zero HTTP fetches", async () => {
    const { http, calls } = makeHttp(() => jsonResponse(200, { seq: 10 }));
    const appliedSeqs: Array<number | null> = [];
    const coordinator = createDeltaSyncCoordinator({
      http,
      applyEnvelope: vi.fn(),
      onSseEvent: (_sid, event) => appliedSeqs.push(event.seq),
    });

    coordinator.setServer("s1", { lastSeq: 1 });
    expect(coordinator.receiveSseEvent(makeRoomEvent(1))).toBe("duplicate");
    expect(coordinator.receiveSseEvent(makeRoomEvent(0))).toBe("duplicate");
    expect(coordinator.receiveSseEvent(makeRoomEvent(3))).toBe("buffered");
    expect(coordinator.receiveSseEvent(makeRoomEvent(4))).toBe("buffered");
    expect(coordinator.getState().bufferedCount).toBe(2);
    expect(appliedSeqs).toEqual([]);

    await vi.advanceTimersByTimeAsync(200);
    expect(coordinator.receiveSseEvent(makeRoomEvent(2))).toBe("applied");
    expect(appliedSeqs).toEqual([2, 3, 4]);
    expect(coordinator.getState().bufferedCount).toBe(0);
    expect(coordinator.getState().lastSeq).toBe(4);

    await vi.advanceTimersByTimeAsync(200);
    expect(calls).toHaveLength(0);
  });

  it("triggers exactly one coalesced /api/sync?since=<lastSeq> on persistent gap", async () => {
    const pendingFetch = deferred<Response>();
    const { http, calls } = makeHttp(() => pendingFetch.promise);
    const appliedSeqs: Array<number | null> = [];
    const coordinator = createDeltaSyncCoordinator({
      http,
      applyEnvelope: () => undefined,
      onSseEvent: (_sid, event) => appliedSeqs.push(event.seq),
      gapGraceMs: 250,
    });

    coordinator.setServer("s1", { lastSeq: 5 });
    expect(coordinator.receiveSseEvent(makeRoomEvent(7))).toBe("buffered");
    expect(coordinator.receiveSseEvent(makeRoomEvent(8))).toBe("buffered");
    expect(calls).toHaveLength(0);

    await vi.advanceTimersByTimeAsync(250);
    expect(calls).toHaveLength(1);
    expect(calls[0]?.options?.query).toEqual({ since: 5 });

    // Coalesce an explicit syncOnce call with the in-flight gap catch-up.
    const explicit = coordinator.syncOnce();
    expect(calls).toHaveLength(1);

    pendingFetch.resolve(jsonResponse(200, { seq: 8, hasMore: false }, { ETag: 'W/"8"' }));
    expect(await explicit).toEqual({ kind: "ok", pages: 1, lastSeq: 8, reset: false, etag: 'W/"8"' });
    expect(coordinator.getState().lastSeq).toBe(8);
    expect(coordinator.getState().bufferedCount).toBe(0);
    expect(appliedSeqs).toEqual([]);
  });

  it("ignores events and skips sync when serverId is null or canSync returns false", async () => {
    const { http, calls } = makeHttp(() => jsonResponse(200, { seq: 1 }));
    const onSseEvent = vi.fn();
    let allowed = false;
    const coordinator = createDeltaSyncCoordinator({
      http,
      applyEnvelope: vi.fn(),
      onSseEvent,
      canSync: () => allowed,
    });

    expect(coordinator.receiveSseEvent(makeRoomEvent(1))).toBeNull();
    expect(await coordinator.syncOnce()).toEqual({ kind: "skipped" });
    expect(onSseEvent).not.toHaveBeenCalled();

    coordinator.setServer("s1", { lastSeq: 1 });
    expect(await coordinator.syncOnce()).toEqual({ kind: "skipped" });
    coordinator.receiveSseEvent(makeRoomEvent(5));
    await vi.advanceTimersByTimeAsync(300);
    expect(calls).toHaveLength(0);

    allowed = true;
    const res = await coordinator.syncOnce();
    expect(res).toEqual({ kind: "ok", pages: 1, lastSeq: 1, reset: false, etag: null });
    expect(calls).toHaveLength(1);
  });

  it("resets state on server switch and ignores stale in-flight sync responses and errors", async () => {
    const first = deferred<Response>();
    const second = deferred<Response>();
    const failing = deferred<Response>();
    let callIndex = 0;
    const { http } = makeHttp(() => {
      callIndex += 1;
      if (callIndex === 1) return first.promise;
      if (callIndex === 2) return second.promise;
      return failing.promise;
    });

    const applyEnvelope = vi.fn();
    const onSyncError = vi.fn();
    const coordinator = createDeltaSyncCoordinator({
      http,
      applyEnvelope,
      onSseEvent: vi.fn(),
      onSyncError,
    });

    coordinator.setServer("s1", { lastSeq: 10, etag: 'W/"10"' });
    const staleOk = coordinator.syncOnce();

    coordinator.setServer("s2", { lastSeq: 2, etag: 'W/"2"' });
    expect(coordinator.getState()).toEqual({
      serverId: "s2",
      lastSeq: 2,
      etag: 'W/"2"',
      syncSupported: true,
      bufferedCount: 0,
    });

    const fresh = coordinator.syncOnce();
    first.resolve(jsonResponse(200, { seq: 99, hasMore: false }, { ETag: 'W/"99"' }));
    expect(await staleOk).toEqual({ kind: "skipped" });
    expect(applyEnvelope).not.toHaveBeenCalled();
    expect(coordinator.getState().lastSeq).toBe(2);

    second.resolve(jsonResponse(200, { seq: 7, hasMore: false }, { ETag: 'W/"7"' }));
    expect(await fresh).toEqual({ kind: "ok", pages: 1, lastSeq: 7, reset: false, etag: 'W/"7"' });
    expect(applyEnvelope).toHaveBeenCalledTimes(1);
    expect(applyEnvelope).toHaveBeenCalledWith("s2", { seq: 7, hasMore: false }, 'W/"7"');

    // Stale error after server switch is ignored silently.
    const staleErr = coordinator.syncOnce();
    coordinator.setServer("s3");
    failing.reject(new ApiError(500, "boom"));
    expect(await staleErr).toEqual({ kind: "skipped" });
    expect(onSyncError).not.toHaveBeenCalled();
  });

  it("handles reset: true envelopes including lower seq and calls onReset", async () => {
    const { http } = makeHttp(() => jsonResponse(200, { seq: 3, reset: true, hasMore: false }, { ETag: 'W/"3"' }));
    const onReset = vi.fn();
    const appliedSeqs: Array<number | null> = [];
    const coordinator = createDeltaSyncCoordinator({
      http,
      applyEnvelope: () => undefined,
      onSseEvent: (_sid, event) => appliedSeqs.push(event.seq),
      onReset,
    });

    coordinator.setServer("s1", { lastSeq: 50, etag: 'W/"50"' });
    // Buffer a pre-reset future frame; reset must clear it and move appliedSeq back to 3.
    expect(coordinator.receiveSseEvent(makeRoomEvent(52))).toBe("buffered");
    expect(coordinator.getState().bufferedCount).toBe(1);

    const res = await coordinator.syncOnce();
    expect(res).toEqual({ kind: "ok", pages: 1, lastSeq: 3, reset: true, etag: 'W/"3"' });
    expect(onReset).toHaveBeenCalledTimes(1);
    expect(onReset).toHaveBeenCalledWith("s1", expect.objectContaining<SyncEnvelope>({ seq: 3, reset: true }));
    expect(coordinator.getState()).toMatchObject({ lastSeq: 3, etag: 'W/"3"', bufferedCount: 0 });

    // Next frame seq=4 applies immediately in order.
    expect(coordinator.receiveSseEvent(makeRoomEvent(4))).toBe("applied");
    expect(appliedSeqs).toEqual([4]);
  });

  it("invokes onSyncError and rethrows on explicit syncOnce failure, and suppresses gap-timer rejection", async () => {
    const { http } = makeHttp(() => jsonResponse(503, { error: "down" }));
    const onSyncError = vi.fn();
    const coordinator = createDeltaSyncCoordinator({
      http,
      applyEnvelope: vi.fn(),
      onSseEvent: vi.fn(),
      onSyncError,
      gapGraceMs: 100,
    });

    coordinator.setServer("s1", { lastSeq: 1 });
    await expect(coordinator.syncOnce()).rejects.toBeInstanceOf(ApiError);
    expect(onSyncError).toHaveBeenCalledTimes(1);
    expect(onSyncError).toHaveBeenCalledWith("s1", expect.any(ApiError));

    coordinator.receiveSseEvent(makeRoomEvent(5));
    await vi.advanceTimersByTimeAsync(100);
    expect(onSyncError).toHaveBeenCalledTimes(2);
  });

  it("delegates planStage2 to resolveNetworkPrefetchBudget and planStage2RoomBatches", () => {
    const { http } = makeHttp(() => jsonResponse(200, { seq: 0 }));
    const coordinator = createDeltaSyncCoordinator({
      http,
      applyEnvelope: vi.fn(),
      onSseEvent: vi.fn(),
    });

    const rooms = [1, 2, 3, 4, 5, 6].map((id) =>
      makeMirrorRoom(id, { lastMessageAt: `2026-12-0${id}T12:00:00.000Z`, updatedAt: `2026-12-0${id}T12:00:00.000Z` }),
    );
    const hydrated = new Set<number>([6]);

    const slowPlan = coordinator.planStage2({
      isSlowConnection: true,
      rooms,
      threads: [],
      hydratedRoomIds: hydrated,
      batchSize: 2,
    });
    expect(slowPlan.budget.tier).toBe("slow");
    expect(slowPlan.maxRooms).toBe(3);
    expect(slowPlan.batches).toEqual([[5, 4], [3]]);

    const fastPlan = coordinator.planStage2({
      isCellular: false,
      rooms,
      threads: [],
      hydratedRoomIds: hydrated,
      batchSize: 3,
    });
    expect(fastPlan.budget.tier).toBe("fast");
    expect(fastPlan.batches).toEqual([
      [5, 4, 3],
      [2, 1],
    ]);
  });

  it("clears pending gap timers on dispose", async () => {
    const { http, calls } = makeHttp(() => jsonResponse(200, { seq: 10 }));
    const coordinator = createDeltaSyncCoordinator({
      http,
      applyEnvelope: vi.fn(),
      onSseEvent: vi.fn(),
      gapGraceMs: 100,
    });

    coordinator.setServer("s1", { lastSeq: 1 });
    coordinator.receiveSseEvent(makeRoomEvent(5));
    coordinator.dispose();

    await vi.advanceTimersByTimeAsync(500);
    expect(calls).toHaveLength(0);
    expect(coordinator.getState()).toMatchObject({ serverId: null, bufferedCount: 0 });
  });
});
