import type {
  Agent,
  AgentInfoResponse,
  AgentRow,
  ChatMsg,
  ChatPage,
  GroupInfoResponse,
  OpenSecondState,
  RoomUpdateResponse,
  SpacesPage,
  TalkResult,
} from "@opensecond/api-types";
import { OpenSecondHttp, type Fetch } from "@opensecond/client-api";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createNodeSqliteAdapter } from "../test/nodeSqliteAdapter";
import { createMirrorDb } from "./mirrorDb";
import { createSyncEngine, type SyncEngineApi, type SyncQueryBridge } from "./syncEngine";
import type { SyncSseEvent } from "./syncTypes";

function jsonRes(status: number, body: unknown, headers: Record<string, string> = {}): Response {
  return new Response(body === undefined ? null : JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json", ...headers },
  });
}

function sseStreamResponse(chunks: string[], signal?: AbortSignal): Response {
  const encoder = new TextEncoder();
  const body = new ReadableStream<Uint8Array>({
    start(controller) {
      for (const chunk of chunks) {
        controller.enqueue(encoder.encode(chunk));
      }
      if (signal) {
        signal.addEventListener("abort", () => {
          try {
            controller.close();
          } catch {
            // Stream already closed.
          }
        });
      } else {
        controller.close();
      }
    },
  });
  return new Response(body, { status: 200, headers: { "Content-Type": "text/event-stream" } });
}

function makeQueryBridge() {
  const roomStates = new Map<number, OpenSecondState>();
  const spacesRef: { current?: SpacesPage } = {};
  const agentsRef: { current?: AgentRow[] } = {};
  const agentInfo = new Map<string, AgentInfoResponse>();
  const groupInfo = new Map<number, GroupInfoResponse>();
  const invalidatedRooms: number[] = [];
  const invalidatedWorkItems: number[] = [];

  const bridge: SyncQueryBridge = {
    getRoomState: (roomId) => roomStates.get(roomId),
    setRoomState: (roomId, updater) => {
      const next = typeof updater === "function" ? updater(roomStates.get(roomId)) : updater;
      if (next !== undefined) roomStates.set(roomId, next);
    },
    updateAllRoomStates: (updater) => {
      for (const [roomId, prev] of roomStates.entries()) {
        const next = updater(prev);
        if (next !== undefined) roomStates.set(roomId, next);
      }
    },
    removeRoomState: (roomId) => {
      roomStates.delete(roomId);
    },
    invalidateRoomState: (roomId) => {
      invalidatedRooms.push(roomId);
    },
    setSpaces: (page) => {
      spacesRef.current = page;
    },
    setAgents: (agents) => {
      agentsRef.current = agents;
    },
    setAgentInfo: (id, info) => {
      agentInfo.set(id, info);
    },
    setGroupInfo: (roomId, info) => {
      groupInfo.set(roomId, info);
    },
    invalidateWorkItem: (threadId) => {
      invalidatedWorkItems.push(threadId);
    },
  };

  return { bridge, roomStates, spacesRef, agentsRef, agentInfo, groupInfo, invalidatedRooms, invalidatedWorkItems };
}

function makeApi(http: OpenSecondHttp): SyncEngineApi {
  return {
    http,
    state: {
      get: ({ room, looking, signal }) =>
        http.get<OpenSecondState>(
          "/api/state",
          { room, slim: 1 },
          { signal, headers: looking ? { "X-Looking": String(room) } : undefined },
        ),
      tagOf: () => null,
    },
    spaces: {
      list: (signal) => http.get<SpacesPage>("/api/spaces", undefined, { signal }),
    },
    agents: {
      list: async (signal) => (await http.get<{ agents: Agent[] }>("/api/agents", undefined, { signal })).agents,
      info: (id, signal) => http.get<AgentInfoResponse>(`/api/agents/${encodeURIComponent(id)}/info`, undefined, { signal }),
      updateInfo: (id, body) => http.patch<AgentInfoResponse>(`/api/agents/${encodeURIComponent(id)}/info`, body),
    },
    scopes: {
      groupInfo: (room, signal) => http.get<GroupInfoResponse>(`/api/rooms/${room}/info`, undefined, { signal }),
      patchRoom: (room, patch) => http.patch<RoomUpdateResponse>(`/api/rooms/${room}`, patch),
      addMembers: (room, request) => http.post(`/api/rooms/${room}/members`, request),
      updateMember: (room, agentId, request) => http.patch(`/api/rooms/${room}/members/${encodeURIComponent(agentId)}`, request),
      removeMember: (room, agentId) => http.delete(`/api/rooms/${room}/members/${encodeURIComponent(agentId)}`),
    },
    chat: {
      history: (room, page, signal) => http.get<ChatPage>("/api/history", { room, ...page }, signal ? { signal } : undefined),
      talk: (request) => http.post<TalkResult>("/api/talk", request),
      seen: (room) => http.post("/api/seen", { room }),
    },
  };
}

function buildHarness(
  fetchImpl: Fetch,
  options?: {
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
  const http = new OpenSecondHttp({
    baseUrl: () => "https://home.example.com",
    fetch: fetchImpl,
    auth: { accessToken: () => Promise.resolve("tok"), currentAccess: () => "tok", noteResponse: () => undefined },
  });
  const api = makeApi(http);
  const query = makeQueryBridge();
  const heldChats: Record<number, ChatMsg[]> = {};
  const chatStore = {
    getState: () => ({
      chats: heldChats,
      hold: (room: number, page: readonly ChatMsg[]) => {
        const clean = page.filter((m) => m.id > 0);
        const byId = new Map((heldChats[room] ?? []).map((m) => [m.id, m]));
        for (const msg of clean) byId.set(msg.id, msg);
        heldChats[room] = [...byId.values()].sort((a, b) => a.id - b.id);
      },
      forgetRoom: (room: number) => {
        delete heldChats[room];
      },
    }),
  };
  const engine = createSyncEngine({
    mirror,
    api,
    queryBridge: query.bridge,
    chatStore,
    isForeground: () => true,
    canNetwork: options?.canNetwork,
    isDeviceOffline: options?.isDeviceOffline,
    isCellular: options?.isCellular,
    isSlowConnection: options?.isSlowConnection,
    hasActiveTurn: options?.hasActiveTurn,
    hasPendingSend: options?.hasPendingSend,
    isRoomLiveFollowing: options?.isRoomLiveFollowing,
  });

  return { adapter, mirror, api, query, heldChats, engine };
}

describe("@opensecond/client-sync syncEngine", () => {
  afterEach(() => {
    vi.useRealTimers();
  });

  it("uses network-tiered Stage-1 roomsLimit (8 fast, 3 cellular, 2 slow), drains hasMore, honors 304, applies tombstones, and preserves drafts/outbox on reset", async () => {
    const calls: { since: string | null; rooms: string | null; roomsLimit: string | null; ifNoneMatch: string | null }[] = [];
    let phase: "bootstrap" | "not_modified" | "delta" | "reset" = "bootstrap";
    let cellular = false;
    let slow = false;

    const h = buildHarness(
      (url, init) => {
        const parsed = new URL(url);
        const since = parsed.searchParams.get("since");
        calls.push({
          since,
          rooms: parsed.searchParams.get("rooms"),
          roomsLimit: parsed.searchParams.get("roomsLimit"),
          ifNoneMatch: new Headers(init.headers).get("If-None-Match"),
        });
        if (phase === "bootstrap") {
          if (since === "0") {
            return Promise.resolve(
              jsonRes(
                200,
                {
                  seq: 10,
                  hasMore: true,
                  spaces: [{ id: 1, name: "Personal", kind: "personal", personal: true, createdAt: "2026-12-27T10:00:00Z" }],
                  rooms: [
                    { id: 1, name: "Main", active: true, busy: false, needs: 0, project: null, unread: 1, space: 1, kind: "ongoing" },
                    { id: 2, name: "Design", active: true, busy: false, needs: 0, project: null, unread: 0, space: 1, kind: "ongoing" },
                  ],
                  messagesByRoom: { "1": [{ id: 100, text: "page 1", mine: false, at: "2026-12-27T10:00:00Z", time: "10:00" }] },
                },
                { ETag: 'W/"sync-10"' },
              ),
            );
          }
          return Promise.resolve(
            jsonRes(
              200,
              {
                seq: 20,
                hasMore: false,
                messagesByRoom: { "1": [{ id: 101, text: "page 2", mine: true, at: "2026-12-27T10:01:00Z", time: "10:01" }] },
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
              { seq: 25, hasMore: false, tombstones: [{ entityKind: "room", entityId: "2", seq: 25 }] },
              { ETag: 'W/"sync-25"' },
            ),
          );
        }
        return Promise.resolve(
          jsonRes(
            200,
            {
              seq: 100,
              reset: true,
              hasMore: false,
              rooms: [{ id: 5, name: "Fresh", active: true, busy: false, needs: 0, project: null, unread: 0, space: 1, kind: "ongoing" }],
            },
            { ETag: 'W/"sync-100"' },
          ),
        );
      },
      { isCellular: () => cellular, isSlowConnection: () => slow },
    );

    const sid = "machine:core";
    await h.engine.syncNow(sid, { activeRoomId: 1, triggerPrefetch: false });
    expect(calls[0]?.roomsLimit).toBe("8");
    expect(calls[1]?.since).toBe("10");
    expect(h.mirror.getSyncMeta(sid)?.lastSeq).toBe(20);
    expect(h.query.spacesRef.current?.spaces.map((s) => s.name)).toEqual(["Personal"]);

    // Verify cellular & slow Stage-1 room caps on fresh server ids.
    cellular = true;
    await h.engine.syncNow("machine:cell", { activeRoomId: 1, triggerPrefetch: false });
    expect(calls.find((c) => c.roomsLimit === "3")).toBeDefined();

    slow = true;
    await h.engine.syncNow("machine:slow", { activeRoomId: 1, triggerPrefetch: false });
    expect(calls.find((c) => c.roomsLimit === "2")).toBeDefined();
    cellular = false;
    slow = false;

    phase = "not_modified";
    await h.engine.syncNow(sid, { activeRoomId: 1, triggerPrefetch: false });
    expect(calls.at(-1)?.ifNoneMatch).toBe('W/"sync-20"');

    phase = "delta";
    await h.engine.syncNow(sid, { activeRoomId: 1, triggerPrefetch: false });
    expect(h.mirror.listRooms(sid).map((r) => r.id)).toEqual([1]);

    h.mirror.upsertDraft(sid, 1, { text: "Keep me", quotes: [], attachments: [] });
    h.mirror.enqueueOutbox(sid, { clientId: "pending-reset", kind: "send_message", roomId: 1, payload: { text: "queued" } });
    phase = "reset";
    await h.engine.syncNow(sid, { activeRoomId: 5, triggerPrefetch: false });
    expect(h.mirror.listRooms(sid).map((r) => r.id)).toEqual([5]);
    expect(h.mirror.getDraft(sid, 1)?.text).toBe("Keep me");
    expect(h.mirror.listOutbox(sid).map((o) => o.clientId)).toEqual(["pending-reset"]);

    h.engine.dispose();
    h.adapter.closeSync();
  });

  it.each([404, 405])("falls back to legacy /api/state + /api/history on %i without spamming /api/sync", async (status) => {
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
            rooms: [{ id: 7, name: "Fallback", active: true, busy: false, needs: 0, project: null, unread: 0, space: 1 }],
            agents: [{ id: "main", name: "Core", enabled: true, homeSpace: 1, principal: "owner" }],
            chat: [{ id: 70, text: "From legacy", mine: false, at: "2026-12-27T10:00:00Z", time: "10:00" }],
          }),
        );
      }
      if (path === "/api/spaces") return Promise.resolve(jsonRes(200, { spaces: [] }));
      if (path === "/api/agents") return Promise.resolve(jsonRes(200, { agents: [] }));
      if (path === "/api/history") {
        return Promise.resolve(
          jsonRes(200, { chat: [{ id: 71, text: "History catch-up", mine: true, at: "2026-12-27T10:01:00Z", time: "10:01" }] }),
        );
      }
      return Promise.resolve(jsonRes(404, {}));
    });

    const sid = "machine:fallback";
    await h.engine.syncNow(sid, { activeRoomId: 7, triggerPrefetch: false });
    await h.engine.syncNow(sid, { activeRoomId: 7, triggerPrefetch: false });
    expect(syncHits).toBe(1);
    expect(h.engine.mirrorStore.getState().syncSupported).toBe(false);
    expect(h.mirror.listMessages(sid, 7).map((m) => m.id)).toEqual([70, 71]);

    h.engine.dispose();
    h.adapter.closeSync();
  });

  it("patches all 7 SSE v5 entity events, calls queryBridge.invalidateWorkItem, and gates multiplexed Home SSE focus", async () => {
    let focusCalls = 0;
    const h = buildHarness((url, init) => {
      const parsed = new URL(url);
      if (parsed.pathname === "/api/live") {
        return Promise.resolve(
          sseStreamResponse(
            [
              'event: typing\ndata: {"turn":3,"agentId":"main","agentName":"Core","state":"thinking","startedAt":"2026-12-27T10:00:00Z","thinkingSteps":[]}\n\n',
            ],
            init.signal ?? undefined,
          ),
        );
      }
      if (parsed.pathname === "/api/live/focus" && init.method === "PUT") {
        focusCalls += 1;
        return Promise.resolve(jsonRes(200, { ok: true, room: 10, fullEphemeral: true }));
      }
      return Promise.resolve(jsonRes(404, {}));
    });

    const cancelThumbSpy = vi.spyOn(h.engine.idlePrefetch, "cancelThumbnails");
    const cancelAllSpy = vi.spyOn(h.engine.idlePrefetch, "cancel");
    const sid = "machine:sse";
    h.engine.hydrateSync(sid, 10);

    const events: SyncSseEvent[] = [
      {
        kind: "space_updated",
        seq: 1,
        spaceId: 2,
        space: { id: 2, name: "Product", kind: "shared", personal: false, createdAt: "2026-12-27T10:00:00Z" },
      },
      {
        kind: "room_updated",
        seq: 2,
        roomId: 10,
        room: {
          id: 10,
          name: "Launch",
          space: 2,
          kind: "ongoing",
          visibility: "public",
          active: true,
          busy: false,
          needs: 0,
          project: null,
          unread: 1,
        },
      },
      {
        kind: "agent_updated",
        seq: 3,
        agentId: "helper",
        agent: { id: "helper", name: "Helper", enabled: true, homeSpace: 2, principal: "owner" },
      },
      {
        kind: "group_info_updated",
        seq: 4,
        roomId: 10,
        member: {
          agentId: "helper",
          name: "Helper",
          homeSpaceId: 2,
          homeSpaceName: "Product",
          isGuest: true,
          isLead: false,
          joinedAt: "2026-12-27T10:00:00Z",
          mode: "listen",
          principalKind: "internal_specialist",
          scopeRole: "channel_guest",
          sharePastMessages: false,
          historyCutoffMessageId: 50,
          availabilityStatus: "active",
        },
      },
      {
        kind: "chat_message",
        seq: 5,
        roomId: 10,
        message: { id: 51, text: "Guest hello", mine: false, at: "2026-12-27T10:01:00Z", time: "10:01", isGuestAuthored: true },
      },
      {
        kind: "thread_updated",
        seq: 6,
        threadId: 90,
        thread: {
          id: 90,
          handle: "thread-90",
          title: "Check metrics",
          status: "active",
          statusLabel: "Active",
          statusSummary: "Running",
          surface: "silent",
          threadGroup: "active",
          threadState: "working",
          activity: "running",
          channelId: 10,
          spaceId: 2,
          createdAt: "2026-12-27T10:01:00Z",
          updatedAt: "2026-12-27T10:01:00Z",
        },
      },
      {
        kind: "approval_updated",
        seq: 7,
        approvalId: 400,
        approval: {
          id: 400,
          agent: "helper",
          approver: "owner",
          createdAt: "2026-12-27T10:01:00Z",
          kind: "action",
          state: "pending",
          title: "Approve run",
        } as unknown as Extract<SyncSseEvent, { kind: "approval_updated" }>["approval"],
      },
    ];

    for (const ev of events) h.engine.handleSseEntityEvent(sid, ev);
    // Duplicate seq ignored.
    h.engine.handleSseEntityEvent(sid, {
      kind: "chat_message",
      seq: 5,
      roomId: 10,
      message: { id: 51, text: "Dup", mine: false, at: "2026-12-27T10:01:00Z", time: "10:01" },
    });

    expect(h.mirror.getSyncMeta(sid)?.lastSeq).toBe(7);
    expect(h.mirror.listMessages(sid, 10)[0]?.text).toBe("Guest hello");
    expect(h.query.invalidatedWorkItems).toEqual([90]);

    // Active-turn ephemeral Home SSE event cancels thumbnails only (not text hydration).
    h.engine.setFocusedRoom(10);
    h.engine.startHomeStream(sid);
    await vi.waitFor(() => {
      expect(focusCalls).toBe(1);
      expect(h.engine.isHomeFocusSupported()).toBe(true);
      expect(cancelThumbSpy).toHaveBeenCalledTimes(1);
    });
    expect(cancelAllSpy).not.toHaveBeenCalled();

    h.engine.dispose();
    h.adapter.closeSync();
  });

  it("handles optimistic outbox reconciliation, enqueueSeen protection, and prioritizeRooms bypassing cooldown", async () => {
    let talkCalls = 0;
    const historyCalls: number[] = [];
    const h = buildHarness((url) => {
      const parsed = new URL(url);
      if (parsed.pathname === "/api/talk") {
        talkCalls += 1;
        return Promise.resolve(jsonRes(200, { ok: true, started: true, id: 600 }));
      }
      if (parsed.pathname === "/api/seen") {
        return Promise.resolve(jsonRes(200, { ok: true }));
      }
      if (parsed.pathname === "/api/history") {
        const room = Number(parsed.searchParams.get("room"));
        historyCalls.push(room);
        return Promise.resolve(
          jsonRes(200, { chat: [{ id: room * 10, text: `warmed-${room}`, mine: false, at: "2026-12-27T10:00:00Z", time: "10:00" }] }),
        );
      }
      return Promise.resolve(jsonRes(404, {}));
    });

    const sid = "machine:outbox";
    h.mirror.upsertRooms(sid, [
      { id: 1, name: "Main", active: true, busy: false, needs: 0, project: null, unread: 5, space: 1, lastId: 500 },
      { id: 2, name: "Warm", active: true, busy: false, needs: 0, project: null, unread: 0, space: 1, lastId: 20 },
    ]);
    h.mirror.upsertMessages(sid, 1, [{ id: 500, text: "Hello", mine: false, at: "2026-12-27T10:00:00Z", time: "10:00" }]);
    h.engine.hydrateSync(sid, 1);

    // Optimistic seen clears unread across mirror and queryBridge immediately.
    expect(h.engine.enqueueSeen(1, 500)).toBe(true);
    expect(h.mirror.getRoom(sid, 1)?.unreadCount).toBe(0);
    expect(h.query.roomStates.get(1)?.unread).toBe(false);

    // Optimistic send reconciles via client_id.
    const sent = h.engine.outbox.enqueueSendMessage(sid, { roomId: 1, text: "Reply", files: [], quotes: [] });
    expect(sent.optimisticMessage.id).toBeLessThan(0);
    await vi.waitFor(() => {
      expect(talkCalls).toBe(1);
      expect(h.engine.mirrorStore.getState().pendingByRoom[1]).toBeUndefined();
      expect(h.heldChats[1]?.map((m) => m.id)).toEqual([500, 600]);
    });

    // prioritizeRooms warms room 2 immediately and skips redundant re-fetch once fresh.
    await h.engine.prioritizeRooms(sid, [2]);
    await h.engine.prioritizeRooms(sid, [2]);
    expect(historyCalls).toEqual([2]);
    expect(h.engine.readCachedRoomChat(2, sid)?.messages.map((m) => m.text)).toEqual(["warmed-2"]);

    h.engine.dispose();
    h.adapter.closeSync();
  });

  it("dispatches pluggable outboxHandlers and registerOutboxHandler overrides with safe disposal", async () => {
    const adapter = createNodeSqliteAdapter(":memory:");
    const mirror = createMirrorDb(adapter);
    const received: string[] = [];
    const customReportReceipt = {
      ok: true,
      alreadyReported: false,
      reportId: 42,
      targetRoomId: 9,
      targetRoomName: "ops",
      reportMessageId: 500,
      sourceRoomId: 1,
      sourceMessageId: 77,
      receipt: {
        reportId: 42,
        targetRoomId: 9,
        targetRoomName: "ops",
        reportMessageId: 500,
        reportedAt: "2026-12-27T10:00:00Z",
        status: "open" as const,
      },
      incident: {} as never,
    };

    const http = new OpenSecondHttp({
      baseUrl: () => "https://home.example.com",
      fetch: () => Promise.resolve(jsonRes(404, {})),
    });

    const engine = createSyncEngine({
      mirror,
      api: makeApi(http),
      outboxHandlers: {
        create_note: (_serverId, item) => {
          received.push(`init:${item.kind}:${item.clientId}`);
          return Promise.resolve();
        },
        report_ops: (_serverId, item) => {
          received.push(`override:${item.kind}:${item.clientId}`);
          return Promise.resolve({ opsReportResponse: customReportReceipt });
        },
      },
    });

    const sid = "machine:custom-outbox";
    engine.hydrateSync(sid, 1);

    // Initial outboxHandlers dispatch both custom/extension kinds and report_ops without api.ops.
    engine.outbox.enqueueMutation(sid, "create_note", { text: "Saved" }, { clientId: "note-1" });
    engine.outbox.enqueueOpsReport(sid, {
      roomId: 1,
      messageId: 77,
      includeContext: false,
      digestVersion: 1,
      previewDigest: "ab".repeat(32),
      clientReportId: "rep-1",
      clientReportedAt: "2026-12-27T10:00:00Z",
    });

    await vi.waitFor(() => {
      expect(received).toContain("init:create_note:note-1");
      expect(received).toContain("override:report_ops:rep-1");
    });

    // Runtime registerOutboxHandler overrides and stale disposer cannot remove a newer replacement.
    const disposeFirst = engine.registerOutboxHandler("create_task", (_serverId, item) => {
      received.push(`first:${item.clientId}`);
      return Promise.resolve();
    });
    const disposeSecond = engine.registerOutboxHandler("create_task", (_serverId, item) => {
      received.push(`second:${item.clientId}`);
      return Promise.resolve();
    });
    disposeFirst();

    engine.outbox.enqueueMutation(sid, "create_task", { title: "Check" }, { clientId: "task-1" });
    await vi.waitFor(() => {
      expect(received).toContain("second:task-1");
    });
    expect(received).not.toContain("first:task-1");

    disposeSecond();
    engine.dispose();
    adapter.closeSync();
  });
});
