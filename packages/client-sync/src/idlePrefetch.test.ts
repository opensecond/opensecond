import { afterEach, describe, expect, it, vi } from "vitest";
import type { AgentInfoResponse, GroupInfoResponse } from "@opensecond/api-types";
import { createNodeSqliteAdapter } from "../test/nodeSqliteAdapter";
import { createIdlePrefetcher, DEFAULT_PREFETCH_THUMB_WIDTH, type IdlePrefetchApi } from "./idlePrefetch";
import { ENTITY_KINDS } from "./mappers";
import { createMirrorDb } from "./mirrorDb";

function makeAgentInfo(id: string): AgentInfoResponse {
  return {
    id,
    name: `Agent ${id}`,
    role: "Helper",
    instructions: "Help cleanly",
    homeSpaceId: 1,
    homeSpaceName: "Personal",
    principal: "owner",
    principalKind: "internal_specialist",
    active: true,
    availabilityStatus: "active",
    dmRoomId: 10,
    notifications: "important",
    counts: { media: 0, memory: 0, starred: 0, threads: 0 },
    appsTools: { count: 0, items: [] },
    approvalsLimits: {
      escalationPolicy: "direct_owner",
      exemptionsCount: 0,
      maxConcurrentThreads: 2,
      pendingApprovals: 0,
      summary: "2 threads",
      workerShell: false,
    },
    modelCompute: { brain: null, defaultModel: "claude-sonnet", defaultProvider: "claude", label: "claude-sonnet" },
    monthlyLimit: { brake: "ok", limitCents: 1000, periodMonth: "2026-12", reservedCents: 0, spentCents: 0, utilizationPct: 0 },
    groupsInCommon: [],
    availableGroups: [],
  };
}

function makeGroupInfo(room: number): GroupInfoResponse {
  return {
    agentCount: 0,
    archived: false,
    counts: { appsTools: 0, media: 0, pinned: 0, threads: 0 },
    groupBrief: null,
    groupBriefUpdatedBy: null,
    groupBriefVersion: 0,
    guestCount: 0,
    kind: "ongoing",
    leadAgentId: null,
    memberCount: 1,
    members: [],
    muted: false,
    name: `Room ${room}`,
    notifications: {
      effectiveMode: "important",
      notifications: { mode: "important" },
      room,
    },
    room,
    spaceId: 1,
    spaceName: "Personal",
    starred: false,
    visibility: "public",
  };
}

describe("createIdlePrefetcher", () => {
  afterEach(() => {
    vi.useRealTimers();
  });

  it("exports DEFAULT_PREFETCH_THUMB_WIDTH matching CHAT_THUMB_WIDTH_SINGLE (480) and uses it by default", async () => {
    expect(DEFAULT_PREFETCH_THUMB_WIDTH).toBe(480);

    const adapter = createNodeSqliteAdapter(":memory:");
    const mirror = createMirrorDb(adapter);
    const sid = "machine:prefetch";
    mirror.upsertRooms(sid, [
      { id: 1, name: "General", active: true, busy: false, needs: 0, project: null, unread: 0, space: 1, kind: "ongoing" },
    ]);

    const api: IdlePrefetchApi = {
      agents: { list: vi.fn(() => Promise.resolve([])), info: vi.fn((id: string) => Promise.resolve(makeAgentInfo(id))) },
      scopes: { groupInfo: vi.fn((room: number) => Promise.resolve(makeGroupInfo(room))) },
      chat: {
        history: vi.fn(() =>
          Promise.resolve({
            chat: [
              {
                id: 50,
                text: "Photo",
                mine: false,
                at: "2026-12-27T10:00:00Z",
                time: "10:00",
                files: [{ name: "pic.webp", url: "/uploads/pic.webp", kind: "image", path: "/uploads/pic.webp" }],
              },
            ],
            more: false,
            oldest: 50,
            newest: 50,
          }),
        ),
      },
    };

    const load = vi.fn(() => Promise.resolve("file:///cached.webp"));
    const prefetcher = createIdlePrefetcher({ mirror, api, imageLoader: { load } });
    await prefetcher.runNow(sid, 1);

    expect(load).toHaveBeenCalledTimes(1);
    expect(load).toHaveBeenCalledWith("/uploads/pic.webp", expect.objectContaining({ thumbWidth: 480, thumbFormat: "webp" }));

    // Custom thumbWidth overrides the default.
    const customLoad = vi.fn(() => Promise.resolve("file:///custom.webp"));
    const customPrefetcher = createIdlePrefetcher({ mirror, api, imageLoader: { load: customLoad }, thumbWidth: 240 });
    mirror.upsertMessages(sid, 1, [
      {
        id: 51,
        text: "Another",
        mine: false,
        at: "2026-12-27T10:01:00Z",
        time: "10:01",
        files: [{ name: "pic2.webp", url: "/uploads/pic2.webp", kind: "image", path: "/uploads/pic2.webp" }],
      },
    ]);
    await customPrefetcher.runNow(sid, 1);
    expect(customLoad).toHaveBeenCalledWith("/uploads/pic2.webp", expect.objectContaining({ thumbWidth: 240, thumbFormat: "webp" }));

    adapter.closeSync();
  });

  it("skips thumbnails and N+1 metadata on slow connections and skips fresh cached metadata", async () => {
    const adapter = createNodeSqliteAdapter(":memory:");
    const mirror = createMirrorDb(adapter);
    const sid = "machine:throttle";
    mirror.upsertAgents(sid, [makeAgentInfo("a1")]);
    mirror.upsertRooms(sid, [
      { id: 1, name: "General", active: true, busy: false, needs: 0, project: null, unread: 0, space: 1, kind: "ongoing" },
    ]);
    mirror.upsertEntity(sid, { kind: ENTITY_KINDS.AGENT_INFO, entityKey: "a1", roomId: 10, payload: makeAgentInfo("a1") });
    mirror.upsertEntity(sid, { kind: ENTITY_KINDS.GROUP_INFO, entityKey: "1", roomId: 1, payload: makeGroupInfo(1) });

    const listAgents = vi.fn(() => Promise.resolve([]));
    const agentInfo = vi.fn((id: string) => Promise.resolve(makeAgentInfo(id)));
    const groupInfo = vi.fn((room: number) => Promise.resolve(makeGroupInfo(room)));
    const history = vi.fn(() =>
      Promise.resolve({
        chat: [
          {
            id: 10,
            text: "Image",
            mine: false,
            at: "2026-12-27T10:00:00Z",
            time: "10:00",
            files: [{ name: "img.webp", url: "/uploads/img.webp", kind: "image", path: "/uploads/img.webp" }],
          },
        ],
        more: false,
        oldest: 10,
        newest: 10,
      }),
    );
    const load = vi.fn(() => Promise.resolve("file:///thumb.webp"));

    const slowPrefetcher = createIdlePrefetcher({
      mirror,
      api: { agents: { list: listAgents, info: agentInfo }, scopes: { groupInfo }, chat: { history } },
      imageLoader: { load },
      isSlowConnection: () => true,
    });
    await slowPrefetcher.runNow(sid, 1);

    expect(listAgents).not.toHaveBeenCalled();
    expect(agentInfo).not.toHaveBeenCalled();
    expect(groupInfo).not.toHaveBeenCalled();
    expect(load).not.toHaveBeenCalled();

    const fastPrefetcher = createIdlePrefetcher({
      mirror,
      api: { agents: { list: listAgents, info: agentInfo }, scopes: { groupInfo }, chat: { history } },
      imageLoader: { load },
    });
    await fastPrefetcher.runNow(sid, 1);
    expect(agentInfo).not.toHaveBeenCalled();
    expect(groupInfo).not.toHaveBeenCalled();
    expect(load).toHaveBeenCalledTimes(1);

    adapter.closeSync();
  });

  it("honors pending-send gating, active-turn text hydration without thumbnails, schedule cooldown, resetCooldown, and cancel", async () => {
    vi.useFakeTimers();
    let clock = 1_735_034_400_000;
    const adapter = createNodeSqliteAdapter(":memory:");
    const mirror = createMirrorDb(adapter);
    const sid = "machine:schedule";
    mirror.upsertRooms(sid, [
      { id: 1, name: "General", active: true, busy: false, needs: 0, project: null, unread: 0, space: 1, kind: "ongoing", lastId: 10 },
    ]);

    let pendingSend = true;
    const groupInfo = vi.fn((room: number) => Promise.resolve(makeGroupInfo(room)));
    const history = vi.fn(() => Promise.resolve({ chat: [], more: false, oldest: 0, newest: 0 }));

    const prefetcher = createIdlePrefetcher({
      mirror,
      api: {
        agents: { list: () => Promise.resolve([]), info: (id) => Promise.resolve(makeAgentInfo(id)) },
        scopes: { groupInfo },
        chat: { history },
      },
      hasPendingSend: () => pendingSend,
      idleDelayMs: 200,
      prefetchCooldownMs: 60_000,
      now: () => clock,
    });

    await prefetcher.runNow(sid, 1);
    expect(groupInfo).not.toHaveBeenCalled();
    expect(history).not.toHaveBeenCalled();

    pendingSend = false;
    prefetcher.schedule(sid, 1);
    prefetcher.cancel();
    await vi.advanceTimersByTimeAsync(250);
    expect(groupInfo).not.toHaveBeenCalled();

    prefetcher.schedule(sid, 1);
    await vi.advanceTimersByTimeAsync(250);
    expect(groupInfo).toHaveBeenCalledTimes(1);

    // Within cooldown, schedule does not fire again until resetCooldown.
    clock += 1_000;
    prefetcher.schedule(sid, 1);
    await vi.advanceTimersByTimeAsync(250);
    expect(groupInfo).toHaveBeenCalledTimes(1);

    prefetcher.resetCooldown(sid);
    prefetcher.schedule(sid, 1);
    await vi.advanceTimersByTimeAsync(250);
    expect(groupInfo).toHaveBeenCalledTimes(2);

    adapter.closeSync();
  });

  it("prioritizeRooms bypasses cooldown, skips fresh/archived rooms, deduplicates in-flight fetches, and honors guards", async () => {
    let clock = 1_735_034_400_000;
    const adapter = createNodeSqliteAdapter(":memory:");
    const mirror = createMirrorDb(adapter);
    const sid = "machine:prioritize";
    mirror.upsertRooms(sid, [
      { id: 1, name: "Fresh", active: true, busy: false, needs: 0, project: null, unread: 0, space: 1, kind: "ongoing", lastId: 10 },
      { id: 2, name: "Uncached A", active: true, busy: false, needs: 0, project: null, unread: 0, space: 1, kind: "ongoing", lastId: 20 },
      { id: 3, name: "Uncached B", active: true, busy: false, needs: 0, project: null, unread: 0, space: 1, kind: "ongoing", lastId: 30 },
      { id: 4, name: "Archived", active: false, busy: false, needs: 0, project: null, unread: 0, space: 1, kind: "ongoing", lastId: 40 },
    ]);
    mirror.upsertMessages(sid, 1, [{ id: 10, text: "Already cached", mine: false, at: "2026-12-27T10:00:00Z", time: "10:00" }]);

    const historyCalls: number[] = [];
    const deferredByRoom = new Map<number, () => void>();
    const onDataUpdated = vi.fn();
    let offline = false;
    let slow = false;
    let pendingSend = false;

    const prefetcher = createIdlePrefetcher({
      mirror,
      api: {
        agents: { list: () => Promise.resolve([]), info: (id) => Promise.resolve(makeAgentInfo(id)) },
        scopes: { groupInfo: (room) => Promise.resolve(makeGroupInfo(room)) },
        chat: {
          history: (room) => {
            historyCalls.push(room);
            return new Promise((resolve) => {
              deferredByRoom.set(room, () =>
                resolve({
                  chat: [{ id: room * 10, text: `msg-${room}`, mine: false, at: "2026-12-27T10:00:00Z", time: "10:00" }],
                }),
              );
            });
          },
        },
      },
      isOffline: () => offline,
      isSlowConnection: () => slow,
      hasPendingSend: () => pendingSend,
      prefetchCooldownMs: 60_000,
      onDataUpdated,
      now: () => clock,
    });

    // Complete a run so the 60 s cooldown is active.
    const initialRun = prefetcher.runNow(sid, 1);
    await vi.waitFor(() => expect([...historyCalls].sort()).toEqual([2, 3]));
    deferredByRoom.get(2)?.();
    deferredByRoom.get(3)?.();
    await initialRun;
    expect(mirror.listMessages(sid, 2, 10)).toHaveLength(1);
    expect(mirror.listMessages(sid, 3, 10)).toHaveLength(1);

    // Add two new uncached rooms while STILL inside the 60 s cooldown window.
    clock += 1_000;
    mirror.upsertRooms(sid, [
      { id: 5, name: "Visible C", active: true, busy: false, needs: 0, project: null, unread: 0, space: 1, kind: "ongoing", lastId: 50 },
      { id: 6, name: "Visible D", active: true, busy: false, needs: 0, project: null, unread: 0, space: 1, kind: "ongoing", lastId: 60 },
    ]);
    historyCalls.length = 0;
    deferredByRoom.clear();
    onDataUpdated.mockClear();

    // Concurrent duplicate calls to prioritizeRooms issue only ONE history fetch per uncached room.
    const p1 = prefetcher.prioritizeRooms(sid, [1, 4, 5, 5, 6]);
    const p2 = prefetcher.prioritizeRooms(sid, [5, 6]);
    await vi.waitFor(() => expect(historyCalls.sort()).toEqual([5, 6]));
    deferredByRoom.get(5)?.();
    deferredByRoom.get(6)?.();
    await Promise.all([p1, p2]);
    expect(historyCalls.sort()).toEqual([5, 6]);
    expect(mirror.listMessages(sid, 5, 10).map((m) => m.id)).toEqual([50]);
    expect(mirror.listMessages(sid, 6, 10).map((m) => m.id)).toEqual([60]);
    expect(onDataUpdated).toHaveBeenCalled();

    // Offline, slow-link, and pending-send guards block prioritizeRooms immediately.
    mirror.upsertRooms(sid, [
      { id: 7, name: "Guarded", active: true, busy: false, needs: 0, project: null, unread: 0, space: 1, kind: "ongoing", lastId: 70 },
    ]);
    historyCalls.length = 0;
    offline = true;
    await prefetcher.prioritizeRooms(sid, [7]);
    offline = false;
    slow = true;
    await prefetcher.prioritizeRooms(sid, [7]);
    slow = false;
    pendingSend = true;
    await prefetcher.prioritizeRooms(sid, [7]);
    expect(historyCalls).toEqual([]);

    adapter.closeSync();
  });

  it("keeps text hydration running at concurrency 1 during active turns while skipping thumbnails and metadata", async () => {
    const adapter = createNodeSqliteAdapter(":memory:");
    const mirror = createMirrorDb(adapter);
    const sid = "machine:active-turn";
    mirror.upsertAgents(sid, [makeAgentInfo("a1")]);
    mirror.upsertRooms(sid, [
      { id: 1, name: "One", active: true, busy: false, needs: 0, project: null, unread: 0, space: 1, kind: "ongoing", lastId: 10 },
      { id: 2, name: "Two", active: true, busy: false, needs: 0, project: null, unread: 0, space: 1, kind: "ongoing", lastId: 20 },
      { id: 3, name: "Three", active: true, busy: false, needs: 0, project: null, unread: 0, space: 1, kind: "ongoing", lastId: 30 },
    ]);

    let activeTurn = true;
    let pendingSend = false;
    let inFlightHistory = 0;
    let maxInFlightHistory = 0;
    const resolvers = new Map<number, () => void>();
    const listAgents = vi.fn(() => Promise.resolve([]));
    const agentInfo = vi.fn((id: string) => Promise.resolve(makeAgentInfo(id)));
    const groupInfo = vi.fn((room: number) => Promise.resolve(makeGroupInfo(room)));
    const loadThumb = vi.fn((_path: string, opts?: { signal?: AbortSignal }) => {
      return new Promise<string>((resolve, reject) => {
        opts?.signal?.addEventListener("abort", () => reject(new Error("aborted")), { once: true });
        if (!opts?.signal) resolve("file:///thumb.webp");
      });
    });

    const prefetcher = createIdlePrefetcher({
      mirror,
      api: {
        agents: { list: listAgents, info: agentInfo },
        scopes: { groupInfo },
        chat: {
          history: (room) => {
            inFlightHistory += 1;
            maxInFlightHistory = Math.max(maxInFlightHistory, inFlightHistory);
            return new Promise((resolve) => {
              resolvers.set(room, () => {
                inFlightHistory -= 1;
                resolve({
                  chat: [
                    {
                      id: room * 10,
                      text: `msg-${room}`,
                      mine: false,
                      at: "2026-12-27T10:00:00Z",
                      time: "10:00",
                      files: [
                        { name: `pic-${room}.webp`, url: `/uploads/pic-${room}.webp`, kind: "image", path: `/uploads/pic-${room}.webp` },
                      ],
                    },
                  ],
                });
              });
            });
          },
        },
      },
      imageLoader: { load: loadThumb },
      hasActiveTurn: () => activeTurn,
      hasPendingSend: () => pendingSend,
      concurrency: 3,
    });

    const runPromise = prefetcher.runNow(sid, 1);
    await vi.waitFor(() => expect(resolvers.size).toBe(1));
    // Must stay strictly serialized at concurrency 1 while activeTurn is true.
    expect(maxInFlightHistory).toBe(1);
    expect(listAgents).not.toHaveBeenCalled();
    expect(agentInfo).not.toHaveBeenCalled();
    expect(groupInfo).not.toHaveBeenCalled();

    resolvers.get(1)?.();
    await vi.waitFor(() => expect(resolvers.has(3)).toBe(true));
    expect(maxInFlightHistory).toBe(1);
    resolvers.get(3)?.();
    await vi.waitFor(() => expect(resolvers.has(2)).toBe(true));
    expect(maxInFlightHistory).toBe(1);
    resolvers.get(2)?.();
    await runPromise;

    expect(mirror.listMessages(sid, 1, 10)).toHaveLength(1);
    expect(mirror.listMessages(sid, 2, 10)).toHaveLength(1);
    expect(mirror.listMessages(sid, 3, 10)).toHaveLength(1);
    expect(loadThumb).not.toHaveBeenCalled();

    // cancelThumbnails aborts in-flight thumbnail download without aborting text hydration.
    activeTurn = false;
    mirror.upsertRooms(sid, [
      { id: 4, name: "Four", active: true, busy: false, needs: 0, project: null, unread: 0, space: 1, kind: "ongoing", lastId: 40 },
    ]);
    resolvers.clear();
    const secondRun = prefetcher.runNow(sid, 1);
    await vi.waitFor(() => expect(resolvers.has(4)).toBe(true));
    const priorityRun = prefetcher.prioritizeRooms(sid, [4]);
    await vi.waitFor(() => expect(resolvers.has(4)).toBe(true));
    resolvers.get(4)?.();
    await vi.waitFor(() => expect(loadThumb).toHaveBeenCalled());
    prefetcher.cancelThumbnails();
    await Promise.all([secondRun, priorityRun]);
    expect(mirror.listMessages(sid, 4, 10)).toHaveLength(1);

    // Pending send still stops text hydration completely.
    pendingSend = true;
    mirror.upsertRooms(sid, [
      { id: 5, name: "Five", active: true, busy: false, needs: 0, project: null, unread: 0, space: 1, kind: "ongoing", lastId: 50 },
    ]);
    resolvers.clear();
    await prefetcher.prioritizeRooms(sid, [5]);
    expect(resolvers.size).toBe(0);

    adapter.closeSync();
  });
});
