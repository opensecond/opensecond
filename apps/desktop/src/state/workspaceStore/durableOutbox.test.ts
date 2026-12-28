import type { MirrorOutboxRecord, OutboxStatus } from "@opensecond/client-sync/mappers";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { getDesktopBridge } from "@/platform/bridge.ts";
import type { MirrorOutboxEnqueueRequest, MirrorOutboxMarkRetryRequest, OpenSecondBridge } from "@/shared/ipc.ts";
import { clearAllOfflineCache } from "../offlineCache.ts";
import { buildPreviewState } from "../previewFixtures.ts";
import { createWorkspaceStore } from "../workspaceStore.ts";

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
    close: () => {
      try {
        controller.close();
      } catch {
        // Already closed
      }
    },
  };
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

function installStatefulOutboxBridge() {
  const rows = new Map<string, MirrorOutboxRecord>();
  const keyOf = (serverUrl: string, clientId: string) => `${serverUrl.trim().replace(/\/+$/, "")}::${clientId}`;

  const enqueueOutbox = vi.fn((req: MirrorOutboxEnqueueRequest): Promise<MirrorOutboxRecord | null> => {
    const serverId = req.serverUrl.trim().replace(/\/+$/, "");
    const now = new Date().toISOString();
    const record: MirrorOutboxRecord = {
      serverId,
      clientId: req.clientId,
      kind: req.kind ?? "send_message",
      roomId: req.roomId ?? null,
      targetId: null,
      payloadJson: typeof req.payload === "string" ? req.payload : JSON.stringify(req.payload),
      status: req.status ?? "pending",
      attempts: 1,
      nextRetryAt: null,
      lastError: req.lastError ?? null,
      createdAt: rows.get(keyOf(serverId, req.clientId))?.createdAt ?? now,
      updatedAt: now,
    };
    rows.set(keyOf(serverId, req.clientId), record);
    return Promise.resolve(record);
  });

  const listOutbox = vi.fn((serverUrl: string, statuses?: readonly OutboxStatus[]): Promise<MirrorOutboxRecord[]> => {
    const serverId = serverUrl.trim().replace(/\/+$/, "");
    const allowed = statuses && statuses.length > 0 ? new Set<OutboxStatus>(statuses) : null;
    const out = [...rows.values()].filter((r) => r.serverId === serverId && (!allowed || allowed.has(r.status)));
    return Promise.resolve(out);
  });

  const markOutboxRetry = vi.fn((req: MirrorOutboxMarkRetryRequest): Promise<boolean> => {
    const key = keyOf(req.serverUrl, req.clientId);
    const existing = rows.get(key);
    if (!existing) return Promise.resolve(false);
    rows.set(key, {
      ...existing,
      status: req.status ?? "pending",
      lastError: req.lastError,
      nextRetryAt: req.nextAttemptAt ?? null,
      attempts: existing.attempts + 1,
      updatedAt: new Date().toISOString(),
    });
    return Promise.resolve(true);
  });

  const removeOutbox = vi.fn((serverUrl: string, clientId: string): Promise<boolean> => {
    rows.delete(keyOf(serverUrl, clientId));
    return Promise.resolve(true);
  });

  const base = getDesktopBridge();
  window.opensecond = {
    ...base,
    mirror: {
      ...base.mirror,
      enqueueOutbox,
      listOutbox,
      markOutboxRetry,
      removeOutbox,
    },
  };

  return { rows, enqueueOutbox, listOutbox, markOutboxRetry, removeOutbox };
}

beforeEach(() => {
  originalBridge = window.opensecond;
});

afterEach(async () => {
  await clearAllOfflineCache().catch(() => undefined);
  if (originalBridge) window.opensecond = originalBridge;
  else delete window.opensecond;
});

describe("durable failedSends backed by SQLite mirror outbox", () => {
  it("persists failed sends with retryable/non-retryable status, updates on failed retry, and removes on success or dismiss", async () => {
    const outbox = installStatefulOutboxBridge();
    let talkAttempt = 0;

    const fetchImpl = vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
      const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
      if (url.pathname === "/health") return Promise.resolve(json(200, { ok: true }));
      if (url.pathname === "/api/state") return Promise.resolve(json(200, makeRoomState(1)));
      if (url.pathname === "/api/live") return Promise.resolve(openSseStream(init?.signal).response);
      if (url.pathname === "/api/talk" && init?.method === "POST") {
        talkAttempt += 1;
        if (talkAttempt === 1) return Promise.reject(new TypeError("Failed to fetch"));
        if (talkAttempt === 2) return Promise.resolve(json(400, { error: "Bad message" }));
        if (talkAttempt === 3) return Promise.reject(new TypeError("Still offline"));
        return Promise.resolve(json(200, { ok: true, started: true, id: 77 }));
      }
      return Promise.resolve(json(200, { ok: true }));
    }) as unknown as typeof fetch;

    const store = createWorkspaceStore({ fetchImpl, demoMode: null });
    await store.getState().connect({ primaryUrl: HUT, accessToken: "tok" });

    // Transport failure -> persisted as pending.
    store.getState().setDraft(1, "Survive restart");
    expect(await store.getState().sendMessage(1)).toBe(false);
    const pendingItem = store.getState().failedSends[1]?.[0];
    expect(pendingItem?.clientId).toBeTruthy();
    expect(pendingItem?.retryable).toBe(true);
    expect(outbox.enqueueOutbox).toHaveBeenLastCalledWith({
      serverUrl: HUT,
      clientId: pendingItem!.clientId,
      kind: "send_message",
      roomId: 1,
      payload: pendingItem,
      status: "pending",
      lastError: pendingItem!.error,
    });

    // 4xx refusal -> persisted as failed.
    store.getState().setDraft(1, "Rejected message");
    expect(await store.getState().sendMessage(1)).toBe(false);
    const rejectedItem = store.getState().failedSends[1]?.[1];
    expect(rejectedItem?.retryable).toBe(false);
    expect(outbox.enqueueOutbox).toHaveBeenLastCalledWith({
      serverUrl: HUT,
      clientId: rejectedItem!.clientId,
      kind: "send_message",
      roomId: 1,
      payload: rejectedItem,
      status: "failed",
      lastError: "Bad message",
    });

    // Retry fails again -> persisted back without prematurely deleting from outbox.
    outbox.removeOutbox.mockClear();
    expect(await store.getState().retryFailedSend(1, pendingItem!.localId)).toBe(false);
    expect(outbox.removeOutbox).not.toHaveBeenCalled();
    expect(outbox.enqueueOutbox).toHaveBeenLastCalledWith(
      expect.objectContaining({
        serverUrl: HUT,
        clientId: pendingItem!.clientId,
        status: "pending",
        lastError: "Still offline",
      }),
    );

    // Retry succeeds -> removed from outbox.
    expect(await store.getState().retryFailedSend(1, pendingItem!.localId)).toBe(true);
    expect(outbox.removeOutbox).toHaveBeenCalledWith(HUT, pendingItem!.clientId);
    expect(outbox.rows.size).toBe(1);

    // Dismissing the rejected item removes it from both state and outbox.
    store.getState().dismissFailedSend(1, rejectedItem!.localId);
    expect(store.getState().failedSends[1]).toEqual([]);
    expect(outbox.removeOutbox).toHaveBeenCalledWith(HUT, rejectedItem!.clientId);
    expect(outbox.rows.size).toBe(0);

    store.getState().dispose();
  });

  it("hydrates persisted outbox on fresh store connect and auto-retries retryable entries while keeping failed ones", async () => {
    const outbox = installStatefulOutboxBridge();
    const sentBodies: { text: string; clientId?: string }[] = [];
    let online = false;

    const firstFetch = vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
      const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
      if (url.pathname === "/health") return Promise.resolve(json(200, { ok: true }));
      if (url.pathname === "/api/state") return Promise.resolve(json(200, makeRoomState(1)));
      if (url.pathname === "/api/live") return Promise.resolve(openSseStream(init?.signal).response);
      if (url.pathname === "/api/talk" && init?.method === "POST") {
        const body = JSON.parse(typeof init.body === "string" ? init.body : "{}") as { text: string; clientId?: string };
        sentBodies.push(body);
        if (!online) return Promise.reject(new TypeError("Failed to fetch"));
        return Promise.resolve(json(200, { ok: true, started: true, id: 101 }));
      }
      return Promise.resolve(json(200, { ok: true }));
    }) as unknown as typeof fetch;

    const store1 = createWorkspaceStore({ fetchImpl: firstFetch, demoMode: null });
    await store1.getState().connect({ primaryUrl: HUT, accessToken: "tok" });
    store1.getState().setDraft(1, "Queued before restart");
    expect(await store1.getState().sendMessage(1)).toBe(false);
    const savedClientId = store1.getState().failedSends[1]?.[0]?.clientId;
    expect(savedClientId).toBeTruthy();

    // Seed a non-retryable failed entry alongside the pending one.
    await outbox.enqueueOutbox({
      serverUrl: HUT,
      clientId: "cid-non-retryable",
      kind: "send_message",
      roomId: 1,
      payload: {
        localId: "fail-static",
        clientId: "cid-non-retryable",
        retryable: false,
        room: 1,
        text: "Stay visible",
        files: [],
        error: "Permission denied",
        at: "2026-12-27T12:00:00.000Z",
      },
      status: "failed",
      lastError: "Permission denied",
    });
    store1.getState().dispose();

    // Simulate restart with a brand-new workspace store now that the server is reachable.
    online = true;
    sentBodies.length = 0;
    outbox.listOutbox.mockClear();
    outbox.removeOutbox.mockClear();

    const store2 = createWorkspaceStore({ fetchImpl: firstFetch, demoMode: null });
    await store2.getState().connect({ primaryUrl: HUT, accessToken: "tok" });

    expect(outbox.listOutbox).toHaveBeenCalledWith(HUT, ["pending", "sending", "failed", "review"]);
    await vi.waitFor(() => {
      expect(sentBodies).toEqual([expect.objectContaining({ text: "Queued before restart", clientId: savedClientId })]);
    });
    await vi.waitFor(() => {
      expect(outbox.removeOutbox).toHaveBeenCalledWith(HUT, savedClientId);
      expect(store2.getState().failedSends[1]?.map((f) => f.text)).toEqual(["Stay visible"]);
    });

    store2.getState().dispose();
  });

  it("hydrates persisted outbox while offline and auto-retries once the stream reconnects", async () => {
    const outbox = installStatefulOutboxBridge();
    outbox.rows.set(`${HUT}::cid-reconnect`, {
      serverId: HUT,
      clientId: "cid-reconnect",
      kind: "send_message",
      roomId: 1,
      targetId: null,
      payloadJson: JSON.stringify({
        localId: "fail-reconnect",
        clientId: "cid-reconnect",
        retryable: true,
        room: 1,
        text: "After reconnect",
        files: [],
        error: "Waiting for internet…",
        at: "2026-12-27T12:00:00.000Z",
      }),
      status: "sending",
      attempts: 1,
      nextRetryAt: null,
      lastError: "Waiting for internet…",
      createdAt: "2026-12-27T12:00:00.000Z",
      updatedAt: "2026-12-27T12:00:00.000Z",
    });

    const sentBodies: { text: string; clientId?: string }[] = [];
    let sseCalls = 0;
    let firstSse!: ReturnType<typeof openSseStream>;
    let allowSend = false;

    const fetchImpl = vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
      const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
      if (url.pathname === "/health") return Promise.resolve(json(200, { ok: true }));
      if (url.pathname === "/api/state")
        return Promise.resolve(allowSend ? json(200, makeRoomState(1)) : Promise.reject(new TypeError("Offline")));
      if (url.pathname === "/api/live") {
        sseCalls += 1;
        const sse = openSseStream(init?.signal);
        if (sseCalls === 1) firstSse = sse;
        return Promise.resolve(sse.response);
      }
      if (url.pathname === "/api/talk" && init?.method === "POST") {
        const body = JSON.parse(typeof init.body === "string" ? init.body : "{}") as { text: string; clientId?: string };
        sentBodies.push(body);
        return Promise.resolve(json(200, { ok: true, started: true, id: 202 }));
      }
      return Promise.resolve(json(200, { ok: true }));
    }) as unknown as typeof fetch;

    const store = createWorkspaceStore({ fetchImpl, demoMode: null });
    await store.getState().connect({ primaryUrl: HUT, accessToken: "tok" });

    // Persisted entry is hydrated immediately even though /api/state failed during connect.
    await vi.waitFor(() => {
      expect(store.getState().sseConnected).toBe(true);
      expect(store.getState().failedSends[1]?.map((f) => f.clientId)).toEqual(["cid-reconnect"]);
    });
    expect(sentBodies).toHaveLength(0);

    // Server comes back and SSE reconnects -> auto-retry drains persisted message.
    allowSend = true;
    firstSse.close();
    await vi.waitFor(() => expect(store.getState().connectionMode).toBe("reconnecting"));
    await vi.waitFor(
      () => {
        expect(sseCalls).toBeGreaterThanOrEqual(2);
        expect(store.getState().connectionMode).toBe("live");
      },
      { timeout: 5_000 },
    );
    await vi.waitFor(() => {
      expect(sentBodies).toEqual([expect.objectContaining({ text: "After reconnect", clientId: "cid-reconnect" })]);
      expect(outbox.removeOutbox).toHaveBeenCalledWith(HUT, "cid-reconnect");
      expect(store.getState().failedSends[1]).toEqual([]);
    });

    store.getState().dispose();
  });
});

describe("durable ops_report outbox backed by SQLite mirror", () => {
  const storageKey = `opensecond.opsOutbox.v1:${HUT}`;

  afterEach(() => {
    localStorage.removeItem(storageKey);
  });

  function makeOpsPayload(messageId: number, overrides: Record<string, unknown> = {}) {
    return {
      roomId: 1,
      messageId,
      targetRoomName: "ops",
      note: "Broken output",
      includeContext: true,
      digestVersion: 1,
      previewDigest: `digest-${messageId}`,
      clientReportId: `ops-cid-${messageId}`,
      clientReportedAt: "2026-12-28T10:00:00.000Z",
      ...overrides,
    };
  }

  it("migrates localStorage opsOutbox entries into SQLite once and clears the localStorage key", async () => {
    const outbox = installStatefulOutboxBridge();
    localStorage.setItem(
      storageKey,
      JSON.stringify({
        42: {
          clientId: "ops-cid-42",
          status: "pending",
          lastError: null,
          payload: makeOpsPayload(42),
        },
        43: {
          clientId: "ops-cid-43",
          status: "review",
          lastError: "The message changed.",
          payload: makeOpsPayload(43, {
            reviewReason: "message_changed",
            reviewMessage: "The message changed.",
            reviewPayload: { reason: "message_changed" },
          }),
        },
      }),
    );

    const fetchImpl = vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
      const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
      if (url.pathname === "/health") return Promise.resolve(json(200, { ok: true }));
      if (url.pathname === "/api/state") return Promise.resolve(json(200, makeRoomState(1)));
      if (url.pathname === "/api/live") return Promise.resolve(openSseStream(init?.signal).response);
      if (url.pathname === "/api/plugins/ops/reports" && init?.method === "POST") {
        return Promise.resolve(json(500, { error: "Temporary outage" }));
      }
      return Promise.resolve(json(200, { ok: true }));
    }) as unknown as typeof fetch;

    const store = createWorkspaceStore({ fetchImpl, demoMode: null });
    await store.getState().connect({ primaryUrl: HUT, accessToken: "tok" });

    await vi.waitFor(() => {
      expect(outbox.rows.has(`${HUT}::ops-report:42`)).toBe(true);
      expect(outbox.rows.has(`${HUT}::ops-report:43`)).toBe(true);
      expect(localStorage.getItem(storageKey)).toBeNull();
    });

    // Review status is encoded as SQLite "failed" with reviewReason preserved inside payload.
    const row43 = outbox.rows.get(`${HUT}::ops-report:43`)!;
    expect(row43.kind).toBe("ops_report");
    expect(row43.status).toBe("failed");
    expect(JSON.parse(row43.payloadJson)).toMatchObject({ reviewReason: "message_changed" });
    expect(store.getState().opsOutboxByMessage[43]?.status).toBe("review");

    store.getState().dispose();
  });

  it("round-trips review status across restart, clears review on retry, and deletes on drain success or discard", async () => {
    const outbox = installStatefulOutboxBridge();
    let opsCalls = 0;

    const fetchImpl = vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
      const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
      if (url.pathname === "/health") return Promise.resolve(json(200, { ok: true }));
      if (url.pathname === "/api/state") return Promise.resolve(json(200, makeRoomState(1)));
      if (url.pathname === "/api/live") return Promise.resolve(openSseStream(init?.signal).response);
      if (url.pathname === "/api/plugins/ops/reports" && init?.method === "POST") {
        opsCalls += 1;
        if (opsCalls === 1) {
          return Promise.resolve(
            json(409, {
              error: "The message changed.",
              code: "preview_mismatch",
              mismatch: { reason: "message_changed" },
            }),
          );
        }
        return Promise.resolve(
          json(200, {
            ok: true,
            reportId: 9,
            receipt: {
              reportId: 9,
              opsRoomId: 99,
              opsRoomName: "ops",
              incidentMessageId: 500,
              status: "open",
            },
          }),
        );
      }
      return Promise.resolve(json(200, { ok: true }));
    }) as unknown as typeof fetch;

    const store1 = createWorkspaceStore({ fetchImpl, demoMode: null });
    await store1.getState().connect({ primaryUrl: HUT, accessToken: "tok" });

    store1.getState().enqueueOpsReport(makeOpsPayload(55));
    await vi.waitFor(() => {
      expect(store1.getState().opsOutboxByMessage[55]?.status).toBe("review");
    });

    const persisted = outbox.rows.get(`${HUT}::ops-report:55`)!;
    expect(persisted.status).toBe("failed");
    expect(JSON.parse(persisted.payloadJson)).toMatchObject({ reviewReason: "message_changed" });
    store1.getState().dispose();

    // Fresh store hydrates review entry intact.
    const store2 = createWorkspaceStore({ fetchImpl, demoMode: null });
    await store2.getState().connect({ primaryUrl: HUT, accessToken: "tok" });
    await vi.waitFor(() => {
      expect(store2.getState().opsOutboxByMessage[55]?.status).toBe("review");
      expect(store2.getState().opsOutboxByMessage[55]?.payload.reviewReason).toBe("message_changed");
    });

    // Retry clears reviewReason, succeeds on server, and removes row from SQLite.
    store2.getState().retryOpsReport(55);
    await vi.waitFor(() => {
      expect(store2.getState().opsOutboxByMessage[55]).toBeUndefined();
      expect(outbox.rows.has(`${HUT}::ops-report:55`)).toBe(false);
    });

    // Discard removes persisted row without sending.
    store2.setState({ connectionMode: "offline" });
    store2.getState().enqueueOpsReport(makeOpsPayload(56));
    await vi.waitFor(() => expect(outbox.rows.has(`${HUT}::ops-report:56`)).toBe(true));
    store2.getState().discardOpsReport(56);
    await vi.waitFor(() => expect(outbox.rows.has(`${HUT}::ops-report:56`)).toBe(false));

    store2.getState().dispose();
  });
});
