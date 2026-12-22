import { afterEach, describe, expect, it, vi } from "vitest";
import { buildPreviewState } from "./previewFixtures.ts";
import { createWorkspaceStore } from "./workspaceStore.ts";

const HUT = "http://home.test:18990";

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

afterEach(() => {
  vi.useRealTimers();
});

describe("workspaceStore room switching and stale-response guards", () => {
  it("fetches the destination room and switches SSE when navigating to another room", async () => {
    const stateRequests: number[] = [];
    const liveRequests: number[] = [];
    const fetchImpl = vi.fn((input: RequestInfo | URL) => {
      const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
      if (url.pathname === "/health") return Promise.resolve(json(200, { ok: true }));
      if (url.pathname === "/api/state") {
        const room = Number(url.searchParams.get("room") ?? 1);
        stateRequests.push(room);
        return Promise.resolve(json(200, makeRoomState(room, `msg-${room}`, room * 10)));
      }
      if (url.pathname === "/api/live") {
        liveRequests.push(Number(url.searchParams.get("room") ?? 1));
        return new Promise<Response>(() => undefined);
      }
      return Promise.resolve(json(200, { ok: true }));
    }) as unknown as typeof fetch;

    const store = createWorkspaceStore({ fetchImpl, demoMode: null });
    await store.getState().connect({ primaryUrl: HUT, accessToken: "tok" });
    stateRequests.length = 0;
    liveRequests.length = 0;

    store.getState().navigate({ kind: "room", roomId: 2 });

    await vi.waitFor(() => {
      expect(stateRequests).toContain(2);
      expect(liveRequests).toContain(2);
    });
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
});
