import type { MirrorSyncMeta } from "@opensecond/client-sync/mappers";
import type { SyncEnvelope } from "@opensecond/client-sync/syncTypes";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { getDesktopBridge } from "@/platform/bridge.ts";
import type { OpenSecondBridge } from "@/shared/ipc.ts";
import { clearAllOfflineCache } from "../offlineCache.ts";
import { buildPreviewState } from "../previewFixtures.ts";
import { createWorkspaceStore } from "../workspaceStore.ts";

const HUT_A = "http://127.0.0.1:18991";
const HUT_B = "http://127.0.0.1:18992";
const encoder = new TextEncoder();
let originalBridge: OpenSecondBridge | undefined;

function json(status: number, body: unknown, headers: Record<string, string> = {}): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json", ...headers },
  });
}

function makeRoomState(room: number) {
  const base = buildPreviewState(room, null);
  return {
    ...base,
    room,
    busy: false,
    queued: [],
    chat: [],
    rooms: [{ id: room, name: `Room ${room}`, active: true, busy: false, needs: 0, unread: 0, space: 1, kind: "direct" }],
  };
}

function makeControlledSse(signal?: AbortSignal | null) {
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
    send(event: string, data: unknown) {
      controller.enqueue(encoder.encode(`event: ${event}\ndata: ${JSON.stringify(data)}\n\n`));
    },
    close() {
      try {
        controller.close();
      } catch {
        // Already closed
      }
    },
  };
}

function installMirrorBridge() {
  const applySyncEnvelope = vi.fn((serverUrl: string, envelope: SyncEnvelope, etag?: string | null): Promise<MirrorSyncMeta | null> => {
    return Promise.resolve({
      serverId: serverUrl,
      lastSeq: envelope.seq,
      bootstrapAt: new Date().toISOString(),
      schemaVersion: 1,
      serverSchemaEpoch: envelope.serverSchemaEpoch ?? null,
      etag: etag ?? null,
      updatedAt: new Date().toISOString(),
    });
  });

  const base = getDesktopBridge();
  window.opensecond = {
    ...base,
    mirror: {
      ...base.mirror,
      applySyncEnvelope,
    },
  };
  return { applySyncEnvelope };
}

beforeEach(() => {
  originalBridge = window.opensecond;
});

afterEach(async () => {
  await clearAllOfflineCache().catch(() => undefined);
  if (originalBridge) window.opensecond = originalBridge;
  else delete window.opensecond;
});

describe("desktop delta sync and SSE gap recovery", () => {
  it("applies out-of-order SSE frames strictly in order with zero HTTP catch-up and drops duplicates", async () => {
    const mirror = installMirrorBridge();
    const syncRequests: string[] = [];
    let homeSse!: ReturnType<typeof makeControlledSse>;

    const fetchImpl = vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
      const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
      if (url.pathname === "/health") return Promise.resolve(json(200, { ok: true }));
      if (url.pathname === "/api/state") return Promise.resolve(json(200, makeRoomState(1)));
      if (url.pathname === "/api/sync") {
        syncRequests.push(url.search);
        return Promise.resolve(json(200, { seq: 1, hasMore: false }, { ETag: 'W/"seq-1"' }));
      }
      if (url.pathname === "/api/live" && url.searchParams.get("scope") === "home") {
        homeSse = makeControlledSse(init?.signal);
        return Promise.resolve(homeSse.response);
      }
      return Promise.resolve(json(200, { ok: true }));
    }) as unknown as typeof fetch;

    const store = createWorkspaceStore({ fetchImpl, demoMode: null });
    await store.getState().connect({ primaryUrl: HUT_A, accessToken: "tok" });

    // Initial connect sync completes at seq 1.
    await vi.waitFor(() => {
      expect(syncRequests).toHaveLength(1);
      expect(store.getState().sseConnected).toBe(true);
    });
    syncRequests.length = 0;
    mirror.applySyncEnvelope.mockClear();

    // Deliver seq 3 before seq 2, plus duplicate seq 2 after seq 2 arrives.
    homeSse.send("chat_message", {
      seq: 3,
      roomId: 1,
      message: { id: 102, mine: false, text: "second", time: "10:02", at: "2026-12-28T10:02:00.000Z" },
    });
    await new Promise((resolve) => setTimeout(resolve, 40));
    expect(store.getState().roomMessages[1] ?? []).toHaveLength(0);

    homeSse.send("chat_message", {
      seq: 2,
      roomId: 1,
      message: { id: 101, mine: false, text: "first", time: "10:01", at: "2026-12-28T10:01:00.000Z" },
    });
    await vi.waitFor(() => {
      expect((store.getState().roomMessages[1] ?? []).map((m) => m.id)).toEqual([101, 102]);
    });

    // Duplicate seq 2 must be dropped without overwriting newer text.
    homeSse.send("chat_message", {
      seq: 2,
      roomId: 1,
      message: { id: 101, mine: false, text: "stale duplicate", time: "10:01", at: "2026-12-28T10:01:00.000Z" },
    });
    await new Promise((resolve) => setTimeout(resolve, 60));

    expect((store.getState().roomMessages[1] ?? []).map((m) => m.text)).toEqual(["first", "second"]);
    expect(syncRequests).toHaveLength(0);
    expect(mirror.applySyncEnvelope).not.toHaveBeenCalled();

    store.getState().dispose();
  });

  it("triggers GET /api/sync?since=... and bridge.mirror.applySyncEnvelope on SSE seq gap", async () => {
    const mirror = installMirrorBridge();
    const syncQueries: string[] = [];
    let homeSse!: ReturnType<typeof makeControlledSse>;
    let syncCalls = 0;

    const fetchImpl = vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
      const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
      if (url.pathname === "/health") return Promise.resolve(json(200, { ok: true }));
      if (url.pathname === "/api/state") return Promise.resolve(json(200, makeRoomState(1)));
      if (url.pathname === "/api/sync") {
        syncCalls += 1;
        syncQueries.push(url.search);
        if (syncCalls === 1) {
          return Promise.resolve(json(200, { seq: 1, hasMore: false }, { ETag: 'W/"seq-1"' }));
        }
        return Promise.resolve(
          json(
            200,
            {
              seq: 3,
              hasMore: false,
              messagesByRoom: {
                "1": [
                  { id: 202, mine: false, text: "recovered-2", time: "10:02", at: "2026-12-28T10:02:00.000Z" },
                  { id: 203, mine: false, text: "recovered-3", time: "10:03", at: "2026-12-28T10:03:00.000Z" },
                ],
              },
            },
            { ETag: 'W/"seq-3"' },
          ),
        );
      }
      if (url.pathname === "/api/live" && url.searchParams.get("scope") === "home") {
        homeSse = makeControlledSse(init?.signal);
        return Promise.resolve(homeSse.response);
      }
      return Promise.resolve(json(200, { ok: true }));
    }) as unknown as typeof fetch;

    const store = createWorkspaceStore({ fetchImpl, demoMode: null });
    await store.getState().connect({ primaryUrl: HUT_A, accessToken: "tok" });

    await vi.waitFor(() => {
      expect(syncCalls).toBe(1);
      expect(store.getState().sseConnected).toBe(true);
    });

    // Skip seq 2 and emit seq 3 -> after 250ms grace window, coordinator catches up via GET /api/sync?since=1.
    homeSse.send("chat_message", {
      seq: 3,
      roomId: 1,
      message: { id: 203, mine: false, text: "recovered-3", time: "10:03", at: "2026-12-28T10:03:00.000Z" },
    });

    await vi.waitFor(
      () => {
        expect(syncQueries).toContain("?since=1");
        expect((store.getState().roomMessages[1] ?? []).map((m) => m.id)).toEqual([202, 203]);
      },
      { timeout: 3_000 },
    );

    expect(mirror.applySyncEnvelope).toHaveBeenCalledWith(HUT_A, expect.objectContaining({ seq: 3 }), 'W/"seq-3"');

    store.getState().dispose();
  });

  it("degrades cleanly to legacy refresh when GET /api/sync returns 404", async () => {
    installMirrorBridge();
    let stateCalls = 0;
    let syncCalls = 0;

    const fetchImpl = vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
      const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
      if (url.pathname === "/health") return Promise.resolve(json(200, { ok: true }));
      if (url.pathname === "/api/state") {
        stateCalls += 1;
        return Promise.resolve(json(200, makeRoomState(1)));
      }
      if (url.pathname === "/api/sync") {
        syncCalls += 1;
        return Promise.resolve(json(404, { error: "Not found" }));
      }
      if (url.pathname === "/api/live" && url.searchParams.get("scope") === "home") {
        return Promise.resolve(makeControlledSse(init?.signal).response);
      }
      return Promise.resolve(json(200, { ok: true }));
    }) as unknown as typeof fetch;

    const store = createWorkspaceStore({ fetchImpl, demoMode: null });
    await store.getState().connect({ primaryUrl: HUT_A, accessToken: "tok" });

    await vi.waitFor(() => {
      expect(syncCalls).toBe(1);
      expect(stateCalls).toBeGreaterThanOrEqual(2);
    });
    expect(store.getState().lastError).toBeNull();

    // Refresh fallback after 404 does not spam /api/sync again.
    await store.getState().refreshRoomState(1);
    expect(syncCalls).toBe(1);

    store.getState().dispose();
  });

  it("resets coordinator state and sequence cursor when switching servers", async () => {
    installMirrorBridge();
    const syncCallsByServer: Array<{ origin: string; since: string | null }> = [];
    let currentHomeSse!: ReturnType<typeof makeControlledSse>;

    const fetchImpl = vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
      const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
      if (url.pathname === "/health") return Promise.resolve(json(200, { ok: true }));
      if (url.pathname === "/api/state") return Promise.resolve(json(200, makeRoomState(1)));
      if (url.pathname === "/api/sync") {
        syncCallsByServer.push({ origin: url.origin, since: url.searchParams.get("since") });
        return Promise.resolve(json(200, { seq: url.origin === HUT_A ? 10 : 0, hasMore: false }));
      }
      if (url.pathname === "/api/live" && url.searchParams.get("scope") === "home") {
        currentHomeSse = makeControlledSse(init?.signal);
        return Promise.resolve(currentHomeSse.response);
      }
      return Promise.resolve(json(200, { ok: true }));
    }) as unknown as typeof fetch;

    const store = createWorkspaceStore({ fetchImpl, demoMode: null });
    await store.getState().connect({ primaryUrl: HUT_A, accessToken: "tok-a" });
    await vi.waitFor(() => {
      expect(syncCallsByServer).toEqual([{ origin: HUT_A, since: "0" }]);
      expect(store.getState().sseConnected).toBe(true);
    });

    // Switch directly to HUT_B: cursor must reset back to since=0 rather than carrying over HUT_A's seq=10.
    await store.getState().connect({ primaryUrl: HUT_B, accessToken: "tok-b" });
    await vi.waitFor(() => {
      expect(syncCallsByServer).toEqual([
        { origin: HUT_A, since: "0" },
        { origin: HUT_B, since: "0" },
      ]);
    });

    store.getState().dispose();
  });
});
