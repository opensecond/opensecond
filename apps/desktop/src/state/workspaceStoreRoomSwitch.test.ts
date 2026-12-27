import type { HydratedMirrorState, MirrorRoomRecord } from "@opensecond/client-sync/mappers";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { getDesktopBridge } from "@/platform/bridge.ts";
import type { OpenSecondBridge } from "@/shared/ipc.ts";
import { clearAllOfflineCache } from "./offlineCache.ts";
import { buildPreviewState } from "./previewFixtures.ts";
import { createWorkspaceStore } from "./workspaceStore.ts";

const HUT = "http://home.test:18990";
let originalBridge: OpenSecondBridge | undefined;

function makeBridgeMock(overrides: {
  cache?: Partial<OpenSecondBridge["cache"]>;
  mirror?: Partial<OpenSecondBridge["mirror"]>;
}): OpenSecondBridge {
  const base = getDesktopBridge();
  return {
    ...base,
    cache: {
      ...base.cache,
      ...overrides.cache,
    },
    mirror: {
      ...base.mirror,
      ...overrides.mirror,
    },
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
    space: 1,
    kind: "ongoing",
    visibility: "private",
    lastId: 10,
    lastAt: "2026-12-22T10:00:00.000Z",
    ...overrides.data,
  };
  return {
    serverId: HUT,
    id,
    spaceId: data.space ?? 1,
    parentId: data.parent ?? null,
    taskId: data.task ?? null,
    name: data.name,
    kind: data.kind ?? "ongoing",
    visibility: data.visibility ?? "private",
    archived: !data.active,
    starred: Boolean(data.starred),
    unreadCount: data.unread,
    needsCount: data.needs,
    lastMessageId: data.lastId ?? null,
    lastMessagePreview: data.last ?? null,
    lastMessageAt: data.lastAt ?? null,
    lastMine: Boolean(data.lastMine),
    leadAgentId: data.leadAgentId ?? null,
    groupBrief: data.groupBrief ?? null,
    groupBriefVersion: data.groupBriefVersion ?? 0,
    groupBriefUpdatedBy: data.groupBriefUpdatedBy ?? null,
    notificationMode: data.notifications?.mode ?? null,
    oldestLoadedMsgId: null,
    newestLoadedMsgId: null,
    hasEarlier: true,
    updatedAt: data.lastAt ?? "2026-12-22T10:00:00.000Z",
    deletedAt: null,
    ...overrides,
    data,
  };
}

function makeHydratedMirror(roomId: number, text: string, id: number): HydratedMirrorState {
  const room = makeMirrorRoom(roomId, {
    lastMessageId: id,
    oldestLoadedMsgId: id,
    newestLoadedMsgId: id,
    data: { id, name: "Main", active: true, busy: false, needs: 0, unread: 0, space: 1, lastId: id },
  });
  return {
    syncMeta: {
      serverId: HUT,
      lastSeq: 5,
      bootstrapAt: "2026-12-22T09:00:00.000Z",
      schemaVersion: 1,
      serverSchemaEpoch: null,
      etag: null,
      updatedAt: "2026-12-22T09:00:00.000Z",
    },
    spaces: [
      {
        serverId: HUT,
        id: 1,
        name: "Personal",
        kind: "personal",
        icon: null,
        isPersonal: true,
        sortOrder: 0,
        archived: false,
        data: { id: 1, name: "Personal", kind: "personal", personal: true, createdAt: "2026-12-20T00:00:00.000Z" },
        updatedAt: "2026-12-20T00:00:00.000Z",
        deletedAt: null,
      },
    ],
    rooms: [room],
    agents: [],
    roomMembersByRoom: {},
    activeMessages: [{ id, mine: false, time: "09:00", at: "2026-12-22T09:00:00.000Z", text }],
    threads: [],
    drafts: [],
    pendingOutbox: [],
    entities: [
      {
        serverId: HUT,
        kind: "state_envelope",
        entityKey: "workspace",
        roomId: null,
        payload: {
          on: true,
          room: roomId,
          emberName: { name: "Mirror Ember", custom: false, at: null },
        },
        etag: null,
        syncSeq: 5,
        updatedAt: "2026-12-22T09:00:00.000Z",
        expiresAt: null,
      },
    ],
  };
}

function json(status: number, body: unknown, headers: Record<string, string> = {}): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json", ...headers },
  });
}

function makeRoomState(room: number, text: string, id: number, roomsOverride?: ReturnType<typeof buildPreviewState>["rooms"]) {
  const base = buildPreviewState(room, null);
  return {
    ...base,
    room,
    chat: [{ id, mine: false, time: "now", at: "2026-12-22T10:00:00.000Z", text }],
    rooms: roomsOverride ?? [
      { ...(base.rooms?.[0] ?? { id: 1, name: "Main", unread: 0, needs: 0, busy: false, active: true }), id: 1, lastId: 10 },
      { ...(base.rooms?.[1] ?? { id: 2, name: "Room 2", unread: 0, needs: 0, busy: false, active: true }), id: 2, lastId: 20 },
    ],
  };
}

beforeEach(() => {
  originalBridge = window.opensecond;
});

afterEach(async () => {
  vi.useRealTimers();
  await clearAllOfflineCache().catch(() => undefined);
  if (originalBridge) {
    window.opensecond = originalBridge;
  } else {
    delete window.opensecond;
  }
});

describe("workspaceStore room switching and stale-response guards", () => {
  it("fetches the destination room and updates live focus without reopening SSE when navigating to another room", async () => {
    const stateRequests: number[] = [];
    const liveUrls: URL[] = [];
    const focusBodies: { streamId: string; room: number | null }[] = [];
    const encoder = new TextEncoder();
    const fetchImpl = vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
      const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
      if (url.pathname === "/health") return Promise.resolve(json(200, { ok: true }));
      if (url.pathname === "/api/state") {
        const room = Number(url.searchParams.get("room") ?? 1);
        stateRequests.push(room);
        return Promise.resolve(json(200, makeRoomState(room, `msg-${room}`, room * 10)));
      }
      if (url.pathname === "/api/live") {
        liveUrls.push(url);
        const stream = new ReadableStream<Uint8Array>({
          start(ctrl) {
            ctrl.enqueue(encoder.encode(": connected\n\n"));
            init?.signal?.addEventListener("abort", () => {
              try {
                ctrl.close();
              } catch {
                // Already closed
              }
            });
          },
        });
        return Promise.resolve(new Response(stream, { status: 200, headers: { "Content-Type": "text/event-stream" } }));
      }
      if (url.pathname === "/api/live/focus" && init?.method === "PUT") {
        const body = JSON.parse(typeof init.body === "string" ? init.body : "{}") as { streamId: string; room: number | null };
        focusBodies.push(body);
        return Promise.resolve(json(200, { ok: true, room: body.room, fullEphemeral: true }));
      }
      return Promise.resolve(json(200, { ok: true }));
    }) as unknown as typeof fetch;

    const store = createWorkspaceStore({ fetchImpl, demoMode: null });
    await store.getState().connect({ primaryUrl: HUT, accessToken: "tok" });
    await vi.waitFor(() => expect(liveUrls).toHaveLength(1));
    const streamId = liveUrls[0]?.searchParams.get("streamId");
    stateRequests.length = 0;

    store.getState().navigate({ kind: "room", roomId: 2 });

    await vi.waitFor(() => {
      expect(stateRequests).toContain(2);
      expect(focusBodies).toEqual([{ streamId, room: 2 }]);
    });
    expect(liveUrls).toHaveLength(1);
    expect(store.getState().activeRoom).toBe(2);
    expect(store.getState().route).toEqual({ kind: "room", roomId: 2 });
    store.getState().dispose();
  });

  it("refreshes the active room when a deep link points to the room already open", async () => {
    const stateRequests: number[] = [];
    const fetchImpl = vi.fn((input: RequestInfo | URL) => {
      const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
      if (url.pathname === "/health") return Promise.resolve(json(200, { ok: true }));
      if (url.pathname === "/api/state") {
        const room = Number(url.searchParams.get("room") ?? 1);
        stateRequests.push(room);
        return Promise.resolve(json(200, makeRoomState(room, `msg-${stateRequests.length}`, stateRequests.length)));
      }
      if (url.pathname === "/api/live") return new Promise<Response>(() => undefined);
      return Promise.resolve(json(200, { ok: true }));
    }) as unknown as typeof fetch;

    const store = createWorkspaceStore({ fetchImpl, demoMode: null });
    await store.getState().connect({ primaryUrl: HUT, accessToken: "tok" });
    stateRequests.length = 0;

    expect(store.getState().handleDeepLink("opensecond://chat/1")).toBe(true);
    await vi.waitFor(() => expect(stateRequests).toEqual([1]));
    store.getState().dispose();
  });

  it("does not overwrite the active room's state when a slow response for the previous room arrives late", async () => {
    let resolveRoom1Late!: (res: Response) => void;
    let room1Calls = 0;
    const fetchImpl = vi.fn((input: RequestInfo | URL) => {
      const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
      if (url.pathname === "/health") return Promise.resolve(json(200, { ok: true }));
      if (url.pathname === "/api/state") {
        const room = Number(url.searchParams.get("room") ?? 1);
        if (room === 1) {
          room1Calls += 1;
          if (room1Calls === 1) return Promise.resolve(json(200, makeRoomState(1, "room1-initial", 10)));
          return new Promise<Response>((resolve) => {
            resolveRoom1Late = resolve;
          });
        }
        return Promise.resolve(json(200, makeRoomState(2, "room2-fresh", 20)));
      }
      if (url.pathname === "/api/live") return new Promise<Response>(() => undefined);
      return Promise.resolve(json(200, { ok: true }));
    }) as unknown as typeof fetch;

    const store = createWorkspaceStore({ fetchImpl, demoMode: null });
    await store.getState().connect({ primaryUrl: HUT, accessToken: "tok" });

    // Start slow refresh for room 1, then switch to room 2 before it settles.
    const slowRoom1 = store.getState().refreshRoomState(1);
    store.getState().navigate({ kind: "room", roomId: 2 });
    await vi.waitFor(() => expect(store.getState().state?.room).toBe(2));
    expect(store.getState().state?.chat[0]?.text).toBe("room2-fresh");

    resolveRoom1Late(json(200, makeRoomState(1, "room1-late", 11)));
    await slowRoom1;

    expect(store.getState().activeRoom).toBe(2);
    expect(store.getState().state?.room).toBe(2);
    expect(store.getState().state?.chat[0]?.text).toBe("room2-fresh");
    expect(store.getState().roomMessages[1]?.at(-1)?.text).toBe("room1-late");
    store.getState().dispose();
  });

  it("hydrates cold state from mirror before /api/state arrives, skips legacy read, and reconciles live state", async () => {
    const readWorkspace = vi.fn(() => Promise.resolve(null));
    const readRoom = vi.fn(() => Promise.resolve(null));
    const hydrateColdState = vi.fn(() => Promise.resolve(makeHydratedMirror(1, "Mirror cold message", 42)));
    const ingestLegacyState = vi.fn(() => Promise.resolve(true));
    window.opensecond = makeBridgeMock({
      cache: { readWorkspace, readRoom },
      mirror: { hydrateColdState, ingestLegacyState },
    });

    let resolveState!: (res: Response) => void;
    const fetchImpl = vi.fn((input: RequestInfo | URL) => {
      const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
      if (url.pathname === "/health") return Promise.resolve(json(200, { ok: true }));
      if (url.pathname === "/api/state") {
        return new Promise<Response>((resolve) => {
          resolveState = resolve;
        });
      }
      if (url.pathname === "/api/live") return new Promise<Response>(() => undefined);
      return Promise.resolve(json(200, { ok: true }));
    }) as unknown as typeof fetch;

    const store = createWorkspaceStore({ fetchImpl, demoMode: null });
    const connectPromise = store.getState().connect({ primaryUrl: HUT, accessToken: "tok" });

    await vi.waitFor(() => expect(store.getState().roomMessages[1]?.[0]?.text).toBe("Mirror cold message"));
    expect(hydrateColdState).toHaveBeenCalledWith(HUT, 1, 200);
    expect(readWorkspace).not.toHaveBeenCalled();
    expect(readRoom).not.toHaveBeenCalled();
    expect(store.getState().state?.emberName?.name).toBe("Mirror Ember");
    expect(store.getState().spaces.map((s) => s.name)).toEqual(["Personal"]);

    const liveState = makeRoomState(1, "Live message", 43);
    liveState.emberName = { name: "Live Ember", custom: false, at: null };
    resolveState(json(200, liveState));
    await connectPromise;

    expect(store.getState().state?.emberName?.name).toBe("Live Ember");
    expect(store.getState().roomMessages[1]?.map((m) => m.id)).toEqual([42, 43]);
    expect(ingestLegacyState).toHaveBeenCalledWith(HUT, 1, expect.objectContaining({ room: 1 }));
    store.getState().dispose();
  });

  it("falls back to legacy offlineCache when mirror returns null", async () => {
    const hydrateColdState = vi.fn(() => Promise.resolve(null));
    const readWorkspace = vi.fn(() =>
      Promise.resolve({
        serverUrl: HUT,
        activeRoom: 1,
        savedAt: "2026-12-22T09:00:00.000Z",
        state: makeRoomState(1, "Legacy cold message", 15),
      }),
    );
    const readRoom = vi.fn(() =>
      Promise.resolve({
        serverUrl: HUT,
        roomId: 1,
        savedAt: "2026-12-22T09:00:00.000Z",
        messages: [{ id: 15, mine: false, time: "09:00", at: "2026-12-22T09:00:00.000Z", text: "Legacy cold message" }],
      }),
    );
    window.opensecond = makeBridgeMock({
      cache: { readWorkspace, readRoom },
      mirror: { hydrateColdState },
    });

    let resolveState!: (res: Response) => void;
    const fetchImpl = vi.fn((input: RequestInfo | URL) => {
      const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
      if (url.pathname === "/health") return Promise.resolve(json(200, { ok: true }));
      if (url.pathname === "/api/state") {
        return new Promise<Response>((resolve) => {
          resolveState = resolve;
        });
      }
      if (url.pathname === "/api/live") return new Promise<Response>(() => undefined);
      return Promise.resolve(json(200, { ok: true }));
    }) as unknown as typeof fetch;

    const store = createWorkspaceStore({ fetchImpl, demoMode: null });
    const connectPromise = store.getState().connect({ primaryUrl: HUT, accessToken: "tok" });

    await vi.waitFor(() => expect(store.getState().roomMessages[1]?.[0]?.text).toBe("Legacy cold message"));
    expect(hydrateColdState).toHaveBeenCalled();
    expect(readWorkspace).toHaveBeenCalledWith(HUT);
    expect(readRoom).toHaveBeenCalledWith(HUT, 1);

    resolveState(json(200, makeRoomState(1, "Fresh live message", 16)));
    await connectPromise;
    expect(store.getState().roomMessages[1]?.map((m) => m.id)).toEqual([15, 16]);
    store.getState().dispose();
  });

  it("preloads top rooms and open threads with bounded concurrency, skips fresh mirror rooms, and preloads on space switch", async () => {
    const upsertRoomMessages = vi.fn(() => Promise.resolve(true));
    const listRoomMessages = vi.fn((_server: string, roomId: number) =>
      roomId === 3
        ? Promise.resolve([{ id: 30, mine: false, time: "10:00", at: "2026-12-22T10:00:00.000Z", text: "Fresh mirror room 3" }])
        : Promise.resolve([]),
    );
    const getRoom = vi.fn((_server: string, roomId: number) =>
      roomId === 3
        ? Promise.resolve(
            makeMirrorRoom(3, {
              lastMessageId: 30,
              oldestLoadedMsgId: 30,
              newestLoadedMsgId: 30,
              data: { id: 3, name: "Fresh", active: true, busy: false, needs: 0, unread: 0, space: 1, lastId: 30 },
            }),
          )
        : Promise.resolve(null),
    );
    window.opensecond = makeBridgeMock({
      mirror: { getRoom, listRoomMessages, upsertRoomMessages },
    });

    const historyCalls: number[] = [];
    let activeHistory = 0;
    let maxHistory = 0;
    const rooms = [
      {
        id: 1,
        name: "Main",
        active: true,
        busy: false,
        needs: 0,
        unread: 0,
        space: 1,
        kind: "ongoing",
        lastId: 10,
        lastAt: "2026-12-22T12:00:00.000Z",
      },
      {
        id: 2,
        name: "Design",
        active: true,
        busy: false,
        needs: 0,
        unread: 0,
        space: 1,
        kind: "ongoing",
        lastId: 20,
        lastAt: "2026-12-22T11:50:00.000Z",
      },
      {
        id: 3,
        name: "Fresh",
        active: true,
        busy: false,
        needs: 0,
        unread: 0,
        space: 1,
        kind: "ongoing",
        lastId: 30,
        lastAt: "2026-12-22T11:40:00.000Z",
      },
      {
        id: 4,
        name: "DM",
        active: true,
        busy: false,
        needs: 0,
        unread: 0,
        space: 1,
        kind: "ongoing",
        lastId: 40,
        lastAt: "2026-12-22T11:30:00.000Z",
      },
      {
        id: 5,
        name: "Thread 5",
        active: true,
        busy: false,
        needs: 0,
        unread: 0,
        space: 1,
        kind: "bounded",
        parent: 2,
        task: 9,
        lastId: 50,
        lastAt: "2026-12-22T11:20:00.000Z",
      },
      ...Array.from({ length: 17 }, (_, idx) => {
        const id = 10 + idx;
        return {
          id,
          name: `Extra ${id}`,
          active: true,
          busy: false,
          needs: 0,
          unread: 0,
          space: 1,
          kind: "ongoing",
          lastId: id * 10,
          lastAt: `2026-12-22T11:${String(19 - idx).padStart(2, "0")}:00.000Z`,
        };
      }),
      {
        id: 6,
        name: "Space 2 Room",
        active: true,
        busy: false,
        needs: 0,
        unread: 0,
        space: 2,
        kind: "ongoing",
        lastId: 60,
        lastAt: "2026-12-22T10:00:00.000Z",
      },
    ];
    const fetchImpl = vi.fn((input: RequestInfo | URL) => {
      const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
      if (url.pathname === "/health") return Promise.resolve(json(200, { ok: true }));
      if (url.pathname === "/api/state") {
        const room = Number(url.searchParams.get("room") ?? 1);
        return Promise.resolve(json(200, makeRoomState(room, `msg-${room}`, room * 10, rooms)));
      }
      if (url.pathname === "/api/history") {
        const room = Number(url.searchParams.get("room") ?? 0);
        historyCalls.push(room);
        activeHistory += 1;
        maxHistory = Math.max(maxHistory, activeHistory);
        return new Promise<Response>((resolve) => {
          setTimeout(() => {
            activeHistory -= 1;
            resolve(
              json(200, {
                chat: [{ id: room * 10, mine: false, time: "11:00", at: "2026-12-22T11:00:00.000Z", text: `Preloaded room ${room}` }],
              }),
            );
          }, 15);
        });
      }
      if (url.pathname === "/api/live") return new Promise<Response>(() => undefined);
      return Promise.resolve(json(200, { ok: true }));
    }) as unknown as typeof fetch;

    const store = createWorkspaceStore({ fetchImpl, demoMode: null });
    await store.getState().connect({ primaryUrl: HUT, accessToken: "tok" });

    await vi.waitFor(() => {
      expect(store.getState().roomMessages[2]?.[0]?.text).toBe("Preloaded room 2");
      expect(store.getState().roomMessages[3]?.[0]?.text).toBe("Fresh mirror room 3");
      expect(store.getState().roomMessages[4]?.[0]?.text).toBe("Preloaded room 4");
      expect(store.getState().roomMessages[5]?.[0]?.text).toBe("Preloaded room 5");
    });

    expect(historyCalls).not.toContain(1);
    expect(historyCalls).not.toContain(3);
    expect(maxHistory).toBeLessThanOrEqual(2);
    expect(upsertRoomMessages).toHaveBeenCalledWith(HUT, 2, [expect.objectContaining({ id: 20, text: "Preloaded room 2" })], {
      hasEarlier: false,
    });

    // Preloaded room renders immediately on switch while /api/state refreshes in the background.
    store.getState().selectRoom(2);
    expect(store.getState().roomMessages[2]?.[0]?.text).toBe("Preloaded room 2");

    // Switching spaces triggers preload for rooms in that space.
    historyCalls.length = 0;
    store.getState().setActiveSpaceId(2);
    await vi.waitFor(() => {
      expect(historyCalls).toContain(6);
      expect(store.getState().roomMessages[6]?.[0]?.text).toBe("Preloaded room 6");
    });
    store.getState().dispose();
  });

  it("aborts in-flight preload and clears mirror on disconnect, hut switch, preview mode, and sign-out", async () => {
    const clearCache = vi.fn(() => Promise.resolve());
    const clearMirror = vi.fn(() => Promise.resolve());
    window.opensecond = makeBridgeMock({
      cache: { clearServer: clearCache },
      mirror: { clearServer: clearMirror },
    });

    const historySignals: AbortSignal[] = [];
    const rooms = [
      { id: 1, name: "Main", active: true, busy: false, needs: 0, unread: 0, space: 1, kind: "ongoing", lastId: 10 },
      { id: 2, name: "Design", active: true, busy: false, needs: 0, unread: 0, space: 1, kind: "ongoing", lastId: 20 },
    ];
    const fetchImpl = vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
      const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
      if (url.pathname === "/health") return Promise.resolve(json(200, { ok: true }));
      if (url.pathname === "/api/state") {
        return Promise.resolve(json(200, makeRoomState(1, "main-msg", 10, rooms)));
      }
      if (url.pathname === "/api/history") {
        if (init?.signal) historySignals.push(init.signal);
        return new Promise<Response>(() => undefined);
      }
      if (url.pathname === "/api/live") return new Promise<Response>(() => undefined);
      return Promise.resolve(json(200, { ok: true }));
    }) as unknown as typeof fetch;

    const store = createWorkspaceStore({ fetchImpl, demoMode: null });
    await store.getState().connect({ primaryUrl: HUT, accessToken: "tok" });
    await vi.waitFor(() => expect(historySignals.length).toBeGreaterThan(0));
    expect(historySignals[0]?.aborted).toBe(false);

    store.getState().enablePreviewDemo(null);
    expect(historySignals[0]?.aborted).toBe(true);

    // Reconnect and verify hut switch aborts preload and clears previous server mirror + legacy cache.
    historySignals.length = 0;
    await store.getState().connect({ primaryUrl: HUT, accessToken: "tok" });
    await vi.waitFor(() => expect(historySignals.length).toBeGreaterThan(0));
    const otherHut = "http://other.test:18990";
    await store.getState().connect({ primaryUrl: otherHut, accessToken: "tok-2" });
    expect(historySignals[0]?.aborted).toBe(true);
    expect(clearCache).toHaveBeenCalledWith(HUT);
    expect(clearMirror).toHaveBeenCalledWith(HUT);

    // Disconnect clears the current server's mirror + legacy cache.
    store.getState().disconnect();
    expect(clearCache).toHaveBeenCalledWith(otherHut);
    expect(clearMirror).toHaveBeenCalledWith(otherHut);

    // Sign-out (401 refresh refusal) clears mirror + legacy cache immediately.
    clearCache.mockClear();
    clearMirror.mockClear();
    const signOutFetch = vi.fn((input: RequestInfo | URL) => {
      const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
      if (url.pathname === "/health") return Promise.resolve(json(200, { ok: true }));
      if (url.pathname === "/api/auth/refresh") return Promise.resolve(json(401, { ok: false, status: 401, error: "revoked" }));
      if (url.pathname === "/api/state") return Promise.resolve(json(401, { error: "sign in", signIn: true }));
      return Promise.resolve(json(200, { ok: true }));
    }) as unknown as typeof fetch;
    const signOutStore = createWorkspaceStore({ fetchImpl: signOutFetch, demoMode: null });
    await signOutStore.getState().connect({
      primaryUrl: HUT,
      accessToken: "expired",
      session: { serverUrl: HUT, accessToken: "expired", refreshToken: "bad-ref", deviceId: 1 },
    });
    expect(signOutStore.getState().connectionMode).toBe("signed_out");
    expect(clearCache).toHaveBeenCalledWith(HUT);
    expect(clearMirror).toHaveBeenCalledWith(HUT);
    signOutStore.getState().dispose();
    store.getState().dispose();
  });

  it("reads mirror first on unpreloaded room switch and falls back to legacy cache only when mirror is empty", async () => {
    const listRoomMessages = vi.fn((_server: string, roomId: number) =>
      roomId === 2
        ? Promise.resolve([{ id: 22, mine: false, time: "10:00", at: "2026-12-22T10:00:00.000Z", text: "Mirror room 2" }])
        : Promise.resolve([]),
    );
    const getRoom = vi.fn(() => Promise.resolve(null));
    const readRoom = vi.fn((_server: string, roomId: number) =>
      roomId === 3
        ? Promise.resolve({
            serverUrl: HUT,
            roomId: 3,
            savedAt: "2026-12-22T10:00:00.000Z",
            messages: [{ id: 33, mine: false, time: "10:00", at: "2026-12-22T10:00:00.000Z", text: "Legacy room 3" }],
          })
        : Promise.resolve(null),
    );
    window.opensecond = makeBridgeMock({
      cache: { readRoom },
      mirror: { listRoomMessages, getRoom },
    });

    const fetchImpl = vi.fn((input: RequestInfo | URL) => {
      const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
      if (url.pathname === "/health") return Promise.resolve(json(200, { ok: true }));
      if (url.pathname === "/api/state") {
        const room = Number(url.searchParams.get("room") ?? 1);
        if (room === 1) return Promise.resolve(json(200, makeRoomState(1, "room-1", 10, [])));
        return new Promise<Response>(() => undefined);
      }
      if (url.pathname === "/api/live") return new Promise<Response>(() => undefined);
      return Promise.resolve(json(200, { ok: true }));
    }) as unknown as typeof fetch;

    const store = createWorkspaceStore({ fetchImpl, demoMode: null });
    await store.getState().connect({ primaryUrl: HUT, accessToken: "tok" });

    store.getState().selectRoom(2);
    await vi.waitFor(() => expect(store.getState().roomMessages[2]?.[0]?.text).toBe("Mirror room 2"));
    expect(listRoomMessages).toHaveBeenCalledWith(HUT, 2, 200);
    expect(readRoom).not.toHaveBeenCalledWith(HUT, 2);

    store.getState().selectRoom(3);
    await vi.waitFor(() => expect(store.getState().roomMessages[3]?.[0]?.text).toBe("Legacy room 3"));
    expect(listRoomMessages).toHaveBeenCalledWith(HUT, 3, 200);
    expect(readRoom).toHaveBeenCalledWith(HUT, 3);
    store.getState().dispose();
  });

  it("bulk-hydrates top-N rooms via hydrateTopRooms in 1 IPC call for instant room switching", async () => {
    const readWorkspace = vi.fn(() => Promise.resolve(null));
    const readRoom = vi.fn(() => Promise.resolve(null));
    const listRoomMessages = vi.fn(() => Promise.resolve([]));
    const hydrateColdState = vi.fn(() => Promise.resolve(null));
    const hydrateTopRooms = vi.fn(() =>
      Promise.resolve({
        ...makeHydratedMirror(1, "Top room 1 message", 101),
        roomMessagesByRoom: {
          1: [{ id: 101, mine: false, time: "09:00", at: "2026-12-22T09:00:00.000Z", text: "Top room 1 message" }],
          2: [{ id: 201, mine: true, time: "09:05", at: "2026-12-22T09:05:00.000Z", text: "Top room 2 message" }],
          3: [{ id: 301, mine: false, time: "09:06", at: "2026-12-22T09:06:00.000Z", text: "Top room 3 message" }],
        },
        roomHasEarlierByRoom: { 1: true, 2: false, 3: true },
      }),
    );
    window.opensecond = makeBridgeMock({
      cache: { readWorkspace, readRoom },
      mirror: { hydrateTopRooms, hydrateColdState, listRoomMessages },
    });

    const fetchImpl = vi.fn((input: RequestInfo | URL) => {
      const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
      if (url.pathname === "/health") return Promise.resolve(json(200, { ok: true }));
      if (url.pathname === "/api/state") return new Promise<Response>(() => undefined);
      if (url.pathname === "/api/live") return new Promise<Response>(() => undefined);
      return Promise.resolve(json(200, { ok: true }));
    }) as unknown as typeof fetch;

    const store = createWorkspaceStore({ fetchImpl, demoMode: null });
    store
      .getState()
      .connect({ primaryUrl: HUT, accessToken: "tok" })
      .catch(() => undefined);

    await vi.waitFor(() => {
      expect(store.getState().roomMessages[1]?.[0]?.text).toBe("Top room 1 message");
      expect(store.getState().roomMessages[2]?.[0]?.text).toBe("Top room 2 message");
      expect(store.getState().roomMessages[3]?.[0]?.text).toBe("Top room 3 message");
    });
    expect(hydrateTopRooms).toHaveBeenCalledTimes(1);
    expect(hydrateColdState).not.toHaveBeenCalled();
    expect(readWorkspace).not.toHaveBeenCalled();
    expect(readRoom).not.toHaveBeenCalled();
    expect(store.getState().roomHasEarlier[2]).toBe(false);
    expect(store.getState().roomHasEarlier[3]).toBe(true);

    // Switching to room 2 is instant in memory with zero extra mirror reads.
    store.getState().selectRoom(2);
    expect(store.getState().roomMessages[2]?.[0]?.text).toBe("Top room 2 message");
    expect(listRoomMessages).not.toHaveBeenCalled();
    store.getState().dispose();
  });

  it("skips legacy JSON dual-writes on applyServerState when SQLite mirror is active", async () => {
    vi.useFakeTimers();
    const writeWorkspace = vi.fn(() => Promise.resolve());
    const writeRoom = vi.fn(() => Promise.resolve());
    const ingestLegacyState = vi.fn(() => Promise.resolve(true));
    const upsertRoomMessages = vi.fn(() => Promise.resolve(true));
    window.opensecond = makeBridgeMock({
      cache: { writeWorkspace, writeRoom },
      mirror: { ingestLegacyState, upsertRoomMessages },
    });

    const fetchImpl = vi.fn((input: RequestInfo | URL) => {
      const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
      if (url.pathname === "/health") return Promise.resolve(json(200, { ok: true }));
      if (url.pathname === "/api/state") return Promise.resolve(json(200, makeRoomState(1, "mirror-only", 10)));
      if (url.pathname === "/api/live") return new Promise<Response>(() => undefined);
      return Promise.resolve(json(200, { ok: true }));
    }) as unknown as typeof fetch;

    const store = createWorkspaceStore({ fetchImpl, demoMode: null });
    await store.getState().connect({ primaryUrl: HUT, accessToken: "tok" });
    await vi.advanceTimersByTimeAsync(400);

    expect(ingestLegacyState).toHaveBeenCalledWith(HUT, 1, expect.objectContaining({ room: 1 }));
    expect(writeWorkspace).not.toHaveBeenCalled();
    expect(writeRoom).not.toHaveBeenCalled();
    store.getState().dispose();
  });

  it("enforces bounded RAM LRU across room switches while protecting drafts and live turns", async () => {
    const fetchImpl = vi.fn((input: RequestInfo | URL) => {
      const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
      if (url.pathname === "/health") return Promise.resolve(json(200, { ok: true }));
      if (url.pathname === "/api/state") {
        const room = Number(url.searchParams.get("room") ?? 1);
        return Promise.resolve(json(200, makeRoomState(room, `r${room}-msg`, room)));
      }
      if (url.pathname === "/api/live") return new Promise<Response>(() => undefined);
      return Promise.resolve(json(200, { ok: true }));
    }) as unknown as typeof fetch;

    const store = createWorkspaceStore({ fetchImpl, demoMode: null });
    await store.getState().connect({ primaryUrl: HUT, accessToken: "tok" });

    // Protect room 2 with a draft and room 3 with a live turn.
    store.getState().setDraft(2, "keep me");
    store.getState().liveState.set(3, { turn: 7, startedAt: "2026-12-27T10:00:00.000Z", text: "working" });

    // Seed room 1 with > 200 messages; switching away trims it to newest 200 with hasEarlier = true.
    store.setState((s) => ({
      roomMessages: {
        ...s.roomMessages,
        1: Array.from({ length: 240 }, (_, i) => ({
          id: i + 1,
          mine: false,
          time: "10:00",
          at: "2026-12-27T10:00:00.000Z",
          text: `m${i + 1}`,
        })),
      },
      roomHasEarlier: { ...s.roomHasEarlier, 1: false },
    }));

    for (let roomId = 2; roomId <= 45; roomId += 1) {
      store.getState().selectRoom(roomId);
      store.setState((s) => ({
        roomMessages: {
          ...s.roomMessages,
          [roomId]: [{ id: roomId * 10, mine: false, time: "10:00", at: "2026-12-27T10:00:00.000Z", text: `r${roomId}` }],
        },
      }));
    }
    store.getState().selectRoom(46);

    const state = store.getState();
    expect(Object.keys(state.roomMessages).length).toBeLessThanOrEqual(40);
    expect(state.roomMessages[2]).toBeDefined();
    expect(state.roomMessages[3]).toBeDefined();
    expect(state.roomMessages[1]).toBeUndefined();
    store.getState().dispose();
  });
});
