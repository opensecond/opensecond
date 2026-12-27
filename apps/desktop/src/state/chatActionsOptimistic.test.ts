import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { getDesktopBridge } from "@/platform/bridge.ts";
import type { OpenSecondBridge } from "@/shared/ipc.ts";
import { desktopPerf, getDesktopPerfSnapshot } from "./clientPerf.ts";
import { clearAllOfflineCache, sanitizeMessagesForCache } from "./offlineCache.ts";
import { buildPreviewState } from "./previewFixtures.ts";
import { createWorkspaceStore } from "./workspaceStore.ts";

const HUT = "http://127.0.0.1:18990";
const encoder = new TextEncoder();
let originalBridge: OpenSecondBridge | undefined;

function json(status: number, body: unknown): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });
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

function makeRoomState(room: number, chat: { id: number; mine: boolean; time: string; at: string; text: string }[], busy = false) {
  const base = buildPreviewState(room, null);
  return {
    ...base,
    room,
    busy,
    queued: [],
    chat,
    rooms: [{ id: 1, name: "Main", active: true, busy, needs: 0, unread: 0, space: 1, kind: "direct" }],
  };
}

beforeEach(() => {
  originalBridge = window.opensecond;
  desktopPerf.clear();
});

afterEach(async () => {
  desktopPerf.clear();
  await clearAllOfflineCache().catch(() => undefined);
  if (originalBridge) window.opensecond = originalBridge;
  else delete window.opensecond;
});

describe("0ms optimistic sends, dedup reconciliation, perf spans, and reconnect auto-retry", () => {
  it("inserts monotonic negative-ID optimistic bubbles at 0ms sorted after real IDs, records perf spans, and deduplicates via SSE clientId and applyServerState", async () => {
    const upsertRoomMessages = vi.fn(() => Promise.resolve(true));
    const baseBridge = getDesktopBridge();
    window.opensecond = {
      ...baseBridge,
      mirror: { ...baseBridge.mirror, upsertRoomMessages },
    };

    const talkResolvers: ((res: Response) => void)[] = [];
    const sentBodies: { text: string; clientId?: string }[] = [];
    let currentSse!: ReturnType<typeof openSseStream>;
    let serverChat = [{ id: 10, mine: false, time: "10:00", at: "2026-12-27T10:00:00.000Z", text: "Existing" }];

    const fetchImpl = vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
      const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
      if (url.pathname === "/health") return Promise.resolve(json(200, { ok: true }));
      if (url.pathname === "/api/state") return Promise.resolve(json(200, makeRoomState(1, serverChat)));
      if (url.pathname === "/api/live") {
        currentSse = openSseStream(init?.signal);
        return Promise.resolve(currentSse.response);
      }
      if (url.pathname === "/api/talk" && init?.method === "POST") {
        sentBodies.push(JSON.parse(typeof init.body === "string" ? init.body : "{}") as { text: string; clientId?: string });
        return new Promise<Response>((resolve) => {
          talkResolvers.push(resolve);
        });
      }
      return Promise.resolve(json(200, { ok: true }));
    }) as unknown as typeof fetch;

    const store = createWorkspaceStore({ fetchImpl, demoMode: null });
    await store.getState().connect({ primaryUrl: HUT, accessToken: "tok" });
    await vi.waitFor(() => expect(store.getState().sseConnected).toBe(true));

    // Send #1: optimistic -1 appears immediately before postTalk resolves.
    store.getState().setDraft(1, "First optimistic");
    const send1 = store.getState().sendMessage(1);
    expect(store.getState().roomMessages[1]?.map((m) => m.id)).toEqual([10, -1]);
    expect(store.getState().state?.chat.map((m) => m.id)).toEqual([10, -1]);
    expect(sentBodies[0]?.clientId).toBeTruthy();

    // Negative IDs are never persisted to cache.
    expect(sanitizeMessagesForCache(store.getState().roomMessages[1] ?? []).map((m) => m.id)).toEqual([10]);

    const snapAfterOptimistic = getDesktopPerfSnapshot();
    expect(snapAfterOptimistic.spans.some((s) => s.kind === "send_optimistic")).toBe(true);

    // Real message arrives via SSE with matching clientId before postTalk resolves -> zero duplicate bubble.
    currentSse.send(
      "chat_message",
      {
        seq: 1,
        roomId: 1,
        clientId: sentBodies[0]?.clientId,
        message: { id: 11, mine: true, time: "10:01", at: "2026-12-27T10:01:00.000Z", text: "First optimistic" },
      },
      1,
    );
    await vi.waitFor(() => {
      expect(store.getState().roomMessages[1]?.map((m) => m.id)).toEqual([10, 11]);
    });
    expect(upsertRoomMessages).not.toHaveBeenCalledWith(HUT, 1, [expect.objectContaining({ id: -1 })]);

    serverChat = [...serverChat, { id: 11, mine: true, time: "10:01", at: "2026-12-27T10:01:00.000Z", text: "First optimistic" }];
    talkResolvers[0]?.(json(200, { ok: true, started: true, id: 11, clientId: sentBodies[0]?.clientId }));
    expect(await send1).toBe(true);
    expect(store.getState().roomMessages[1]?.map((m) => m.id)).toEqual([10, 11]);
    expect(getDesktopPerfSnapshot().spans.some((s) => s.kind === "send_ack")).toBe(true);

    // Send #2: optimistic -2 reconciled via applyServerState fallback (no clientId echoed).
    store.getState().setDraft(1, "Second optimistic");
    const send2 = store.getState().sendMessage(1);
    expect(store.getState().roomMessages[1]?.map((m) => m.id)).toEqual([10, 11, -2]);
    serverChat = [...serverChat, { id: 12, mine: true, time: "10:02", at: "2026-12-27T10:02:00.000Z", text: "Second optimistic" }];
    await store.getState().refreshRoomState(1);
    expect(store.getState().roomMessages[1]?.map((m) => m.id)).toEqual([10, 11, 12]);
    talkResolvers[1]?.(json(200, { ok: true, started: true }));
    expect(await send2).toBe(true);
    expect(store.getState().roomMessages[1]?.map((m) => m.id)).toEqual([10, 11, 12]);

    store.getState().dispose();
  });

  it("appends optimistically to queuedByRoom during an active turn instead of roomMessages", async () => {
    let resolveTalk!: (res: Response) => void;
    const fetchImpl = vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
      const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
      if (url.pathname === "/health") return Promise.resolve(json(200, { ok: true }));
      if (url.pathname === "/api/state") return Promise.resolve(json(200, makeRoomState(1, [], true)));
      if (url.pathname === "/api/live") return Promise.resolve(openSseStream(init?.signal).response);
      if (url.pathname === "/api/talk" && init?.method === "POST") {
        return new Promise<Response>((resolve) => {
          resolveTalk = resolve;
        });
      }
      return Promise.resolve(json(200, { ok: true }));
    }) as unknown as typeof fetch;

    const store = createWorkspaceStore({ fetchImpl, demoMode: null });
    await store.getState().connect({ primaryUrl: HUT, accessToken: "tok" });
    store.getState().setDraft(1, "Follow-up task");
    const sendPromise = store.getState().sendMessage(1);

    expect(store.getState().roomMessages[1] ?? []).toHaveLength(0);
    expect(store.getState().queuedByRoom[1]?.[0]).toMatchObject({ id: -1, fullText: "Follow-up task" });

    resolveTalk(json(200, { ok: true, started: true, queued: 88 }));
    await sendPromise;
    expect(store.getState().queuedByRoom[1]?.some((q) => q.id < 0)).toBe(false);
    store.getState().dispose();
  });

  it("removes optimistic bubble on failure and auto-retries transport failures once per reconnect while skipping 4xx refusals", async () => {
    const talkCalls: { text: string; clientId?: string }[] = [];
    let attempt = 0;
    let sseCalls = 0;
    let firstSse!: ReturnType<typeof openSseStream>;

    const fetchImpl = vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
      const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
      if (url.pathname === "/health") return Promise.resolve(json(200, { ok: true }));
      if (url.pathname === "/api/state") return Promise.resolve(json(200, makeRoomState(1, [])));
      if (url.pathname === "/api/live") {
        sseCalls += 1;
        const sse = openSseStream(init?.signal);
        if (sseCalls === 1) firstSse = sse;
        return Promise.resolve(sse.response);
      }
      if (url.pathname === "/api/talk" && init?.method === "POST") {
        const body = JSON.parse(typeof init.body === "string" ? init.body : "{}") as { text: string; clientId?: string };
        talkCalls.push(body);
        attempt += 1;
        if (attempt === 1) {
          return Promise.reject(new TypeError("Failed to fetch"));
        }
        if (attempt === 2) {
          return Promise.resolve(json(400, { error: "Invalid message" }));
        }
        return Promise.resolve(json(200, { ok: true, started: true, id: 55 }));
      }
      return Promise.resolve(json(200, { ok: true }));
    }) as unknown as typeof fetch;

    const store = createWorkspaceStore({ fetchImpl, demoMode: null });
    await store.getState().connect({ primaryUrl: HUT, accessToken: "tok" });
    await vi.waitFor(() => expect(store.getState().sseConnected).toBe(true));

    // Transport failure: optimistic bubble removed, marked retryable.
    store.getState().setDraft(1, "Retry me");
    expect(await store.getState().sendMessage(1)).toBe(false);
    expect(store.getState().roomMessages[1] ?? []).toHaveLength(0);
    expect(store.getState().failedSends[1]?.[0]).toMatchObject({ text: "Retry me", retryable: true });
    const retryClientId = store.getState().failedSends[1]?.[0]?.clientId;
    expect(retryClientId).toBeTruthy();

    // 4xx refusal: optimistic bubble removed, NOT retryable.
    store.getState().setDraft(1, "Bad request");
    expect(await store.getState().sendMessage(1)).toBe(false);
    expect(store.getState().failedSends[1]?.[1]).toMatchObject({ text: "Bad request", retryable: false });

    // Simulate reconnect: stream drops -> reconnecting -> new stream connects -> live.
    firstSse.close();
    await vi.waitFor(() => expect(store.getState().connectionMode).toBe("reconnecting"));
    await vi.waitFor(
      () => {
        expect(sseCalls).toBeGreaterThanOrEqual(2);
        expect(store.getState().connectionMode).toBe("live");
      },
      { timeout: 5_000 },
    );

    // Only the transport-failed message auto-retries, reusing the exact clientId.
    await vi.waitFor(() => {
      expect(talkCalls).toHaveLength(3);
    });
    expect(talkCalls[2]).toMatchObject({ text: "Retry me", clientId: retryClientId });
    await vi.waitFor(() => {
      expect(store.getState().failedSends[1]?.map((f) => f.text)).toEqual(["Bad request"]);
    });

    store.getState().dispose();
  });
});
