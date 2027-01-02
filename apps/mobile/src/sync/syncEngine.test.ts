import { QueryClient } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createApi, OpenSecondHttp, type Fetch, type GroupInfoResponse, type AgentInfoResponse, type OpenSecondState } from "@/api";
import { createMirrorDb } from "@/mirror";
import { createNodeSqliteAdapter } from "@/mirror/nodeSqliteAdapter";
import { createChatStore } from "@/state/chat";
import { createSqliteDraftStore, selectDraftText } from "@/state/drafts";
import { queryKeys } from "@/state/query";
import { createSyncEngine } from "./syncEngine";
import type { PreHydrationStorageAdapter } from "./pushPreHydration";

function jsonRes(status: number, body: unknown, headers: Record<string, string> = {}): Response {
  return new Response(body === undefined ? null : JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json", ...headers },
  });
}

function buildHarness(
  fetchImpl: Fetch,
  options?: {
    legacySnapshot?: { raw: string | null };
    pushPreHydrationStorage?: PreHydrationStorageAdapter;
    supportsZstdDictV1?: () => boolean;
    debounceMs?: number;
    canNetwork?: () => boolean;
    isDeviceOffline?: () => boolean;
    isCellular?: () => boolean;
    isSlowConnection?: () => boolean;
    hasActiveTurn?: () => boolean;
    hasPendingSend?: () => boolean;
    isRoomLiveFollowing?: (roomId: number) => boolean;
  },
) {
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
  const draftStore = createSqliteDraftStore({ mirror, debounceMs: options?.debounceMs ?? 0 });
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
      clearDraft: (sid, roomId) => draftStore.getState().clearDraft(sid, roomId),
      clearServerDrafts: (sid) => draftStore.getState().clearServerDrafts(sid),
    },
    imageLoader,
    legacySnapshot,
    pushPreHydrationStorage: options?.pushPreHydrationStorage,
    supportsZstdDictV1: options?.supportsZstdDictV1,
    isForeground: () => true,
    canNetwork: options?.canNetwork ?? (() => true),
    isDeviceOffline: options?.isDeviceOffline,
    isCellular: options?.isCellular,
    isSlowConnection: options?.isSlowConnection,
    hasActiveTurn: options?.hasActiveTurn,
    hasPendingSend: options?.hasPendingSend,
    isRoomLiveFollowing: options?.isRoomLiveFollowing,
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
  afterEach(() => {
    vi.useRealTimers();
  });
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
    expect(h.imageLoads).toEqual([{ path: "/uploads/shot.png", thumbWidth: 480, thumbFormat: "webp" }]);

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

  it("keeps optimistic id < 0 out of chatStore and seedState while projecting pendingByRoom, failure, retry, and client_id reconciliation", async () => {
    let talkCalls = 0;
    let mode: "fail" | "succeed_with_id" = "fail";
    let canSend = false;

    const h = buildHarness(
      (url) => {
        if (new URL(url).pathname === "/api/talk") {
          talkCalls += 1;
          if (mode === "fail") {
            return Promise.resolve(jsonRes(400, { error: "bad payload" }));
          }
          return Promise.resolve(jsonRes(200, { ok: true, started: true, id: 600 }));
        }
        return Promise.resolve(jsonRes(404, {}));
      },
      { canNetwork: () => canSend },
    );

    const sid = "machine:opt";
    h.mirror.upsertRooms(sid, [{ id: 1, name: "Main", active: true, busy: false, needs: 0, project: null, unread: 0, space: 1 }]);
    h.mirror.upsertMessages(sid, 1, [
      { id: 500, text: "Earlier", mine: false, at: "2026-12-24T10:00:00Z", time: "1m" },
      { id: 501, text: "Latest", mine: true, at: "2026-12-24T10:01:00Z", time: "now" },
    ]);
    h.engine.hydrateSync(sid, 1);

    const sent = h.engine.outbox.enqueueSendMessage(sid, { roomId: 1, text: "In flight", files: [], quotes: [] });
    expect(sent.optimisticMessage.id).toBeLessThan(0);

    // publishFromMirror and projectOpenSecondState never leak negative ids or duplicate committed history.
    h.engine.hydrateSync(sid, 1);
    expect(h.chatStore.getState().chats[1]?.map((m) => m.id)).toEqual([500, 501]);
    expect(h.engine.seedState(1, sid)?.state.chat.map((m) => m.id)).toEqual([500, 501]);
    expect(h.engine.mirrorStore.getState().pendingByRoom[1]).toMatchObject({
      text: "In flight",
      after: 501,
      failed: false,
      note: null,
    });
    expect(h.engine.mirrorStore.getState().pendingClientIdByRoom[1]).toBe(sent.clientId);

    // Non-retryable failure marks pending failed with a user-visible note.
    canSend = true;
    await h.engine.outbox.drain(sid);
    expect(talkCalls).toBe(1);
    expect(h.engine.mirrorStore.getState().pendingByRoom[1]).toMatchObject({
      text: "In flight",
      failed: true,
    });
    expect(h.engine.mirrorStore.getState().pendingByRoom[1]?.note).toContain("bad payload");

    // retryItem clears failed and reconciles atomically by client_id on ACK with id.
    mode = "succeed_with_id";
    h.engine.outbox.retryItem(sid, sent.clientId);
    await vi.waitFor(() => {
      expect(talkCalls).toBe(2);
      expect(h.engine.mirrorStore.getState().pendingByRoom[1]).toBeUndefined();
    });
    expect(h.engine.mirrorStore.getState().pendingClientIdByRoom[1]).toBeUndefined();
    expect(h.chatStore.getState().chats[1]?.map((m) => m.id)).toEqual([500, 501, 600]);
    expect(h.mirror.listOutbox(sid)).toEqual([]);

    h.engine.dispose();
    h.adapter.closeSync();
  });

  it("handles pre-Wave-2A /api/talk responses without id, ignores stale duplicate text, and clears on new echo", async () => {
    let liveFollowing = false;
    let talkCalls = 0;

    const h = buildHarness(
      (url) => {
        if (new URL(url).pathname === "/api/talk") {
          talkCalls += 1;
          return Promise.resolve(jsonRes(200, { ok: true, started: true }));
        }
        return Promise.resolve(jsonRes(404, {}));
      },
      { isRoomLiveFollowing: () => liveFollowing },
    );

    const invalidateSpy = vi.spyOn(h.queryClient, "invalidateQueries");
    const sid = "machine:pre2a";
    h.mirror.upsertRooms(sid, [{ id: 1, name: "Main", active: true, busy: false, needs: 0, project: null, unread: 0, space: 1 }]);
    h.mirror.upsertMessages(sid, 1, [{ id: 400, text: "Ping", mine: true, at: "2026-12-24T10:00:00Z", time: "1m" }]);
    h.engine.hydrateSync(sid, 1);

    h.engine.outbox.enqueueSendMessage(sid, { roomId: 1, text: "Ping", files: [], quotes: [] });
    await h.engine.outbox.drain(sid);
    await vi.waitFor(() => {
      expect(h.mirror.listOutbox(sid)).toEqual([]);
    });
    expect(talkCalls).toBe(1);
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: queryKeys.state(1) });
    // Optimistic row remains visible awaiting echo.
    expect(h.engine.mirrorStore.getState().pendingByRoom[1]).toMatchObject({ text: "Ping", failed: false, note: null });

    // Re-upserting the already-known message id 400 with identical text must NOT clear the in-flight send.
    h.mirror.upsertMessages(sid, 1, [{ id: 400, text: "Ping", mine: true, at: "2026-12-24T10:00:00Z", time: "1m" }]);
    expect(h.engine.mirrorStore.getState().pendingByRoom[1]?.text).toBe("Ping");

    // A genuinely new server echo without clientId removes the temp row and clears pendingByRoom.
    h.mirror.upsertMessages(sid, 1, [{ id: 401, text: "Ping", mine: true, at: "2026-12-24T10:01:00Z", time: "now" }]);
    expect(h.engine.mirrorStore.getState().pendingByRoom[1]).toBeUndefined();
    expect(h.engine.mirrorStore.getState().pendingClientIdByRoom[1]).toBeUndefined();
    expect(h.mirror.listMessages(sid, 1).map((m) => m.id)).toEqual([400, 401]);

    // When room live stream is connected, pre-Wave-2A send does not trigger an extra state invalidation.
    invalidateSpy.mockClear();
    liveFollowing = true;
    h.engine.outbox.enqueueSendMessage(sid, { roomId: 1, text: "Live ping", files: [], quotes: [] });
    await h.engine.outbox.drain(sid);
    await vi.waitFor(() => {
      expect(h.mirror.listOutbox(sid)).toEqual([]);
    });
    expect(invalidateSpy).not.toHaveBeenCalled();

    h.engine.dispose();
    h.adapter.closeSync();
  });

  it("discards both outbox and temp id < 0 rows on queued or !started /api/talk replies and invalidates when not live", async () => {
    let responseBody: Record<string, unknown> = { ok: true, started: false, queued: 17 };
    const h = buildHarness(
      (url) => {
        if (new URL(url).pathname === "/api/talk") {
          return Promise.resolve(jsonRes(200, responseBody));
        }
        return Promise.resolve(jsonRes(404, {}));
      },
      { isRoomLiveFollowing: () => false },
    );
    const invalidateSpy = vi.spyOn(h.queryClient, "invalidateQueries");
    const sid = "machine:queued";
    h.mirror.upsertRooms(sid, [{ id: 3, name: "Busy", active: true, busy: true, needs: 0, project: null, unread: 0, space: 1 }]);
    h.engine.hydrateSync(sid, 3);

    h.engine.outbox.enqueueSendMessage(sid, { roomId: 3, text: "Queue me", files: [], quotes: [] });
    await h.engine.outbox.drain(sid);
    await vi.waitFor(() => {
      expect(h.engine.mirrorStore.getState().pendingByRoom[3]).toBeUndefined();
    });
    expect(h.mirror.listOutbox(sid)).toEqual([]);
    expect(h.mirror.listMessages(sid, 3)).toEqual([]);
    expect(h.engine.mirrorStore.getState().pendingClientIdByRoom[3]).toBeUndefined();
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: queryKeys.state(3) });

    // Also discards when !started and no id/queued field.
    invalidateSpy.mockClear();
    responseBody = { ok: true, started: false };
    h.engine.outbox.enqueueSendMessage(sid, { roomId: 3, text: "Not started", files: [], quotes: [] });
    await h.engine.outbox.drain(sid);
    await vi.waitFor(() => {
      expect(h.engine.mirrorStore.getState().pendingByRoom[3]).toBeUndefined();
    });
    expect(h.mirror.listOutbox(sid)).toEqual([]);
    expect(h.mirror.listMessages(sid, 3)).toEqual([]);
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: queryKeys.state(3) });

    h.engine.dispose();
    h.adapter.closeSync();
  });

  it("prevents a debounced draft write from resurrecting after enqueueSendMessage and clearDraft", async () => {
    vi.useFakeTimers();
    const h = buildHarness(() => Promise.resolve(jsonRes(200, { ok: true, started: true, id: 900 })), {
      debounceMs: 150,
      canNetwork: () => false,
    });
    const sid = "machine:draft-race";
    h.mirror.upsertRooms(sid, [{ id: 2, name: "Notes", active: true, busy: false, needs: 0, project: null, unread: 0, space: 1 }]);
    h.engine.hydrateSync(sid, 2);

    // Debounced write is armed but not yet committed to SQLite.
    h.draftStore.getState().setDraftText(sid, 2, "Pending text");
    expect(h.mirror.getDraft(sid, 2)).toBeNull();

    // Send enqueues atomically and clears draft (even before debounce fires).
    h.engine.outbox.enqueueSendMessage(sid, { roomId: 2, text: "Pending text", files: [], quotes: [] });
    h.draftStore.getState().clearDraft(sid, 2);

    // Advance well past debounce and flush: draft must stay deleted.
    await vi.advanceTimersByTimeAsync(500);
    await h.draftStore.flush();
    expect(h.mirror.getDraft(sid, 2)).toBeNull();
    expect(selectDraftText(sid, 2)(h.draftStore.getState())).toBe("");

    h.engine.dispose();
    h.adapter.closeSync();
  });

  it("labels pending outbox messages as Waiting for internet while offline and flushes when back online", async () => {
    let deviceOffline = false;
    let talkCalls = 0;
    const h = buildHarness(
      (url) => {
        if (new URL(url).pathname === "/api/talk") {
          talkCalls += 1;
          if (deviceOffline) return Promise.reject(new TypeError("Network request failed"));
          return Promise.resolve(jsonRes(200, { ok: true, started: true, id: 777 }));
        }
        return Promise.resolve(jsonRes(404, {}));
      },
      {
        canNetwork: () => !deviceOffline,
        isDeviceOffline: () => deviceOffline,
      },
    );
    const sid = "machine:offline-label";
    h.mirror.upsertRooms(sid, [{ id: 1, name: "Main", active: true, busy: false, needs: 0, project: null, unread: 0, space: 1 }]);
    h.engine.hydrateSync(sid, 1);

    // Queue while offline -> shows "Waiting for internet…" (never "Can't reach OpenSecond").
    deviceOffline = true;
    h.engine.outbox.enqueueSendMessage(sid, { roomId: 1, text: "Queued offline", files: [], quotes: [] });
    h.engine.onConnectivityChanged();
    expect(h.engine.mirrorStore.getState().pendingByRoom[1]).toMatchObject({
      text: "Queued offline",
      failed: false,
      note: "Waiting for internet…",
    });
    expect(talkCalls).toBe(0);

    // Even an item with an existing retry error switches to "Waiting for internet…" when device goes offline.
    const item = h.mirror.listOutbox(sid)[0]!;
    h.mirror.markOutboxRetry(sid, item.clientId, {
      error: "Can't reach OpenSecond",
      nextRetryAt: new Date(Date.now() + 30_000).toISOString(),
      failed: false,
    });
    h.engine.onConnectivityChanged();
    expect(h.engine.mirrorStore.getState().pendingByRoom[1]?.note).toBe("Waiting for internet…");

    // Internet returns -> backoff resets, message sends immediately, outbox clears.
    deviceOffline = false;
    h.engine.onConnectivityChanged();
    await vi.waitFor(() => {
      expect(h.mirror.listOutbox(sid)).toEqual([]);
      expect(h.mirror.listMessages(sid, 1).some((m) => m.id === 777)).toBe(true);
    });
    expect(talkCalls).toBe(1);

    h.engine.dispose();
    h.adapter.closeSync();
  });

  it("updates rooms already held in chatStore on /api/sync deltas and idlePrefetch, and hydrates prefetched rooms at 0 ms", async () => {
    let phase: "bootstrap" | "delta" = "bootstrap";
    const historyHits: number[] = [];
    const h = buildHarness((url) => {
      const parsed = new URL(url);
      if (parsed.pathname === "/api/sync") {
        if (phase === "bootstrap") {
          return Promise.resolve(
            jsonRes(
              200,
              {
                seq: 1,
                hasMore: false,
                rooms: [
                  {
                    id: 1,
                    name: "Main",
                    active: true,
                    busy: false,
                    needs: 0,
                    project: null,
                    unread: 0,
                    space: 1,
                    kind: "ongoing",
                    lastId: 10,
                  },
                  {
                    id: 2,
                    name: "Ops",
                    active: true,
                    busy: false,
                    needs: 0,
                    project: null,
                    unread: 0,
                    space: 1,
                    kind: "ongoing",
                    lastId: 20,
                  },
                  {
                    id: 3,
                    name: "Design",
                    active: true,
                    busy: false,
                    needs: 0,
                    project: null,
                    unread: 0,
                    space: 1,
                    kind: "ongoing",
                    lastId: 30,
                  },
                ],
                messagesByRoom: {
                  "1": [{ id: 10, text: "Main hello", mine: false, at: "2026-12-25T10:00:00Z", time: "1m" }],
                  "2": [{ id: 20, text: "Ops v1", mine: false, at: "2026-12-25T10:01:00Z", time: "1m" }],
                },
              },
              { ETag: 'W/"sync-1"' },
            ),
          );
        }
        return Promise.resolve(
          jsonRes(
            200,
            {
              seq: 2,
              hasMore: false,
              rooms: [
                {
                  id: 2,
                  name: "Ops",
                  active: true,
                  busy: false,
                  needs: 0,
                  project: null,
                  unread: 1,
                  space: 1,
                  kind: "ongoing",
                  lastId: 21,
                },
              ],
              messagesByRoom: {
                "2": [{ id: 21, text: "Ops delta", mine: false, at: "2026-12-25T10:02:00Z", time: "now" }],
              },
            },
            { ETag: 'W/"sync-2"' },
          ),
        );
      }
      if (parsed.pathname === "/api/history") {
        const room = Number(parsed.searchParams.get("room"));
        historyHits.push(room);
        if (room === 3) {
          return Promise.resolve(
            jsonRes(200, { chat: [{ id: 30, text: "Design prefetched", mine: false, at: "2026-12-25T10:03:00Z", time: "now" }] }),
          );
        }
        return Promise.resolve(jsonRes(200, { chat: [] }));
      }
      return Promise.resolve(jsonRes(404, {}));
    });

    const sid = "machine:delta-held";
    await h.engine.syncNow(sid, { activeRoomId: 1, triggerPrefetch: false });
    // User visits room 2 so it is held in chatStore, then switches back to active room 1.
    expect(h.engine.hydrateRoom(2, sid)?.messages.map((m) => m.id)).toEqual([20]);
    h.engine.setActiveRoomId(1);

    // /api/sync delta brings message 21 for room 2 while activeRoomId is 1.
    phase = "delta";
    await h.engine.syncNow(sid, { activeRoomId: 1, triggerPrefetch: false });
    expect(h.chatStore.getState().chats[2]?.map((m) => m.id)).toEqual([20, 21]);

    // idlePrefetch warms room 3 (not yet held in chatStore), then opening room 3 reads from SQLite at 0 ms.
    expect(h.chatStore.getState().chats[3]).toBeUndefined();
    await h.engine.idlePrefetch.runNow(sid, 1);
    expect(historyHits).toEqual([3]);
    expect(h.engine.readCachedRoomChat(3, sid)?.messages.map((m) => m.id)).toEqual([30]);
    expect(h.engine.hydrateRoom(3, sid)?.messages.map((m) => m.id)).toEqual([30]);

    // Repeat run issues 0 redundant /api/history fetches because rooms 1, 2, 3 are all fresh.
    historyHits.length = 0;
    h.engine.idlePrefetch.resetCooldown(sid);
    await h.engine.idlePrefetch.runNow(sid, 1);
    expect(historyHits).toEqual([]);

    h.engine.dispose();
    h.adapter.closeSync();
  });

  it("idlePrefetch warms active room, top channels/DMs, and task threads beyond top 5, skips archived/fresh rooms, and honors abort", async () => {
    const fetchedRooms: number[] = [];
    const abortController = new AbortController();
    let abortAfterRoom: number | null = null;

    const h = buildHarness((url) => {
      const parsed = new URL(url);
      if (parsed.pathname === "/api/agents") return Promise.resolve(jsonRes(200, { agents: [] }));
      if (parsed.pathname === "/api/history") {
        const room = Number(parsed.searchParams.get("room"));
        fetchedRooms.push(room);
        if (abortAfterRoom !== null && fetchedRooms.length >= abortAfterRoom) {
          abortController.abort();
        }
        return Promise.resolve(
          jsonRes(200, {
            chat: [{ id: room * 100 + 1, text: `msg-${room}`, mine: false, at: "2026-12-25T10:10:00Z", time: "now" }],
          }),
        );
      }
      return Promise.resolve(jsonRes(404, {}));
    });

    const sid = "machine:prefetch-coverage";
    const rooms = [
      // 7 active non-thread channels/DMs (beyond top 5).
      ...Array.from({ length: 7 }, (_, i) => ({
        id: i + 1,
        name: `Channel ${i + 1}`,
        active: true,
        busy: false,
        needs: 0,
        project: null,
        unread: 0,
        space: 1,
        kind: "ongoing" as const,
        lastId: (i + 1) * 100 + 1,
        lastAt: `2026-12-25T10:0${6 - i}:00Z`,
      })),
      // Task thread room in rooms table (id=20).
      {
        id: 20,
        name: "Bounded Task Thread",
        active: true,
        busy: false,
        needs: 0,
        project: null,
        unread: 0,
        space: 1,
        kind: "bounded" as const,
        parent: 1,
        task: 9,
        lastId: 2001,
        lastAt: "2026-12-25T10:08:00Z",
      },
      // Archived room (id=99) must be skipped.
      {
        id: 99,
        name: "Archived",
        active: false,
        busy: false,
        needs: 0,
        project: null,
        unread: 0,
        space: 1,
        kind: "ongoing" as const,
        lastId: 9901,
        lastAt: "2026-12-25T10:09:00Z",
      },
    ];
    h.mirror.upsertRooms(sid, rooms);
    // Task thread present only in threads table (id=30, e.g., pre-delta server) + archived thread (id=31).
    h.mirror.upsertThreads(sid, [
      {
        id: 30,
        handle: "thread-30",
        title: "Thread only in threads table",
        spaceId: 1,
        channelId: 1,
        status: "working",
        activity: "idle",
        threadGroup: "working",
        threadState: "running",
        surface: "default",
        statusLabel: "Working",
        statusSummary: "",
        unread: 0,
        replies: 1,
        lastAt: "2026-12-25T10:07:30Z",
        createdAt: "2026-12-25T10:00:00Z",
        updatedAt: "2026-12-25T10:07:30Z",
      },
      {
        id: 31,
        handle: "thread-31",
        title: "Archived thread",
        spaceId: 1,
        channelId: 1,
        status: "archived",
        activity: "idle",
        threadGroup: "resolved",
        threadState: "done",
        surface: "default",
        statusLabel: "Archived",
        statusSummary: "",
        unread: 0,
        replies: 1,
        lastAt: "2026-12-25T10:09:30Z",
        createdAt: "2026-12-25T10:00:00Z",
        updatedAt: "2026-12-25T10:09:30Z",
      },
    ]);

    await h.engine.idlePrefetch.runNow(sid, 1);
    expect(fetchedRooms).toContain(1);
    expect(fetchedRooms).toContain(6);
    expect(fetchedRooms).toContain(7);
    expect(fetchedRooms).toContain(20);
    expect(fetchedRooms).toContain(30);
    expect(fetchedRooms).not.toContain(99);
    expect(fetchedRooms).not.toContain(31);
    // Tier 1 order starts with active room 1 before Tier 2 task threads.
    expect(fetchedRooms[0]).toBe(1);

    // Repeat run issues 0 redundant requests because every cached room and thread is now fresh.
    fetchedRooms.length = 0;
    h.engine.idlePrefetch.resetCooldown(sid);
    await h.engine.idlePrefetch.runNow(sid, 1);
    expect(fetchedRooms).toEqual([]);

    // Abort mid-run stops remaining history fetches.
    h.mirror.upsertRooms(sid, [
      ...Array.from({ length: 6 }, (_, i) => ({
        id: 200 + i,
        name: `Abort Ch ${i}`,
        active: true,
        busy: false,
        needs: 0,
        project: null,
        unread: 0,
        space: 1,
        kind: "ongoing" as const,
        lastId: 5000 + i,
        lastAt: `2026-12-25T11:0${i}:00Z`,
      })),
    ]);
    abortAfterRoom = 2;
    fetchedRooms.length = 0;
    h.engine.idlePrefetch.resetCooldown(sid);
    await h.engine.idlePrefetch.runNow(sid, 200, abortController.signal);
    expect(fetchedRooms.length).toBeLessThan(6);

    h.engine.dispose();
    h.adapter.closeSync();
  });

  it("performs 2-phase /api/sync bootstrap and preserves baseEnvelope and live fields across delta sync and syncRoomState", async () => {
    const syncRequests: { since: string | null; rooms: string | null; roomsLimit: string | null; messagesPerRoom: string | null }[] = [];
    let stateHits = 0;

    const h = buildHarness((url) => {
      const parsed = new URL(url);
      if (parsed.pathname === "/api/state") {
        stateHits += 1;
        return Promise.resolve(jsonRes(500, { error: "should not call /api/state" }));
      }
      if (parsed.pathname === "/api/sync") {
        syncRequests.push({
          since: parsed.searchParams.get("since"),
          rooms: parsed.searchParams.get("rooms"),
          roomsLimit: parsed.searchParams.get("roomsLimit"),
          messagesPerRoom: parsed.searchParams.get("messagesPerRoom"),
        });
        if (parsed.searchParams.get("roomsLimit") === "8") {
          return Promise.resolve(
            jsonRes(
              200,
              {
                seq: 10,
                hasMore: false,
                rooms: [
                  {
                    id: 1,
                    name: "Main",
                    active: true,
                    busy: false,
                    needs: 0,
                    project: null,
                    unread: 0,
                    space: 1,
                    lastId: 100,
                    lastAt: "2026-12-25T10:00:00Z",
                  },
                  {
                    id: 2,
                    name: "Second",
                    active: true,
                    busy: false,
                    needs: 0,
                    project: null,
                    unread: 0,
                    space: 1,
                    lastId: 200,
                    lastAt: "2026-12-25T09:50:00Z",
                  },
                ],
                messagesByRoom: {
                  "1": [{ id: 100, text: "Stage 1 msg", mine: false, at: "2026-12-25T10:00:00Z", time: "10:00" }],
                },
              },
              { ETag: 'W/"sync-10"' },
            ),
          );
        }
        return Promise.resolve(
          jsonRes(200, {
            seq: 10,
            hasMore: false,
            messagesByRoom: {
              "2": [{ id: 200, text: "Stage 2 msg", mine: false, at: "2026-12-25T09:50:00Z", time: "9:50" }],
            },
          }),
        );
      }
      return Promise.resolve(jsonRes(404, {}));
    });

    const sid = "machine:two-phase";
    await h.engine.syncNow(sid, { activeRoomId: 1, triggerPrefetch: false });
    expect(syncRequests[0]).toEqual({ since: "0", rooms: "1", roomsLimit: "8", messagesPerRoom: "25" });
    expect(h.mirror.listMessages(sid, 1).map((m) => m.id)).toEqual([100]);
    expect(h.mirror.getRoom(sid, 1)?.hasEarlier).toBe(false);
    expect(h.mirror.listMessages(sid, 2)).toEqual([]);

    // Seed workspace and live fields from /api/state before Stage 2 / delta sync / syncRoomState.
    const liveState = {
      on: true,
      room: 1,
      busy: true,
      unread: false,
      earlier: false,
      pending: 0,
      live: { text: "Drafting", doing: "Working", steps: [], turn: 9 },
      chat: [{ id: 100, text: "Stage 1 msg", mine: false, at: "2026-12-25T10:00:00Z", time: "10:00" }],
      rooms: [
        {
          id: 1,
          name: "Main",
          active: true,
          busy: true,
          doing: "Working",
          working: [{ id: "main", name: "Core", doing: "Working" }],
          needs: 0,
          project: null,
          unread: 0,
          space: 1,
          lastId: 100,
          lastAt: "2026-12-25T10:00:00Z",
        },
        {
          id: 2,
          name: "Second",
          active: true,
          busy: false,
          needs: 0,
          project: null,
          unread: 0,
          space: 1,
          lastId: 200,
          lastAt: "2026-12-25T09:50:00Z",
        },
      ],
      agentsNow: [{ agent: "main", doing: "Working", room: 1 }],
      executions: [{ id: "exec-1", title: "Run build", state: "running" }],
      queued: [{ id: 5, text: "Follow-up", at: "2026-12-25T10:01:00Z" }],
      projects: [{ id: "proj-1", name: "Launch" }],
      areas: [{ id: "area-1", name: "Core" }],
      goals: [{ id: "goal-1", title: "Ship v2" }],
      settings: { theme: "dark" },
      pinned: [{ id: 100, text: "Stage 1 msg", mine: false, at: "2026-12-25T10:00:00Z" }],
      roomContext: {
        usedTokens: 1200,
        maxTokens: 10000,
        percent: 12,
        estimated: true,
        updatedAt: "2026-12-25T10:00:00Z",
      },
      externalConnections: [{ id: "conn-1", label: "Partner" }],
    } as unknown as OpenSecondState;

    h.engine.ingestLegacyState(sid, 1, liveState, 'W/"state-1"');
    h.queryClient.setQueryData(queryKeys.state(1), liveState);

    // Stage 2 hydrates remaining active room 2 in background without calling /api/state or zeroing live fields.
    await h.engine.runStage2Bootstrap(sid, 1);
    expect(syncRequests[1]).toEqual({ since: "0", rooms: "2", roomsLimit: "1", messagesPerRoom: "30" });
    expect(h.mirror.listMessages(sid, 2).map((m) => m.id)).toEqual([200]);

    const cachedAfterStage2 = h.queryClient.getQueryData<OpenSecondState & Record<string, unknown>>(queryKeys.state(1));
    expect(cachedAfterStage2?.agentsNow).toEqual(liveState.agentsNow);
    expect(cachedAfterStage2?.executions).toEqual(liveState.executions);
    expect(cachedAfterStage2?.queued).toEqual(liveState.queued);
    expect(cachedAfterStage2?.busy).toBe(true);
    expect(cachedAfterStage2?.live).toEqual(liveState.live);
    expect(cachedAfterStage2?.rooms?.[0]).toMatchObject({
      busy: true,
      doing: "Working",
      working: [{ id: "main", name: "Core", doing: "Working" }],
    });

    // syncRoomState preserves baseEnvelope workspace fields and cached live fields while syncing messages.
    const projected = (await h.engine.syncRoomState(sid, 1)) as (OpenSecondState & Record<string, unknown>) | undefined;
    expect(projected?.chat.map((m) => m.id)).toEqual([100]);
    expect(projected?.agentsNow).toEqual(liveState.agentsNow);
    expect(projected?.executions).toEqual(liveState.executions);
    expect(projected?.queued).toEqual(liveState.queued);
    expect(projected?.busy).toBe(true);
    expect(projected?.rooms?.[0]).toMatchObject({
      busy: true,
      doing: "Working",
      working: [{ id: "main", name: "Core", doing: "Working" }],
    });
    expect(projected?.projects).toEqual(liveState.projects);
    expect(projected?.areas).toEqual(liveState.areas);
    expect(projected?.goals).toEqual(liveState.goals);
    expect(projected?.settings).toEqual({ theme: "dark" });
    expect(projected?.pinned).toEqual(liveState.pinned);
    expect(projected?.roomContext).toEqual(liveState.roomContext);
    expect(projected?.externalConnections).toEqual(liveState.externalConnections);
    expect(stateHits).toBe(0);

    h.engine.dispose();
    h.adapter.closeSync();
  });

  it("throttles thumbnails and N+1 metadata on slow cellular, pauses on active turns, and skips fresh metadata", async () => {
    let agentListHits = 0;
    let agentInfoHits = 0;
    let groupInfoHits = 0;
    let slow = true;
    let activeTurn = false;

    const h = buildHarness(
      (url) => {
        const path = new URL(url).pathname;
        if (path === "/api/agents") {
          agentListHits += 1;
          return Promise.resolve(jsonRes(200, { agents: [{ id: "main", name: "Core", enabled: true, homeSpace: 1, principal: "owner" }] }));
        }
        if (path === "/api/agents/main/info") {
          agentInfoHits += 1;
          return Promise.resolve(
            jsonRes(200, {
              id: "main",
              name: "Core",
              role: "Lead",
              instructions: "Help",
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
              modelCompute: { brain: null, defaultModel: "auto", defaultProvider: "auto", label: "auto" },
              monthlyLimit: {
                brake: "ok",
                limitCents: null,
                periodMonth: "2026-12",
                reservedCents: 0,
                spentCents: 0,
                utilizationPct: null,
              },
              groupsInCommon: [],
              availableGroups: [],
            }),
          );
        }
        if (path.endsWith("/info") && path.startsWith("/api/rooms/")) {
          groupInfoHits += 1;
          const roomId = Number(path.split("/")[3]);
          return Promise.resolve(
            jsonRes(200, {
              room: roomId,
              name: `Room ${roomId}`,
              kind: "ongoing",
              visibility: "public",
              spaceId: 1,
              spaceName: "Personal",
              archived: false,
              starred: false,
              muted: false,
              notifications: { room: roomId, effectiveMode: "all", notifications: { mode: "all" } },
              members: [],
              agentCount: 0,
              guestCount: 0,
              memberCount: 1,
              counts: { appsTools: 0, media: 0, pinned: 0, threads: 0 },
            }),
          );
        }
        if (path === "/api/history") {
          const roomId = Number(new URL(url).searchParams.get("room"));
          return Promise.resolve(
            jsonRes(200, {
              chat: [
                {
                  id: roomId * 10,
                  text: "Img",
                  mine: false,
                  at: "2026-12-25T10:00:00Z",
                  time: "10:00",
                  files: [{ name: `pic-${roomId}.png`, url: `/uploads/pic-${roomId}.png`, kind: "image" }],
                },
              ],
            }),
          );
        }
        return Promise.resolve(jsonRes(404, {}));
      },
      {
        isCellular: () => slow,
        isSlowConnection: () => slow,
        hasActiveTurn: () => activeTurn,
      },
    );

    const sid = "machine:net-aware";
    h.mirror.upsertAgents(sid, [{ id: "main", name: "Core", enabled: true, homeSpace: 1, principal: "owner" }]);
    h.mirror.upsertRooms(
      sid,
      Array.from({ length: 5 }, (_, i) => ({
        id: i + 1,
        name: `Room ${i + 1}`,
        active: true,
        busy: false,
        needs: 0,
        project: null,
        unread: 0,
        space: 1,
        kind: "ongoing" as const,
        lastId: (i + 1) * 10,
        lastAt: `2026-12-25T10:0${5 - i}:00Z`,
      })),
    );

    // Slow cellular: skips thumbnails and N+1 metadata fan-out, caps to Tier-1 (3 rooms).
    await h.engine.idlePrefetch.runNow(sid, 1);
    expect(agentListHits).toBe(0);
    expect(agentInfoHits).toBe(0);
    expect(groupInfoHits).toBe(0);
    expect(h.imageLoads).toEqual([]);
    expect(h.mirror.listMessages(sid, 4)).toEqual([]);

    // Active turn on slow cellular keeps metadata/thumbnails paused and stays within the slow 3-room cap.
    activeTurn = true;
    h.engine.idlePrefetch.resetCooldown(sid);
    await h.engine.idlePrefetch.runNow(sid, 1);
    expect(agentListHits).toBe(0);
    expect(agentInfoHits).toBe(0);
    expect(groupInfoHits).toBe(0);
    expect(h.imageLoads).toEqual([]);
    expect(h.mirror.listMessages(sid, 5)).toEqual([]);

    // Fast link fetches agent/group metadata once, then skips redundant N+1 calls on repeat run while fresh.
    activeTurn = false;
    slow = false;
    h.engine.idlePrefetch.resetCooldown(sid);
    await h.engine.idlePrefetch.runNow(sid, 1);
    const firstCounts = { agentListHits, agentInfoHits, groupInfoHits };
    expect(firstCounts.agentInfoHits).toBe(1);
    expect(firstCounts.groupInfoHits).toBe(5);
    expect(h.imageLoads.length).toBeGreaterThan(0);

    h.engine.idlePrefetch.resetCooldown(sid);
    await h.engine.idlePrefetch.runNow(sid, 1);
    expect({ agentListHits, agentInfoHits, groupInfoHits }).toEqual(firstCounts);

    h.engine.dispose();
    h.adapter.closeSync();
  });

  it("does not skip non-message deltas after Stage 2 history prefetch when SSE is disconnected", async () => {
    const syncCalls: {
      since: string | null;
      roomsLimit: string | null;
      ifNoneMatch: string | null;
    }[] = [];

    const h = buildHarness((url, init) => {
      const parsed = new URL(url);
      if (parsed.pathname !== "/api/sync") return Promise.resolve(jsonRes(404, {}));
      const since = parsed.searchParams.get("since");
      const roomsLimit = parsed.searchParams.get("roomsLimit");
      const ifNoneMatch = new Headers(init.headers).get("If-None-Match");
      syncCalls.push({ since, roomsLimit, ifNoneMatch });

      if (since === "0" && roomsLimit === "8") {
        return Promise.resolve(
          jsonRes(
            200,
            {
              seq: 100,
              hasMore: false,
              rooms: [
                {
                  id: 1,
                  name: "Main",
                  active: true,
                  busy: false,
                  needs: 0,
                  project: null,
                  unread: 0,
                  space: 1,
                  lastId: 100,
                  lastAt: "2026-12-25T10:00:00Z",
                },
                {
                  id: 2,
                  name: "Second",
                  active: true,
                  busy: false,
                  needs: 0,
                  project: null,
                  unread: 0,
                  space: 1,
                  lastId: 200,
                  lastAt: "2026-12-25T09:50:00Z",
                },
              ],
              messagesByRoom: {
                "1": [{ id: 100, text: "Stage 1 msg", mine: false, at: "2026-12-25T10:00:00Z", time: "10:00" }],
              },
            },
            { ETag: 'W/"sync-100"' },
          ),
        );
      }

      if (since === "0" && roomsLimit === "1") {
        return Promise.resolve(
          jsonRes(
            200,
            {
              seq: 103,
              hasMore: false,
              messagesByRoom: {
                "2": [{ id: 200, text: "Stage 2 msg", mine: false, at: "2026-12-25T09:50:00Z", time: "9:50" }],
              },
            },
            { ETag: 'W/"sync-103"' },
          ),
        );
      }

      if (since === "100") {
        return Promise.resolve(
          jsonRes(
            200,
            {
              seq: 103,
              hasMore: false,
              approvals: [
                {
                  id: 501,
                  agent: "helper",
                  approver: "owner",
                  createdAt: "2026-12-25T10:01:00Z",
                  kind: "action",
                  state: "pending",
                  title: "Pending approval",
                },
              ],
              rooms: [
                {
                  id: 2,
                  name: "Second Updated",
                  active: true,
                  busy: false,
                  needs: 0,
                  project: null,
                  unread: 1,
                  space: 1,
                  lastId: 200,
                  lastAt: "2026-12-25T10:02:00Z",
                },
              ],
            },
            { ETag: 'W/"sync-103"' },
          ),
        );
      }

      if (since === "103") {
        return Promise.resolve(new Response(null, { status: 304, headers: { ETag: 'W/"sync-103"' } }));
      }

      return Promise.resolve(jsonRes(500, { error: `unexpected call: ${url}` }));
    });

    const sid = "machine:stage2-cursor";
    // SSE is intentionally disconnected (startHomeStream not called).
    await h.engine.syncNow(sid, { activeRoomId: 1, triggerPrefetch: false });
    const stage1Meta = h.mirror.getSyncMeta(sid);
    expect(stage1Meta?.lastSeq).toBe(100);
    expect(stage1Meta?.etag).toBe('W/"sync-100"');

    // Stage 2 returns seq=103 with room 2 messages -> cursor must stay at seq=100 / W/"sync-100".
    await h.engine.runStage2Bootstrap(sid, 1);
    expect(h.mirror.listMessages(sid, 2).map((m) => m.id)).toEqual([200]);
    expect(h.mirror.getSyncMeta(sid)).toEqual(stage1Meta);

    // Resume delta sync -> must ask since=100 with Stage 1 ETag and persist both 101 (approval) and 102 (room update).
    await h.engine.syncNow(sid, { activeRoomId: 1, triggerPrefetch: false });
    expect(syncCalls[2]).toEqual({ since: "100", roomsLimit: null, ifNoneMatch: 'W/"sync-100"' });
    expect(h.mirror.getEntity(sid, "approvals", "501")).not.toBeNull();
    expect(h.mirror.getRoom(sid, 2)?.name).toBe("Second Updated");
    expect(h.mirror.getSyncMeta(sid)?.lastSeq).toBe(103);
    expect(h.mirror.getSyncMeta(sid)?.etag).toBe('W/"sync-103"');

    // Subsequent sync requests since=103 so 101 and 102 are neither skipped nor reapplied.
    await h.engine.syncNow(sid, { activeRoomId: 1, triggerPrefetch: false });
    expect(syncCalls[3]).toEqual({ since: "103", roomsLimit: null, ifNoneMatch: 'W/"sync-103"' });

    h.engine.dispose();
    h.adapter.closeSync();
  });

  it("sends includeSummaries=true on Stage-1 and deltas (not Stage-2) and gates X-OpenSecond-Zstd-Dict: v1 on supportsZstdDictV1", async () => {
    const seen: { includeSummaries: string | null; roomsLimit: string | null; dictHeader: string | null }[] = [];
    let dictSupported = false;
    const h = buildHarness(
      (url, init) => {
        const parsed = new URL(url);
        if (parsed.pathname !== "/api/sync") return Promise.resolve(jsonRes(404, {}));
        seen.push({
          includeSummaries: parsed.searchParams.get("includeSummaries"),
          roomsLimit: parsed.searchParams.get("roomsLimit"),
          dictHeader: new Headers(init.headers).get("X-OpenSecond-Zstd-Dict"),
        });
        const since = parsed.searchParams.get("since");
        const roomsLimit = parsed.searchParams.get("roomsLimit");
        if (since === "0" && roomsLimit === "8") {
          return Promise.resolve(
            jsonRes(200, {
              seq: 10,
              hasMore: false,
              rooms: [
                { id: 1, name: "Main", active: true, busy: false, needs: 0, project: null, unread: 0, space: 1, lastId: 1 },
                { id: 2, name: "Other", active: true, busy: false, needs: 0, project: null, unread: 0, space: 1, lastId: 2 },
              ],
              messagesByRoom: { "1": [{ id: 1, text: "hi", mine: false, at: "2026-12-25T10:00:00Z", time: "10:00" }] },
            }),
          );
        }
        return Promise.resolve(jsonRes(200, { seq: 11, hasMore: false, messagesByRoom: {} }));
      },
      { supportsZstdDictV1: () => dictSupported },
    );

    const sid = "machine:wave2-flags";
    await h.engine.syncNow(sid, { activeRoomId: 1, triggerPrefetch: false });
    await h.engine.runStage2Bootstrap(sid, 1);
    dictSupported = true;
    await h.engine.syncNow(sid, { activeRoomId: 1, triggerPrefetch: false });

    expect(seen).toEqual([
      { includeSummaries: "true", roomsLimit: "8", dictHeader: null },
      { includeSummaries: null, roomsLimit: "1", dictHeader: null },
      { includeSummaries: "true", roomsLimit: null, dictHeader: "v1" },
    ]);

    h.engine.dispose();
    h.adapter.closeSync();
  });

  it("skips N+1 agent/group info fetches in idlePrefetch when fresh Wave 2 summaries exist, and refetches once expired", async () => {
    const baseMs = Date.parse("2026-12-25T12:00:00.000Z");
    let clockMs = baseMs;
    const calls: string[] = [];
    const h = buildHarness((url) => {
      const path = new URL(url).pathname;
      calls.push(path);
      if (path === "/api/agents") return Promise.resolve(jsonRes(200, { agents: [] }));
      if (path === "/api/agents/helper-1/info") {
        return Promise.resolve(
          jsonRes(200, {
            id: "helper-1",
            name: "Helper",
            enabled: true,
            principalKind: "internal_specialist",
            homeSpaceId: 1,
            dmRoomId: 2,
          }),
        );
      }
      if (path === "/api/rooms/14/info") {
        return Promise.resolve(
          jsonRes(200, {
            room: 14,
            name: "Ops",
            kind: "ongoing",
            visibility: "public",
            spaceId: 1,
            archived: false,
            starred: false,
            members: [],
          }),
        );
      }
      if (path === "/api/history") return Promise.resolve(jsonRes(200, { chat: [] }));
      return Promise.resolve(jsonRes(404, {}));
    });
    const sid = "machine:summary-skip";
    const adapter = createNodeSqliteAdapter(":memory:");
    const mirror = createMirrorDb(adapter, { now: () => new Date(clockMs).toISOString() });
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const api = h.api;
    const chatStore = createChatStore(api);
    const engine = createSyncEngine({
      mirror,
      api,
      queryClient,
      chatStore,
      isForeground: () => true,
      canNetwork: () => true,
      now: () => clockMs,
    });

    mirror.applySyncEnvelope(sid, {
      seq: 1,
      reset: true,
      rooms: [{ id: 14, name: "Ops", kind: "ongoing", active: true, busy: false, needs: 0, project: null, unread: 0, space: 1 }],
      agents: [{ id: "helper-1", name: "Helper", enabled: true, principal: "owner" }],
    });
    // Backdate room/agent base rows so only the fresh Wave 2 summaries keep metadata fresh.
    mirror.adapter.runSync("UPDATE agents SET updated_at = ? WHERE server_id = ?", ["2026-12-25T11:00:00.000Z", sid]);
    mirror.applySyncEnvelope(sid, {
      seq: 2,
      agentSummaries: [
        {
          agentId: "helper-1",
          name: "Helper",
          enabled: true,
          availabilityStatus: "active",
          principalKind: "internal_specialist",
          homeSpaceId: 1,
        },
      ],
      groupSummaries: [{ roomId: 14, memberCount: 2, agentCount: 1 }],
    });

    await engine.idlePrefetch.runNow(sid, 14);
    expect(calls).not.toContain("/api/agents");
    expect(calls).not.toContain("/api/agents/helper-1/info");
    expect(calls).not.toContain("/api/rooms/14/info");

    // Advance past 5 min TTL: N+1 fetches resume.
    clockMs = baseMs + 6 * 60_000;
    calls.length = 0;
    await engine.idlePrefetch.runNow(sid, 14);
    expect(calls).toContain("/api/agents/helper-1/info");
    expect(calls).toContain("/api/rooms/14/info");

    engine.dispose();
    h.engine.dispose();
    adapter.closeSync();
    h.adapter.closeSync();
  });

  it("drains push pre-hydration on cold start and foreground resume and publishes hydrated rooms at frame 0", async () => {
    let staged: string | null = JSON.stringify({
      schemaVersion: 1,
      serverId: "machine:push-boot",
      roomId: 42,
      messageId: 777,
      text: "Push-tapped reply",
      createdAt: "2026-12-25T12:00:00.000Z",
    });
    const storage: PreHydrationStorageAdapter = {
      read: vi.fn(() => Promise.resolve(staged)),
      clear: vi.fn(() => {
        staged = null;
        return Promise.resolve();
      }),
    };
    const h = buildHarness(() => Promise.resolve(jsonRes(200, { seq: 1, hasMore: false, messagesByRoom: {} })), {
      pushPreHydrationStorage: storage,
    });
    const sid = "machine:push-boot";
    h.engine.hydrateSync(sid, 1);
    const bootRevision = h.engine.mirrorStore.getState().revision;

    const bootRes = await h.engine.drainPushPreHydration(sid, 1);
    expect(bootRes?.ingestedCount).toBe(1);
    expect(bootRes?.updatedRoomIds).toEqual([42]);
    expect(h.mirror.listMessages(sid, 42, 10).map((m) => m.text)).toEqual(["Push-tapped reply"]);
    expect(h.chatStore.getState().chats[42]?.map((m) => m.text)).toEqual(["Push-tapped reply"]);
    expect(h.engine.mirrorStore.getState().revision).toBeGreaterThan(bootRevision);

    // Stage a second message and trigger foreground resume.
    staged = JSON.stringify({
      schemaVersion: 1,
      serverId: sid,
      roomId: 42,
      messageId: 778,
      text: "Foreground push reply",
      createdAt: "2026-12-25T12:01:00.000Z",
    });
    h.engine.setForeground(false);
    h.engine.setForeground(true);
    await vi.waitFor(() => {
      expect(h.chatStore.getState().chats[42]?.map((m) => m.id)).toEqual([777, 778]);
    });

    h.engine.dispose();
    h.adapter.closeSync();
  });

  it("clears unread immediately on enqueueSeen and enqueueSendMessage across SQLite, mirrorStore, and React Query", async () => {
    const h = buildHarness(() => Promise.resolve(jsonRes(200, { ok: true })));
    const sid = "machine:unread-clear";
    h.mirror.upsertRooms(sid, [
      { id: 1, name: "Main", active: true, busy: false, needs: 0, project: null, unread: 7, space: 1, lastId: 50 },
      { id: 2, name: "Design", active: true, busy: false, needs: 0, project: null, unread: 4, space: 1, lastId: 80 },
    ]);
    h.engine.hydrateSync(sid, 1);
    expect(h.engine.mirrorStore.getState().rooms.find((r) => r.id === 1)?.unreadCount).toBe(7);
    expect(h.queryClient.getQueryData<OpenSecondState>(queryKeys.state(1))?.unread).toBe(true);

    // enqueueSeen clears room 1 at frame 0 without touching room 2.
    expect(h.engine.enqueueSeen(1, 50)).toBe(true);
    expect(h.mirror.getRoom(sid, 1)?.unreadCount).toBe(0);
    expect(h.mirror.getRoom(sid, 1)?.data.unread).toBe(0);
    expect(h.engine.mirrorStore.getState().rooms.find((r) => r.id === 1)?.unreadCount).toBe(0);
    expect(h.queryClient.getQueryData<OpenSecondState>(queryKeys.state(1))?.unread).toBe(false);
    expect(h.queryClient.getQueryData<OpenSecondState>(queryKeys.state(1))?.rooms?.find((r) => r.id === 1)?.unread).toBe(0);
    expect(h.mirror.getRoom(sid, 2)?.unreadCount).toBe(4);

    // enqueueSendMessage clears room 2 at frame 0 too.
    h.engine.outbox.enqueueSendMessage(sid, { roomId: 2, text: "Replying", files: [], quotes: [] });
    expect(h.mirror.getRoom(sid, 2)?.unreadCount).toBe(0);
    expect(h.mirror.getRoom(sid, 2)?.data.unread).toBe(0);
    expect(h.engine.mirrorStore.getState().rooms.find((r) => r.id === 2)?.unreadCount).toBe(0);
    expect(h.queryClient.getQueryData<OpenSecondState>(queryKeys.state(1))?.rooms?.find((r) => r.id === 2)?.unread).toBe(0);

    await vi.waitFor(() => {
      expect(h.mirror.listOutbox(sid, ["pending", "sending"])).toEqual([]);
    });
    h.engine.dispose();
    h.adapter.closeSync();
  });

  it("protects pending seen outbox entries from stale sync/SSE/legacy overwrites while allowing strictly newer replies", async () => {
    let releaseSeen!: () => void;
    let resolveInFlightSync!: (res: Response) => void;
    let syncCall = 0;
    const h = buildHarness((url) => {
      const path = new URL(url).pathname;
      if (path === "/api/seen") {
        return new Promise<Response>((resolve) => {
          releaseSeen = () => resolve(jsonRes(200, { ok: true }));
        });
      }
      if (path === "/api/sync") {
        syncCall += 1;
        if (syncCall === 1) {
          return Promise.resolve(
            jsonRes(200, {
              seq: 12,
              hasMore: false,
              rooms: [{ id: 1, name: "Main", active: true, busy: false, needs: 0, project: null, unread: 9, space: 1, lastId: 50 }],
            }),
          );
        }
        return new Promise<Response>((resolve) => {
          resolveInFlightSync = resolve;
        });
      }
      return Promise.resolve(jsonRes(404, {}));
    });

    const sid = "machine:seen-protect";
    h.mirror.upsertSyncMeta(sid, { lastSeq: 10, updatedAt: "2026-12-25T10:00:00Z" });
    h.mirror.upsertRooms(sid, [
      { id: 1, name: "Main", active: true, busy: false, needs: 0, project: null, unread: 9, space: 1, lastId: 50 },
    ]);
    h.engine.hydrateSync(sid, 1);

    // Hold POST /api/seen in-flight (status = 'sending', latestMessageId = 50).
    h.engine.enqueueSeen(1, 50);
    expect(h.mirror.getRoom(sid, 1)?.unreadCount).toBe(0);

    // 1. Stale /api/sync delta with lastId=50 and unread=9 must stay 0.
    await h.engine.syncNow(sid, { triggerPrefetch: false });
    expect(h.mirror.getRoom(sid, 1)?.unreadCount).toBe(0);

    // 2. Stale room_updated SSE with lastId=50 and unread=9 must stay 0.
    h.engine.handleSseEntityEvent(sid, {
      kind: "room_updated",
      seq: 13,
      roomId: 1,
      deleted: false,
      room: { id: 1, name: "Main", active: true, busy: false, needs: 0, project: null, unread: 9, space: 1, lastId: 50 },
    });
    expect(h.mirror.getRoom(sid, 1)?.unreadCount).toBe(0);

    // 3. Stale ingestLegacyState with lastId=50 and unread=9 must stay 0.
    h.engine.ingestLegacyState(sid, 1, {
      on: true,
      room: 1,
      busy: false,
      unread: true,
      earlier: false,
      chat: [],
      rooms: [{ id: 1, name: "Main", active: true, busy: false, needs: 0, project: null, unread: 9, space: 1, lastId: 50 }],
    } as unknown as OpenSecondState);
    expect(h.mirror.getRoom(sid, 1)?.unreadCount).toBe(0);

    // 4. In-flight /api/sync started while seen was pending still protects even if seen finishes mid-flight.
    const inFlightSync = h.engine.syncNow(sid, { triggerPrefetch: false });
    releaseSeen();
    await vi.waitFor(() => {
      expect(h.mirror.listOutbox(sid, ["pending", "sending"])).toEqual([]);
    });
    resolveInFlightSync(
      jsonRes(200, {
        seq: 14,
        hasMore: false,
        rooms: [{ id: 1, name: "Main", active: true, busy: false, needs: 0, project: null, unread: 9, space: 1, lastId: 50 }],
      }),
    );
    await inFlightSync;
    expect(h.mirror.getRoom(sid, 1)?.unreadCount).toBe(0);

    // 5. Re-enqueue seen at 50 and verify a strictly newer non-user message (51) IS allowed through.
    h.engine.enqueueSeen(1, 50);
    h.engine.handleSseEntityEvent(sid, {
      kind: "room_updated",
      seq: 15,
      roomId: 1,
      deleted: false,
      room: { id: 1, name: "Main", active: true, busy: false, needs: 0, project: null, unread: 1, space: 1, lastId: 51, lastMine: false },
    });
    expect(h.mirror.getRoom(sid, 1)?.unreadCount).toBe(1);

    releaseSeen();
    h.engine.dispose();
    h.adapter.closeSync();
  });

  it("increments unread on live non-user chat_message for unfocused rooms without double-counting", () => {
    const h = buildHarness(() => Promise.resolve(jsonRes(200, { ok: true })));
    const sid = "machine:chat-msg-unread";
    h.mirror.upsertRooms(sid, [
      { id: 1, name: "Main", active: true, busy: false, needs: 0, project: null, unread: 0, space: 1, lastId: 10 },
      { id: 2, name: "Other", active: true, busy: false, needs: 0, project: null, unread: 0, space: 1, lastId: 20 },
      { id: 3, name: "Archived", active: false, status: "archived", busy: false, needs: 0, project: null, unread: 0, space: 1, lastId: 30 },
    ]);
    h.engine.hydrateSync(sid, 1);
    h.engine.setForeground(true);
    h.engine.setFocusedRoom(1);

    // New assistant message in unfocused room 2 increments unread to 1.
    h.engine.handleSseEntityEvent(sid, {
      kind: "chat_message",
      seq: 1,
      roomId: 2,
      message: { id: 21, text: "Reply", mine: false, at: "2026-12-25T10:00:00Z", time: "10:00" },
    });
    expect(h.mirror.getRoom(sid, 2)?.unreadCount).toBe(1);

    // Replaying the same message id does not double-count.
    h.engine.handleSseEntityEvent(sid, {
      kind: "chat_message",
      seq: 2,
      roomId: 2,
      message: { id: 21, text: "Reply", mine: false, at: "2026-12-25T10:00:00Z", time: "10:00" },
    });
    expect(h.mirror.getRoom(sid, 2)?.unreadCount).toBe(1);

    // Accompanying authoritative room_updated SETS (never adds) unread_count.
    h.engine.handleSseEntityEvent(sid, {
      kind: "room_updated",
      seq: 3,
      roomId: 2,
      deleted: false,
      room: { id: 2, name: "Other", active: true, busy: false, needs: 0, project: null, unread: 1, space: 1, lastId: 21 },
    });
    expect(h.mirror.getRoom(sid, 2)?.unreadCount).toBe(1);

    // User, event, focused foreground room, and archived room messages do not increment unread.
    h.engine.handleSseEntityEvent(sid, {
      kind: "chat_message",
      seq: 4,
      roomId: 2,
      message: { id: 22, text: "Mine", mine: true, at: "2026-12-25T10:01:00Z", time: "10:01" },
    });
    h.engine.handleSseEntityEvent(sid, {
      kind: "chat_message",
      seq: 5,
      roomId: 2,
      message: { id: 23, text: "Event", mine: false, event: true, at: "2026-12-25T10:02:00Z", time: "10:02" },
    });
    h.engine.handleSseEntityEvent(sid, {
      kind: "chat_message",
      seq: 6,
      roomId: 1,
      message: { id: 11, text: "Focused reply", mine: false, at: "2026-12-25T10:03:00Z", time: "10:03" },
    });
    h.engine.handleSseEntityEvent(sid, {
      kind: "chat_message",
      seq: 7,
      roomId: 3,
      message: { id: 31, text: "Archived reply", mine: false, at: "2026-12-25T10:04:00Z", time: "10:04" },
    });
    expect(h.mirror.getRoom(sid, 2)?.unreadCount).toBe(1);
    expect(h.mirror.getRoom(sid, 1)?.unreadCount).toBe(0);
    expect(h.mirror.getRoom(sid, 3)?.unreadCount).toBe(0);

    h.engine.dispose();
    h.adapter.closeSync();
  });

  it("invalidates issuesBoard and workItemDetail queries on thread_updated SSE events", () => {
    const h = buildHarness(() => Promise.resolve(jsonRes(404, { error: "not found" })));
    const sid = "srv-work-item";
    h.engine.hydrateSync(sid, 1);
    const spy = vi.spyOn(h.queryClient, "invalidateQueries");

    h.engine.handleSseEntityEvent(sid, {
      kind: "thread_updated",
      seq: 1,
      threadId: 419,
      deleted: false,
    });

    expect(spy).toHaveBeenCalledWith({ queryKey: queryKeys.allIssuesBoards });
    expect(spy).toHaveBeenCalledWith({ queryKey: queryKeys.workItemDetail(419) });

    h.engine.dispose();
    h.adapter.closeSync();
  });

  it("routes report_ops through pluggable outboxHandlers without mutating deps.api", async () => {
    const adapter = createNodeSqliteAdapter(":memory:");
    const mirror = createMirrorDb(adapter);
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const http = new OpenSecondHttp({
      baseUrl: () => "https://home.example.com",
      fetch: () => Promise.resolve(jsonRes(404, { error: "not found" })),
    });
    const api = createApi(http);
    const chatStore = createChatStore(api);
    const draftStore = createSqliteDraftStore({ mirror, debounceMs: 0 });
    const receipt = {
      ok: true,
      alreadyReported: false,
      reportId: 91,
      targetRoomId: 9,
      targetRoomName: "ops",
      reportMessageId: 501,
      sourceRoomId: 1,
      sourceMessageId: 77,
      receipt: {
        reportId: 91,
        targetRoomId: 9,
        targetRoomName: "ops",
        reportMessageId: 501,
        reportedAt: "2026-12-30T10:00:00Z",
        status: "open" as const,
      },
      incident: {} as never,
    };

    const createReportSpy = vi.spyOn(api.ops, "createReport").mockResolvedValue(receipt);
    const engine = createSyncEngine({
      mirror,
      api,
      queryClient,
      chatStore,
      draftStore: {
        hydrateServer: (sid) => draftStore.hydrateServer(sid),
        clearDraft: (sid, roomId) => draftStore.getState().clearDraft(sid, roomId),
        clearServerDrafts: (sid) => draftStore.getState().clearServerDrafts(sid),
      },
      isForeground: () => true,
      canNetwork: () => true,
    });

    expect(api.ops).toBeDefined();
    const sid = "machine:mobile-ops-default";
    engine.hydrateSync(sid, 1);
    engine.outbox.enqueueOpsReport(sid, {
      roomId: 1,
      messageId: 77,
      note: "Broken reply",
      includeContext: false,
      digestVersion: 1,
      previewDigest: "ab".repeat(32),
      clientReportId: "rep-default-1",
      clientReportedAt: "2026-12-30T10:00:00Z",
    });

    await vi.waitFor(() => {
      expect(createReportSpy).toHaveBeenCalledWith({
        messageId: 77,
        note: "Broken reply",
        includeContext: false,
        digestVersion: 1,
        previewDigest: "ab".repeat(32),
        clientReportId: "rep-default-1",
        clientReportedAt: "2026-12-30T10:00:00Z",
      });
    });

    engine.dispose();
    createReportSpy.mockClear();
    const customHandler = vi.fn().mockResolvedValue({ opsReportResponse: receipt });
    const overrideEngine = createSyncEngine({
      mirror,
      api,
      queryClient,
      chatStore,
      draftStore: {
        hydrateServer: (id) => draftStore.hydrateServer(id),
        clearDraft: (id, roomId) => draftStore.getState().clearDraft(id, roomId),
        clearServerDrafts: (id) => draftStore.getState().clearServerDrafts(id),
      },
      outboxHandlers: { report_ops: customHandler },
      isForeground: () => true,
      canNetwork: () => true,
    });

    const overrideSid = "machine:mobile-ops-override";
    overrideEngine.hydrateSync(overrideSid, 1);
    overrideEngine.outbox.enqueueOpsReport(overrideSid, {
      roomId: 1,
      messageId: 78,
      includeContext: false,
      digestVersion: 1,
      previewDigest: "cd".repeat(32),
      clientReportId: "rep-override-1",
      clientReportedAt: "2026-12-30T10:01:00Z",
    });

    await vi.waitFor(() => {
      expect(customHandler).toHaveBeenCalledTimes(1);
    });
    expect(createReportSpy).not.toHaveBeenCalled();

    overrideEngine.dispose();
    adapter.closeSync();
  });

  it("registers create_task outbox handler via registerOutboxHandler and mirrors workItemDetail in entities_cache", async () => {
    const adapter = createNodeSqliteAdapter(":memory:");
    const mirror = createMirrorDb(adapter);
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const http = new OpenSecondHttp({
      baseUrl: () => "https://home.example.com",
      fetch: () => Promise.resolve(jsonRes(404, { error: "not found" })),
    });
    const api = createApi(http);
    const chatStore = createChatStore(api);
    const draftStore = createSqliteDraftStore({ mirror, debounceMs: 0 });
    const settingsSpy = vi.spyOn(api.settings, "apply").mockResolvedValue({ ok: true } as never);

    const engine = createSyncEngine({
      mirror,
      api,
      queryClient,
      chatStore,
      draftStore: {
        hydrateServer: (id) => draftStore.hydrateServer(id),
        clearDraft: (id, roomId) => draftStore.getState().clearDraft(id, roomId),
        clearServerDrafts: (id) => draftStore.getState().clearServerDrafts(id),
      },
      isForeground: () => true,
      canNetwork: () => true,
    });

    const sid = "machine:mobile-create-task";
    engine.hydrateSync(sid, 1);
    engine.outbox.enqueueMutation(sid, "create_task", { title: "Ship phase 4" }, { clientId: "task-outbox-1" });

    await vi.waitFor(() => {
      expect(settingsSpy).toHaveBeenCalledWith({ taskCreate: "Ship phase 4" });
    });

    const { createTasksMirrorStore } = await import("@opensecond/ext-tasks/mirror");
    const tasksMirror = createTasksMirrorStore(mirror);
    engine.ingestThreadDetail(sid, {
      id: 419,
      handle: "thread-419",
      title: "Offline detail",
      status: "active",
      statusLabel: "Active",
      statusSummary: "Working",
      surface: "silent",
      threadGroup: "active",
      threadState: "working",
      activity: "idle",
      channelId: 10,
      spaceId: 1,
      createdAt: "2026-12-30T10:00:00Z",
      updatedAt: "2026-12-30T10:00:00Z",
      workItemDetail: {
        threadId: 419,
        key: "OS-419",
        workKind: "issue",
        stage: "working",
        childRequired: false,
        needsYou: false,
        needsDecision: false,
        blocked: false,
        buildTrackingEnabled: false,
        regressionFound: false,
        lead: null,
        helpers: [],
        proofSummary: {
          requiredTotal: 0,
          requiredPassed: 0,
          requiredFailed: 0,
          requiredWaived: 0,
          childrenRequiredTotal: 0,
          childrenDone: 0,
          childrenCanceled: 0,
        },
        startsAfter: [],
        blocks: [],
        regressions: [],
        statusLine: "Working",
        children: [],
        proofChecks: [],
        evidence: [],
        regressionLinks: [],
        statusHistory: [],
      },
    } as never);
    expect(tasksMirror.getWorkItemDetail(sid, 419)?.key).toBe("OS-419");

    engine.handleSseEntityEvent(sid, { kind: "thread_updated", seq: 2, threadId: 419, deleted: true });
    expect(tasksMirror.getWorkItemDetail(sid, 419)).toBeNull();

    engine.dispose();
    adapter.closeSync();
  });
});
