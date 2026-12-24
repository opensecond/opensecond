import { QueryClient } from "@tanstack/react-query";
import { describe, expect, it, vi } from "vitest";
import { createApi, OpenSecondHttp, type Fetch, type GroupInfoResponse, type AgentInfoResponse } from "@/api";
import { createMirrorDb } from "@/mirror";
import { createNodeSqliteAdapter } from "@/mirror/nodeSqliteAdapter";
import { createChatStore } from "@/state/chat";
import { createSqliteDraftStore } from "@/state/drafts";
import { createSyncEngine } from "./syncEngine";

function jsonRes(status: number, body: unknown, headers: Record<string, string> = {}): Response {
  return new Response(body === undefined ? null : JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json", ...headers },
  });
}

function buildHarness(fetchImpl: Fetch, options?: { legacySnapshot?: { raw: string | null } }) {
  const adapter = createNodeSqliteAdapter(":memory:");
  const mirror = createMirrorDb(adapter);
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const http = new OpenSecondHttp({
    baseUrl: () => "https://home.example.com",
    fetch: fetchImpl,
    auth: {
      accessToken: () => Promise.resolve("tok"),
      currentAccess: () => "tok",
      noteResponse: () => undefined,
    },
  });
  const api = createApi(http);
  const chatStore = createChatStore(api);
  const draftStore = createSqliteDraftStore({ mirror, debounceMs: 0 });
  const imageLoads: { path: string; thumbWidth?: number; thumbFormat?: string | null }[] = [];
  const imageLoader = {
    load: vi.fn((path: string, opts?: { thumbWidth?: number; thumbFormat?: "webp" | "jpeg" | null }) => {
      imageLoads.push({ path, thumbWidth: opts?.thumbWidth, thumbFormat: opts?.thumbFormat });
      return Promise.resolve(`/cache/media/${encodeURIComponent(path)}.webp`);
    }),
  };
  let legacyRemoved = false;
  const legacySnapshot = options?.legacySnapshot
    ? {
        read: () => Promise.resolve(options.legacySnapshot!.raw),
        remove: () => {
          legacyRemoved = true;
          options.legacySnapshot!.raw = null;
          return Promise.resolve();
        },
      }
    : undefined;

  const engine = createSyncEngine({
    mirror,
    api,
    queryClient,
    chatStore,
    draftStore: {
      hydrateServer: (sid) => draftStore.hydrateServer(sid),
      clearServerDrafts: (sid) => draftStore.getState().clearServerDrafts(sid),
    },
    imageLoader,
    legacySnapshot,
    isForeground: () => true,
    canNetwork: () => true,
  });

  return {
    adapter,
    mirror,
    api,
    queryClient,
    chatStore,
    draftStore,
    imageLoader,
    imageLoads,
    engine,
    wasLegacyRemoved: () => legacyRemoved,
  };
}

describe("syncEngine (delta sync, fallback, cold hydration, idle prefetch)", () => {
  it("bootstraps since=0, drains hasMore sequentially, applies tombstones, honors 304, and resets while preserving drafts/outbox", async () => {
    const calls: { url: string; ifNoneMatch: string | null }[] = [];
    let phase: "bootstrap" | "not_modified" | "delta" | "reset" = "bootstrap";
    const txSpy: number[] = [];

    const h = buildHarness((url, init) => {
      const headers = new Headers(init.headers);
      calls.push({ url, ifNoneMatch: headers.get("If-None-Match") });
      const parsed = new URL(url);
      const since = Number(parsed.searchParams.get("since"));

      if (phase === "bootstrap") {
        if (since === 0) {
          txSpy.push(0);
          return Promise.resolve(
            jsonRes(
              200,
              {
                seq: 10,
                hasMore: true,
                spaces: [{ id: 1, name: "Personal", kind: "personal", personal: true, createdAt: "2026-12-24T10:00:00Z" }],
                rooms: [
                  { id: 1, name: "Main", active: true, busy: false, project: false, unread: 1, space: 1, kind: "ongoing" },
                  { id: 2, name: "Design", active: true, busy: false, project: false, unread: 0, space: 1, kind: "ongoing" },
                ],
                messagesByRoom: {
                  "1": [{ id: 100, text: "page 1", mine: false, at: "2026-12-24T10:00:00Z", time: "1m" }],
                },
              },
              { ETag: 'W/"sync-10"' },
            ),
          );
        }
        txSpy.push(since);
        return Promise.resolve(
          jsonRes(
            200,
            {
              seq: 20,
              hasMore: false,
              agents: [{ id: "main", name: "Core", enabled: true, homeSpace: 1, principal: "owner" }],
              messagesByRoom: {
                "1": [{ id: 101, text: "page 2", mine: true, at: "2026-12-24T10:01:00Z", time: "now" }],
              },
            },
            { ETag: 'W/"sync-20"' },
          ),
        );
      }

      if (phase === "not_modified") {
        return Promise.resolve(new Response(null, { status: 304, headers: { ETag: 'W/"sync-20"' } }));
      }

      if (phase === "delta") {
        return Promise.resolve(
          jsonRes(
            200,
            {
              seq: 25,
              hasMore: false,
              tombstones: [{ entityKind: "room", entityId: "2", seq: 25 }],
            },
            { ETag: 'W/"sync-25"' },
          ),
        );
      }

      // reset: true
      return Promise.resolve(
        jsonRes(
          200,
          {
            seq: 100,
            reset: true,
            hasMore: false,
            rooms: [{ id: 5, name: "Fresh Room", active: true, busy: false, project: false, unread: 0, space: 1, kind: "ongoing" }],
          },
          { ETag: 'W/"sync-100"' },
        ),
      );
    });

    const sid = "machine:alpha";
    await h.engine.syncNow(sid, { activeRoomId: 1, triggerPrefetch: false });
    expect(txSpy).toEqual([0, 10]);
    expect(h.mirror.getSyncMeta(sid)?.lastSeq).toBe(20);
    expect(h.mirror.listRooms(sid)).toHaveLength(2);
    expect(h.mirror.listMessages(sid, 1).map((m) => m.id)).toEqual([100, 101]);

    // 304 Not Modified passes If-None-Match.
    phase = "not_modified";
    await h.engine.syncNow(sid, { activeRoomId: 1, triggerPrefetch: false });
    expect(calls.at(-1)?.ifNoneMatch).toBe('W/"sync-20"');
    expect(h.mirror.getSyncMeta(sid)?.lastSeq).toBe(20);

    // Tombstone deletes room 2.
    phase = "delta";
    await h.engine.syncNow(sid, { activeRoomId: 1, triggerPrefetch: false });
    expect(h.mirror.listRooms(sid).map((r) => r.id)).toEqual([1]);

    // Preserve local draft and pending outbox across reset: true.
    h.mirror.upsertDraft(sid, 1, { text: "Keep me on reset", quotes: [], attachments: [] });
    h.mirror.enqueueOutbox(sid, { clientId: "pending-reset", kind: "send_message", roomId: 1, payload: { text: "still queued" } });

    phase = "reset";
    await h.engine.syncNow(sid, { activeRoomId: 5, triggerPrefetch: false });
    expect(h.mirror.getSyncMeta(sid)?.lastSeq).toBe(100);
    expect(h.mirror.listRooms(sid).map((r) => r.id)).toEqual([5]);
    expect(h.mirror.getDraft(sid, 1)?.text).toBe("Keep me on reset");
    expect(h.mirror.listOutbox(sid).map((o) => o.clientId)).toEqual(["pending-reset"]);

    h.engine.dispose();
    h.adapter.closeSync();
  });

  it.each([404, 405])("gracefully falls back to /api/state + /api/history on %i and does not spam /api/sync", async (status) => {
    let syncHits = 0;
    const h = buildHarness((url) => {
      const path = new URL(url).pathname;
      if (path === "/api/sync") {
        syncHits += 1;
        return Promise.resolve(jsonRes(status, { error: "not implemented" }));
      }
      if (path === "/api/state") {
        return Promise.resolve(
          jsonRes(200, {
            on: true,
            room: 7,
            busy: false,
            unread: false,
            earlier: false,
            rooms: [{ id: 7, name: "Fallback Room", active: true, busy: false, project: false, unread: 0, space: 1, kind: "ongoing" }],
            agents: [{ id: "main", name: "Core", enabled: true, homeSpace: 1, principal: "owner" }],
            chat: [{ id: 70, text: "From legacy state", mine: false, at: "2026-12-24T10:00:00Z", time: "1m" }],
          }),
        );
      }
      if (path === "/api/spaces") {
        return Promise.resolve(
          jsonRes(200, { spaces: [{ id: 1, name: "Personal", kind: "personal", personal: true, createdAt: "2026-12-24T10:00:00Z" }] }),
        );
      }
      if (path === "/api/agents") {
        return Promise.resolve(jsonRes(200, { agents: [{ id: "main", name: "Core", enabled: true, homeSpace: 1, principal: "owner" }] }));
      }
      if (path === "/api/history") {
        return Promise.resolve(
          jsonRes(200, {
            chat: [{ id: 71, text: "Caught up via history", mine: true, at: "2026-12-24T10:01:00Z", time: "now" }],
            earlier: false,
          }),
        );
      }
      return Promise.resolve(jsonRes(404, {}));
    });

    const sid = "machine:legacy";
    await h.engine.syncNow(sid, { activeRoomId: 7, triggerPrefetch: false });
    await h.engine.syncNow(sid, { activeRoomId: 7, triggerPrefetch: false });

    expect(syncHits).toBe(1);
    expect(h.engine.mirrorStore.getState().syncSupported).toBe(false);
    expect(h.mirror.listRooms(sid).map((r) => r.name)).toEqual(["Fallback Room"]);
    expect(h.mirror.listMessages(sid, 7).map((m) => m.id)).toEqual([70, 71]);
    expect(h.mirror.listSpaces(sid).map((s) => s.name)).toEqual(["Personal"]);

    h.engine.dispose();
    h.adapter.closeSync();
  });

  it("hydrates cold state synchronously, migrates legacy snapshot once, and prefetches Agent Info, Group Info, and top 5 rooms + WebP thumbs", async () => {
    const legacy = {
      raw: JSON.stringify({
        version: 1,
        server: "legacy",
        state: {
          on: true,
          room: 1,
          busy: false,
          unread: false,
          earlier: false,
          rooms: [{ id: 1, name: "Migrated Room", active: true, busy: false, project: false, unread: 0, space: 1, kind: "ongoing" }],
          chat: [{ id: 10, text: "From old json", mine: false, at: "2026-12-24T09:00:00Z", time: "5m" }],
        },
        etag: 'W/"old-1"',
        rooms: [],
      }),
    };

    const agentInfo: AgentInfoResponse = {
      id: "main",
      name: "Core",
      role: "Coordinator",
      instructions: "Help out",
      homeSpaceId: 1,
      homeSpaceName: "Personal",
      principal: "owner",
      principalKind: "internal_specialist",
      active: true,
      availabilityStatus: "active",
      dmRoomId: 1,
      notifications: "all",
      counts: { media: 0, memory: 0, starred: 0, threads: 0 },
      appsTools: { count: 0, items: [] },
      approvalsLimits: {
        escalationPolicy: "direct_owner",
        exemptionsCount: 0,
        maxConcurrentThreads: 4,
        pendingApprovals: 0,
        summary: "Default",
        workerShell: true,
      },
      modelCompute: { brain: null, defaultModel: "claude-sonnet", defaultProvider: "claude", label: "claude-sonnet" },
      monthlyLimit: { brake: "ok", limitCents: null, periodMonth: "2026-12", reservedCents: 0, spentCents: 0, utilizationPct: null },
      groupsInCommon: [],
      availableGroups: [],
    };
    const groupInfo: GroupInfoResponse = {
      room: 1,
      name: "Migrated Room",
      kind: "ongoing",
      visibility: "public",
      spaceId: 1,
      spaceName: "Personal",
      archived: false,
      starred: false,
      muted: false,
      notifications: { room: 1, effectiveMode: "all", notifications: { mode: "all" } },
      groupBrief: "Brief from prefetch",
      groupBriefVersion: 2,
      groupBriefUpdatedBy: "owner",
      leadAgentId: "main",
      members: [
        {
          agentId: "main",
          name: "Core",
          availabilityStatus: "active",
          homeSpaceId: 1,
          homeSpaceName: "Personal",
          isGuest: false,
          isLead: true,
          joinedAt: "2026-12-24T09:00:00Z",
          mode: "active",
          principalKind: "internal_specialist",
          scopeRole: "member",
          sharePastMessages: true,
        },
      ],
      agentCount: 1,
      guestCount: 0,
      memberCount: 2,
      counts: { appsTools: 0, media: 1, pinned: 0, threads: 0 },
    };

    const h = buildHarness(
      (url) => {
        const path = new URL(url).pathname;
        if (path === "/api/agents")
          return Promise.resolve(jsonRes(200, { agents: [{ id: "main", name: "Core", enabled: true, homeSpace: 1, principal: "owner" }] }));
        if (path === "/api/agents/main/info") return Promise.resolve(jsonRes(200, agentInfo));
        if (path === "/api/rooms/1/info") return Promise.resolve(jsonRes(200, groupInfo));
        if (path === "/api/history") {
          return Promise.resolve(
            jsonRes(200, {
              chat: [
                {
                  id: 11,
                  text: "Photo attached",
                  mine: false,
                  at: "2026-12-24T09:05:00Z",
                  time: "now",
                  files: [{ name: "shot.png", url: "/uploads/shot.png", kind: "image" }],
                },
              ],
            }),
          );
        }
        return Promise.resolve(jsonRes(404, {}));
      },
      { legacySnapshot: legacy },
    );

    const sid = "machine:cold";
    expect(await h.engine.migrateLegacySnapshotIfPresent(sid, 1)).toBe(true);
    expect(h.wasLegacyRemoved()).toBe(true);
    expect(h.mirror.listRooms(sid).map((r) => r.name)).toEqual(["Migrated Room"]);

    await h.engine.idlePrefetch.runNow(sid, 1);

    // 0 ms synchronous seeding for Agent Info, Group Info, and active room state.
    expect(h.engine.seedAgentInfo("main", sid)?.role).toBe("Coordinator");
    expect(h.engine.seedGroupInfo(1, sid)?.groupBrief).toBe("Brief from prefetch");
    expect(h.mirror.listRoomMembers(sid, 1)).toHaveLength(1);
    expect(h.imageLoads).toEqual([{ path: "/uploads/shot.png", thumbWidth: 400, thumbFormat: "webp" }]);

    // Cold hydrate on a fresh engine reading the exact same SQLite DB.
    h.engine.dispose();
    const secondEngine = createSyncEngine({
      mirror: h.mirror,
      api: h.api,
      queryClient: new QueryClient(),
      chatStore: createChatStore(h.api),
      draftStore: {
        hydrateServer: (sid) => h.draftStore.hydrateServer(sid),
        clearServerDrafts: (sid) => h.draftStore.getState().clearServerDrafts(sid),
      },
    });
    secondEngine.hydrateSync(sid, 1);
    expect(secondEngine.seedState(1, sid)?.state.chat.map((m) => m.id)).toEqual([10, 11]);
    expect(secondEngine.seedGroupInfo(1, sid)?.groupBriefVersion).toBe(2);
    expect(secondEngine.seedAgentInfo("main", sid)?.instructions).toBe("Help out");

    secondEngine.dispose();
    h.adapter.closeSync();
  });
});
