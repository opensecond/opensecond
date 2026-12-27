import type { HydratedMirrorState } from "@opensecond/client-sync/mappers";
import type { MirrorMessageSearchHit } from "@opensecond/client-sync/mirrorDb";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { createElement } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { SpotlightDialog } from "@/features/shell/SpotlightDialog.tsx";
import { getDesktopBridge } from "@/platform/bridge.ts";
import type { OpenSecondBridge } from "@/shared/ipc.ts";
import { desktopPerf, getDesktopPerfSnapshot } from "./clientPerf.ts";
import { clearAllOfflineCache } from "./offlineCache.ts";
import { buildPreviewState } from "./previewFixtures.ts";
import { WorkspaceStoreProvider } from "./WorkspaceContext.tsx";
import { createWorkspaceStore } from "./workspaceStore.ts";

const HUT = "http://perf-test.local:18990";
let originalBridge: OpenSecondBridge | undefined;

function json(status: number, body: unknown): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

function makeRoomState(room: number, text: string, id: number) {
  const base = buildPreviewState(room, null);
  return {
    ...base,
    room,
    chat: [{ id, mine: false, time: "10:00", at: "2026-12-27T10:00:00.000Z", text }],
  };
}

function makeMirrorHydration(roomId: number): HydratedMirrorState {
  return {
    syncMeta: {
      serverId: HUT,
      lastSeq: 1,
      bootstrapAt: "2026-12-27T09:00:00.000Z",
      schemaVersion: 1,
      serverSchemaEpoch: null,
      etag: null,
      updatedAt: "2026-12-27T09:00:00.000Z",
    },
    spaces: [],
    rooms: [
      {
        serverId: HUT,
        id: roomId,
        spaceId: 1,
        parentId: null,
        taskId: null,
        name: "Main",
        kind: "ongoing",
        visibility: "private",
        archived: false,
        starred: false,
        unreadCount: 0,
        needsCount: 0,
        lastMessageId: 10,
        lastMessagePreview: "hello",
        lastMessageAt: "2026-12-27T09:00:00.000Z",
        lastMine: false,
        leadAgentId: null,
        groupBrief: null,
        groupBriefVersion: 0,
        groupBriefUpdatedBy: null,
        notificationMode: null,
        oldestLoadedMsgId: 10,
        newestLoadedMsgId: 10,
        hasEarlier: false,
        updatedAt: "2026-12-27T09:00:00.000Z",
        deletedAt: null,
        data: { id: roomId, name: "Main", active: true, busy: false, needs: 0, unread: 0, space: 1, lastId: 10 },
      },
    ],
    agents: [],
    roomMembersByRoom: {},
    activeMessages: [{ id: 10, mine: false, time: "09:00", at: "2026-12-27T09:00:00.000Z", text: "cached" }],
    threads: [],
    drafts: [],
    pendingOutbox: [],
    entities: [
      {
        serverId: HUT,
        kind: "state_envelope",
        entityKey: "workspace",
        roomId: null,
        payload: { on: true, room: roomId },
        etag: null,
        syncSeq: 1,
        updatedAt: "2026-12-27T09:00:00.000Z",
        expiresAt: null,
      },
    ],
  };
}

function installBridge(mirror: Partial<OpenSecondBridge["mirror"]>): void {
  const base = getDesktopBridge();
  window.opensecond = {
    ...base,
    mirror: {
      ...base.mirror,
      ...mirror,
    },
  };
}

beforeEach(() => {
  originalBridge = window.opensecond;
  desktopPerf.clear();
});

afterEach(async () => {
  cleanup();
  vi.useRealTimers();
  desktopPerf.clear();
  await clearAllOfflineCache().catch(() => undefined);
  if (originalBridge) window.opensecond = originalBridge;
  else delete window.opensecond;
});

describe("desktopPerf passive instrumentation", () => {
  it("exposes a capacity-256 ring buffer snapshot with summaries and counters", () => {
    const end = desktopPerf.startSpan("cold_boot", { roomId: 1 });
    end({ source: "mirror" });
    desktopPerf.recordSpan("fts_search", 12, { queryLen: 5 });
    desktopPerf.incrementCounter("sse_reconnect");
    desktopPerf.incrementCounter("sse_reconnect", 2);

    const snap = getDesktopPerfSnapshot();
    expect(snap.capacity).toBe(256);
    expect(snap.totalRecorded).toBe(2);
    expect(snap.counters.sse_reconnect).toBe(3);
    expect(snap.summaryByKind.cold_boot?.count).toBe(1);
    expect(snap.summaryByKind.fts_search?.p50Ms).toBe(12);
    expect(snap.spans.find((s) => s.kind === "cold_boot")?.meta).toEqual({ roomId: 1, source: "mirror" });
  });

  it("records cold_boot around mirror hydration during connect", async () => {
    installBridge({
      hydrateColdState: vi.fn(() => Promise.resolve(makeMirrorHydration(1))),
    });
    const fetchImpl = vi.fn((input: RequestInfo | URL) => {
      const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
      if (url.pathname === "/health") return Promise.resolve(json(200, { ok: true }));
      if (url.pathname === "/api/state") return Promise.resolve(json(200, makeRoomState(1, "live", 11)));
      if (url.pathname === "/api/live") return new Promise<Response>(() => undefined);
      return Promise.resolve(json(200, { ok: true }));
    }) as unknown as typeof fetch;

    const store = createWorkspaceStore({ fetchImpl, demoMode: null });
    await store.getState().connect({ primaryUrl: HUT, accessToken: "tok" });

    await vi.waitFor(() => {
      const cold = getDesktopPerfSnapshot().spans.find((s) => s.kind === "cold_boot");
      expect(cold).toBeDefined();
      expect(cold?.meta).toMatchObject({ roomId: 1, source: "mirror" });
    });
    store.getState().dispose();
  });

  it("records room_switch_mirror for memory/mirror hits and room_switch_network for uncached rooms", async () => {
    installBridge({
      listRoomMessages: vi.fn((_server: string, roomId: number) =>
        roomId === 3
          ? Promise.resolve([{ id: 30, mine: false, time: "10:00", at: "2026-12-27T10:00:00.000Z", text: "mirror-3" }])
          : Promise.resolve([]),
      ),
      getRoom: vi.fn(() => Promise.resolve(null)),
    });
    const fetchImpl = vi.fn((input: RequestInfo | URL) => {
      const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
      if (url.pathname === "/health") return Promise.resolve(json(200, { ok: true }));
      if (url.pathname === "/api/state") {
        const room = Number(url.searchParams.get("room") ?? 1);
        return Promise.resolve(json(200, makeRoomState(room, `net-${room}`, room * 10)));
      }
      if (url.pathname === "/api/live") return new Promise<Response>(() => undefined);
      return Promise.resolve(json(200, { ok: true }));
    }) as unknown as typeof fetch;

    const store = createWorkspaceStore({ fetchImpl, demoMode: null });
    await store.getState().connect({ primaryUrl: HUT, accessToken: "tok" });
    store.setState((s) => ({
      roomMessages: {
        ...s.roomMessages,
        2: [{ id: 20, mine: false, time: "10:00", at: "2026-12-27T10:00:00.000Z", text: "in-mem-2" }],
      },
    }));
    desktopPerf.clear();

    // In-memory hit -> 0ms room_switch_mirror
    store.getState().selectRoom(2);
    const memSpan = getDesktopPerfSnapshot().spans.find((s) => s.kind === "room_switch_mirror" && s.meta?.roomId === 2);
    expect(memSpan?.durationMs).toBe(0);
    expect(memSpan?.meta).toMatchObject({ roomId: 2, hit: "memory" });

    // SQLite mirror hit -> room_switch_mirror
    store.getState().selectRoom(3);
    await vi.waitFor(() => {
      const mirrorSpan = getDesktopPerfSnapshot().spans.find((s) => s.kind === "room_switch_mirror" && s.meta?.roomId === 3);
      expect(mirrorSpan?.meta).toMatchObject({ roomId: 3, hit: "mirror" });
    });

    // Uncached room (mirror miss) -> room_switch_network
    store.getState().selectRoom(4);
    await vi.waitFor(() => {
      const netSpan = getDesktopPerfSnapshot().spans.find((s) => s.kind === "room_switch_network" && s.meta?.roomId === 4);
      expect(netSpan).toBeDefined();
    });
    store.getState().dispose();
  });

  it("records fts_search around SpotlightDialog mirror.searchMessages without storing raw query text", async () => {
    vi.useFakeTimers();
    const hits: MirrorMessageSearchHit[] = [
      { roomId: 2, messageId: 101, text: "secret budget notes", mine: false, createdAt: "2026-12-27T10:00:00.000Z" },
    ];
    installBridge({
      searchMessages: vi.fn(() => Promise.resolve(hits)),
    });
    const store = createWorkspaceStore({ demoMode: null });
    store.setState({ connectionMode: "live", primaryUrl: HUT, spotlightOpen: true });
    render(
      createElement(
        ThemeProvider,
        null,
        createElement(
          ToastProvider,
          null,
          createElement(WorkspaceStoreProvider, { value: store }, createElement(SpotlightDialog, { isMac: false })),
        ),
      ),
    );

    fireEvent.change(screen.getByTestId("spotlight-input"), { target: { value: "budget" } });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(120);
    });

    const span = getDesktopPerfSnapshot().spans.find((s) => s.kind === "fts_search");
    expect(span).toBeDefined();
    expect(span?.meta).toMatchObject({ queryLen: 6, hitCount: 1, stale: false });
    expect(JSON.stringify(span?.meta)).not.toContain("budget");
  });

  it("increments sse_reconnect on unexpected disconnect and ignores intentional dispose/room-switch focus updates", async () => {
    const encoder = new TextEncoder();
    const focusBodies: { streamId: string; room: number | null }[] = [];
    let liveCall = 0;
    const fetchImpl = vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
      const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
      if (url.pathname === "/health") return Promise.resolve(json(200, { ok: true }));
      if (url.pathname === "/api/state") {
        const room = Number(url.searchParams.get("room") ?? 1);
        return Promise.resolve(json(200, makeRoomState(room, `r-${room}`, room)));
      }
      if (url.pathname === "/api/live/focus" && init?.method === "PUT") {
        const body = JSON.parse(typeof init.body === "string" ? init.body : "{}") as { streamId: string; room: number | null };
        focusBodies.push(body);
        return Promise.resolve(json(200, { ok: true, room: body.room, fullEphemeral: true }));
      }
      if (url.pathname === "/api/live") {
        liveCall += 1;
        if (liveCall === 1) {
          // Connects once, then closes unexpectedly to trigger reconnect.
          const stream = new ReadableStream<Uint8Array>({
            start(ctrl) {
              ctrl.enqueue(encoder.encode("event: message\ndata: null\n\n"));
              setTimeout(() => ctrl.close(), 10);
            },
          });
          return Promise.resolve(new Response(stream, { status: 200, headers: { "Content-Type": "text/event-stream" } }));
        }
        // Subsequent stream stays open across room focus updates until intentionally aborted by dispose.
        const stream = new ReadableStream<Uint8Array>({
          start(ctrl) {
            ctrl.enqueue(encoder.encode("event: message\ndata: null\n\n"));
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
      return Promise.resolve(json(200, { ok: true }));
    }) as unknown as typeof fetch;

    const store = createWorkspaceStore({ fetchImpl, demoMode: null });
    await store.getState().connect({ primaryUrl: HUT, accessToken: "tok" });

    await vi.waitFor(() => {
      expect(getDesktopPerfSnapshot().counters.sse_reconnect).toBe(1);
    });

    // Wait for second stream to establish (default retryMs is 2000ms), then switch room focus and dispose — must NOT reopen /api/live or increment sse_reconnect.
    await vi.waitFor(
      () => {
        expect(liveCall).toBeGreaterThanOrEqual(2);
        expect(store.getState().sseConnected).toBe(true);
      },
      { timeout: 5_000 },
    );
    store.getState().selectRoom(2);
    await vi.waitFor(() => {
      expect(focusBodies).toHaveLength(1);
      expect(focusBodies[0]?.room).toBe(2);
    });
    expect(liveCall).toBe(2);
    expect(store.getState().sseConnected).toBe(true);
    store.getState().dispose();
    expect(getDesktopPerfSnapshot().counters.sse_reconnect).toBe(1);
  });
});
