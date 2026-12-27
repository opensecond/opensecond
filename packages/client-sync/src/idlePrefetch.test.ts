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

  it("honors contention gating, schedule cooldown, resetCooldown, and cancel", async () => {
    vi.useFakeTimers();
    let clock = 1_735_034_400_000;
    const adapter = createNodeSqliteAdapter(":memory:");
    const mirror = createMirrorDb(adapter);
    const sid = "machine:schedule";
    mirror.upsertRooms(sid, [
      { id: 1, name: "General", active: true, busy: false, needs: 0, project: null, unread: 0, space: 1, kind: "ongoing" },
    ]);

    let activeTurn = true;
    const groupInfo = vi.fn((room: number) => Promise.resolve(makeGroupInfo(room)));
    const history = vi.fn(() => Promise.resolve({ chat: [], more: false, oldest: 0, newest: 0 }));

    const prefetcher = createIdlePrefetcher({
      mirror,
      api: {
        agents: { list: () => Promise.resolve([]), info: (id) => Promise.resolve(makeAgentInfo(id)) },
        scopes: { groupInfo },
        chat: { history },
      },
      hasActiveTurn: () => activeTurn,
      idleDelayMs: 200,
      prefetchCooldownMs: 60_000,
      now: () => clock,
    });

    await prefetcher.runNow(sid, 1);
    expect(groupInfo).not.toHaveBeenCalled();

    activeTurn = false;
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
});
