import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { getDesktopBridge } from "@/platform/bridge.ts";
import type { OpenSecondBridge } from "@/shared/ipc.ts";
import { clearAllOfflineCache } from "./offlineCache.ts";
import { buildPreviewState } from "./previewFixtures.ts";
import { saveQuietHours } from "./quietHours.ts";
import { createWorkspaceStore } from "./workspaceStore.ts";

const HUT = "http://home-live.test:18990";
const encoder = new TextEncoder();
let originalBridge: OpenSecondBridge | undefined;

function json(status: number, body: unknown, headers: Record<string, string> = {}): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json", ...headers },
  });
}

function makeRoomState(room: number, id: number, text: string) {
  const base = buildPreviewState(room, null);
  return {
    ...base,
    room,
    chat: [{ id, mine: false, time: "10:00", at: "2026-12-27T10:00:00.000Z", text }],
    rooms: [
      { id: 1, name: "Main", active: true, busy: false, needs: 0, unread: 0, space: 1, kind: "direct", lastId: 10, last: "hi" },
      { id: 2, name: "Design", active: true, busy: false, needs: 0, unread: 0, space: 1, kind: "ongoing", lastId: 20, last: "spec" },
      { id: 3, name: "Ops", active: true, busy: false, needs: 0, unread: 0, space: 1, kind: "ongoing", lastId: 30, last: "old" },
    ],
  };
}

function openSseStream(signal?: AbortSignal | null) {
  let controller!: ReadableStreamDefaultController<Uint8Array>;
  const stream = new ReadableStream<Uint8Array>({
    start(ctrl) {
      controller = ctrl;
      ctrl.enqueue(encoder.encode(": connected\n\n"));
      signal?.addEventListener("abort", () => {
        try {
          ctrl.close();
        } catch {
          // Already closed
        }
      });
    },
  });
  return {
    response: new Response(stream, { status: 200, headers: { "Content-Type": "text/event-stream" } }),
    send: (event: string, data: unknown, id?: number) => {
      const idLine = id !== undefined ? `id: ${id}\n` : "";
      controller.enqueue(encoder.encode(`${idLine}event: ${event}\ndata: ${JSON.stringify(data)}\n\n`));
    },
    close: () => {
      try {
        controller.close();
      } catch {
        // Already closed
      }
    },
  };
}

beforeEach(() => {
  originalBridge = window.opensecond;
  saveQuietHours({ enabled: false, start: "22:30", end: "07:30" });
});

afterEach(async () => {
  localStorage.removeItem("opensecond.quietHours.v1");
  await clearAllOfflineCache().catch(() => undefined);
  if (originalBridge) window.opensecond = originalBridge;
  else delete window.opensecond;
});

describe("multiplexed Home SSE (followHomeLive + setLiveFocus)", () => {
  it("opens one persistent Home SSE stream, switches focus via PUT /api/live/focus without reopening SSE, handles cross-room frames and notifications", async () => {
    const notify = vi.fn().mockResolvedValue(undefined);
    const upsertRoomMessages = vi.fn(() => Promise.resolve(true));
    const baseBridge = getDesktopBridge();
    window.opensecond = {
      ...baseBridge,
      shell: { ...baseBridge.shell, notify },
      mirror: { ...baseBridge.mirror, upsertRoomMessages },
    };

    const liveUrls: URL[] = [];
    const focusBodies: { streamId: string; room: number | null }[] = [];
    const stateRequests: number[] = [];
    let currentSse!: ReturnType<typeof openSseStream>;
    let serverSpaces: { id: number; name: string; kind: string; personal: boolean; createdAt: string }[] = [];

    const fetchImpl = vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
      const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
      if (url.pathname === "/health") return Promise.resolve(json(200, { ok: true }));
      if (url.pathname === "/api/state") {
        const room = Number(url.searchParams.get("room") ?? 1);
        stateRequests.push(room);
        return Promise.resolve(json(200, makeRoomState(room, room * 10, `msg-${room}`)));
      }
      if (url.pathname === "/api/live") {
        liveUrls.push(url);
        currentSse = openSseStream(init?.signal);
        return Promise.resolve(currentSse.response);
      }
      if (url.pathname === "/api/live/focus" && init?.method === "PUT") {
        const body = JSON.parse(typeof init.body === "string" ? init.body : "{}") as { streamId: string; room: number | null };
        focusBodies.push(body);
        return Promise.resolve(json(200, { ok: true, room: body.room, fullEphemeral: true }));
      }
      if (url.pathname === "/api/spaces") return Promise.resolve(json(200, { spaces: serverSpaces }));
      return Promise.resolve(json(200, { ok: true }));
    }) as unknown as typeof fetch;

    const store = createWorkspaceStore({ fetchImpl, demoMode: null });
    await store.getState().connect({ primaryUrl: HUT, accessToken: "tok" });

    await vi.waitFor(() => {
      expect(liveUrls).toHaveLength(1);
      expect(store.getState().sseConnected).toBe(true);
    });
    expect(liveUrls[0]?.searchParams.get("v")).toBe("5");
    expect(liveUrls[0]?.searchParams.get("scope")).toBe("home");
    expect(liveUrls[0]?.searchParams.get("focusRoom")).toBe("1");
    const streamId = liveUrls[0]?.searchParams.get("streamId");
    expect(streamId).toBeTruthy();

    // Switching to room 2 sends PUT /api/live/focus without reopening /api/live.
    store.getState().selectRoom(2);
    await vi.waitFor(() => {
      expect(focusBodies).toEqual([{ streamId, room: 2 }]);
    });
    expect(liveUrls).toHaveLength(1);

    // Cross-room chat_message updates roomMessages[3], mirror, room preview/unread, and triggers OS notify.
    currentSse.send(
      "chat_message",
      {
        seq: 11,
        roomId: 3,
        message: { id: 35, mine: false, time: "10:05", at: "2026-12-27T10:05:00.000Z", text: "Deploy finished" },
      },
      11,
    );
    await vi.waitFor(() => {
      expect(store.getState().roomMessages[3]?.some((m) => m.id === 35)).toBe(true);
      expect(notify).toHaveBeenCalledTimes(1);
    });
    expect(upsertRoomMessages).toHaveBeenCalledWith(HUT, 3, [expect.objectContaining({ id: 35, text: "Deploy finished" })]);
    const room3Row = store.getState().state?.rooms?.find((r) => r.id === 3);
    expect(room3Row?.last).toBe("Deploy finished");
    expect(room3Row?.lastId).toBe(35);
    expect(room3Row?.unread).toBe(1);

    // Focused-room ephemeral delta/step/turn_end flow into liveStore.
    currentSse.send("delta", { turn: 7, seq: 1, start: true, text: "Thinking..." });
    currentSse.send("step", { turn: 7, seq: 2, doing: "Reading logs", steps: [] });
    await vi.waitFor(() => {
      expect(store.getState().liveState.byRoom[2]?.text).toBe("Thinking...");
      expect(store.getState().liveState.byRoom[2]?.doing).toBe("Reading logs");
    });

    // Entity updates trigger state refresh / space updates.
    stateRequests.length = 0;
    currentSse.send("room_updated", { seq: 12, roomId: 2 }, 12);
    currentSse.send("approval_updated", { seq: 13, approvalId: 9 }, 13);
    currentSse.send("thread_updated", { seq: 14, threadId: 4 }, 14);
    currentSse.send("agent_updated", { seq: 15, agentId: "main" }, 15);
    const updatedSpace = { id: 2, name: "Work", kind: "shared", personal: false, createdAt: "2026-12-27T00:00:00.000Z" };
    serverSpaces = [updatedSpace];
    currentSse.send("space_updated", { seq: 16, spaceId: 2, space: updatedSpace }, 16);
    await vi.waitFor(() => {
      expect(stateRequests.length).toBeGreaterThan(0);
      expect(store.getState().spaces.some((s) => s.id === 2 && s.name === "Work")).toBe(true);
    });

    currentSse.send("turn_end", { turn: 7, seq: 3, reason: "replied" });
    await vi.waitFor(() => {
      expect(store.getState().liveState.byRoom[2]).toBeNull();
    });

    store.getState().dispose();
  });

  it("restarts Home SSE targeting the new room when PUT /api/live/focus returns streamNotFound", async () => {
    const liveUrls: URL[] = [];
    let firstFocus = true;

    const fetchImpl = vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
      const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
      if (url.pathname === "/health") return Promise.resolve(json(200, { ok: true }));
      if (url.pathname === "/api/state") {
        const room = Number(url.searchParams.get("room") ?? 1);
        return Promise.resolve(json(200, makeRoomState(room, room * 10, `msg-${room}`)));
      }
      if (url.pathname === "/api/live") {
        liveUrls.push(url);
        return Promise.resolve(openSseStream(init?.signal).response);
      }
      if (url.pathname === "/api/live/focus" && init?.method === "PUT") {
        if (firstFocus) {
          firstFocus = false;
          return Promise.resolve(json(404, { error: "Active live stream not found." }));
        }
        return Promise.resolve(json(200, { ok: true, room: 2, fullEphemeral: true }));
      }
      return Promise.resolve(json(200, { ok: true }));
    }) as unknown as typeof fetch;

    const store = createWorkspaceStore({ fetchImpl, demoMode: null });
    await store.getState().connect({ primaryUrl: HUT, accessToken: "tok" });
    await vi.waitFor(() => expect(liveUrls).toHaveLength(1));

    store.getState().selectRoom(2);
    await vi.waitFor(() => {
      expect(liveUrls).toHaveLength(2);
      expect(liveUrls[1]?.searchParams.get("scope")).toBe("home");
      expect(liveUrls[1]?.searchParams.get("focusRoom")).toBe("2");
    });

    store.getState().dispose();
  });

  it("falls back to per-room followRoomLive when Home SSE returns 404 (onUnsupported)", async () => {
    const liveUrls: URL[] = [];

    const fetchImpl = vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
      const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
      if (url.pathname === "/health") return Promise.resolve(json(200, { ok: true }));
      if (url.pathname === "/api/state") {
        const room = Number(url.searchParams.get("room") ?? 1);
        return Promise.resolve(json(200, makeRoomState(room, room * 10, `msg-${room}`)));
      }
      if (url.pathname === "/api/live") {
        liveUrls.push(url);
        if (url.searchParams.get("scope") === "home") {
          return Promise.resolve(json(404, { error: "Not found" }));
        }
        return Promise.resolve(openSseStream(init?.signal).response);
      }
      return Promise.resolve(json(200, { ok: true }));
    }) as unknown as typeof fetch;

    const store = createWorkspaceStore({ fetchImpl, demoMode: null });
    await store.getState().connect({ primaryUrl: HUT, accessToken: "tok" });

    await vi.waitFor(() => {
      expect(liveUrls.some((u) => u.searchParams.get("scope") === "home")).toBe(true);
      expect(liveUrls.some((u) => u.searchParams.get("room") === "1" && u.searchParams.get("scope") === null)).toBe(true);
    });

    store.getState().selectRoom(2);
    await vi.waitFor(() => {
      expect(liveUrls.some((u) => u.searchParams.get("room") === "2" && u.searchParams.get("scope") === null)).toBe(true);
    });

    store.getState().dispose();
  });

  it("falls back to per-room followRoomLive when PUT /api/live/focus is unsupported (405)", async () => {
    const liveUrls: URL[] = [];

    const fetchImpl = vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
      const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
      if (url.pathname === "/health") return Promise.resolve(json(200, { ok: true }));
      if (url.pathname === "/api/state") {
        const room = Number(url.searchParams.get("room") ?? 1);
        return Promise.resolve(json(200, makeRoomState(room, room * 10, `msg-${room}`)));
      }
      if (url.pathname === "/api/live") {
        liveUrls.push(url);
        return Promise.resolve(openSseStream(init?.signal).response);
      }
      if (url.pathname === "/api/live/focus" && init?.method === "PUT") {
        return Promise.resolve(json(405, { error: "Method Not Allowed" }));
      }
      return Promise.resolve(json(200, { ok: true }));
    }) as unknown as typeof fetch;

    const store = createWorkspaceStore({ fetchImpl, demoMode: null });
    await store.getState().connect({ primaryUrl: HUT, accessToken: "tok" });
    await vi.waitFor(() => expect(liveUrls).toHaveLength(1));

    store.getState().selectRoom(2);
    await vi.waitFor(() => {
      expect(liveUrls.some((u) => u.searchParams.get("room") === "2" && u.searchParams.get("scope") === null)).toBe(true);
    });

    store.getState().dispose();
  });

  it("renews an expired access token and retries followHomeLive with the renewed Bearer token", async () => {
    const liveAuthHeaders: (string | null)[] = [];
    const fetchImpl = vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
      const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
      const auth = new Headers(init?.headers).get("Authorization");
      if (url.pathname === "/health") return Promise.resolve(json(200, { ok: true }));
      if (url.pathname === "/api/auth/refresh") {
        return Promise.resolve(json(200, { ok: true, status: 200, access: "acc-2", refresh: "ref-2", device: 9 }));
      }
      if (auth !== "Bearer acc-2") {
        if (url.pathname === "/api/live") liveAuthHeaders.push(auth);
        return Promise.resolve(json(401, { error: "sign in", signIn: true }));
      }
      if (url.pathname === "/api/state") {
        return Promise.resolve(json(200, makeRoomState(1, 10, "ok")));
      }
      if (url.pathname === "/api/live") {
        liveAuthHeaders.push(auth);
        return Promise.resolve(openSseStream(init?.signal).response);
      }
      return Promise.resolve(json(200, { ok: true }));
    }) as unknown as typeof fetch;

    const store = createWorkspaceStore({ fetchImpl, demoMode: null });
    await store.getState().connect({
      primaryUrl: HUT,
      accessToken: "acc-1",
      session: { serverUrl: HUT, accessToken: "acc-1", refreshToken: "ref-1", deviceId: 9 },
    });

    await vi.waitFor(() => {
      expect(liveAuthHeaders).toContain("Bearer acc-2");
      expect(store.getState().sseConnected).toBe(true);
    });

    store.getState().dispose();
  });
});
