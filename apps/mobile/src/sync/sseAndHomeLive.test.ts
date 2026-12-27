import { zstdCompressSync, zstdDecompressSync } from "node:zlib";
import { QueryClient } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createApi, OpenSecondHttp, setLiveFocus, type RoomStreamEvent } from "@/api";
import { createMirrorDb } from "@/mirror";
import { createNodeSqliteAdapter } from "@/mirror/nodeSqliteAdapter";
import { createChatStore } from "@/state/chat";
import { applyRoomStreamEvent, createLiveStore, shouldUsePerRoomSse } from "@/state/live";
import { effectiveStatePollMs, pollMs } from "@/state/statePolling";
import { followHomeLive } from "./homeLive";
import { createSseGapTracker } from "./sseGapTracker";
import { createSyncEngine } from "./syncEngine";
import type { SyncSseEvent } from "./types";

function sseStreamResponse(chunks: string[]): Response {
  const encoder = new TextEncoder();
  const body = new ReadableStream<Uint8Array>({
    start(controller) {
      for (const chunk of chunks) {
        controller.enqueue(encoder.encode(chunk));
      }
      controller.close();
    },
  });
  return new Response(body, { status: 200, headers: { "Content-Type": "text/event-stream" } });
}

describe("SSE v5 monotonic seq, 250 ms gap coalescing & Global Home SSE", () => {
  afterEach(() => {
    vi.useRealTimers();
  });

  it("ignores duplicate/stale seq frames, reorders inside 250 ms window, and coalesces real gaps into one catch-up", () => {
    vi.useFakeTimers();
    const applied: number[] = [];
    const gaps: number[] = [];

    const tracker = createSseGapTracker<{ label: string }>({
      initialSeq: 10,
      gapGraceMs: 250,
      onApply: (_event, seq) => {
        if (seq !== null) applied.push(seq);
      },
      onGapDetected: (lastSeq) => gaps.push(lastSeq),
    });

    // Duplicate/stale frames ignored idempotently.
    expect(tracker.receive(9, { label: "old" })).toBe("duplicate");
    expect(tracker.receive(10, { label: "dup" })).toBe("duplicate");
    expect(applied).toEqual([]);

    // Out-of-order seq 12 arrives first, then seq 11 inside 250 ms -> drains in order, zero catch-up!
    expect(tracker.receive(12, { label: "twelve" })).toBe("buffered");
    vi.advanceTimersByTime(100);
    expect(tracker.receive(11, { label: "eleven" })).toBe("applied");
    expect(applied).toEqual([11, 12]);
    vi.advanceTimersByTime(300);
    expect(gaps).toEqual([]);

    // True gap (missing seq 13): 14, 15, 16 buffered -> exactly ONE coalesced catch-up at 250 ms!
    tracker.receive(14, { label: "14" });
    tracker.receive(15, { label: "15" });
    tracker.receive(16, { label: "16" });
    vi.advanceTimersByTime(249);
    expect(gaps).toEqual([]);
    vi.advanceTimersByTime(1);
    expect(gaps).toEqual([12]);

    // Sync advances cursor to 13 -> drains buffered 14, 15, 16 cleanly.
    tracker.setAppliedSeq(13);
    expect(applied).toEqual([11, 12, 14, 15, 16]);
    expect(tracker.getAppliedSeq()).toBe(16);
    tracker.dispose();
  });

  it("patches all 7 typed SSE v5 entity events into SQLite mirror without extra fetches", () => {
    const adapter = createNodeSqliteAdapter(":memory:");
    const mirror = createMirrorDb(adapter);
    const http = new OpenSecondHttp({
      baseUrl: () => "https://home.example.com",
      fetch: () => Promise.reject(new Error("should not fetch")),
      auth: { accessToken: () => Promise.resolve("tok"), currentAccess: () => "tok", noteResponse: () => undefined },
    });
    const api = createApi(http);
    const engine = createSyncEngine({
      mirror,
      api,
      queryClient: new QueryClient(),
      chatStore: createChatStore(api),
    });
    const sid = "machine:sse";
    engine.hydrateSync(sid, 10);

    const events: SyncSseEvent[] = [
      {
        kind: "space_updated",
        seq: 1,
        spaceId: 2,
        space: { id: 2, name: "Product", kind: "shared", personal: false, createdAt: "2026-12-24T10:00:00Z" },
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
          joinedAt: "2026-12-24T10:00:00Z",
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
        message: { id: 51, text: "Guest hello", mine: false, at: "2026-12-24T10:01:00Z", time: "now", isGuestAuthored: true },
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
          createdAt: "2026-12-24T10:01:00Z",
          updatedAt: "2026-12-24T10:01:00Z",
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
          createdAt: "2026-12-24T10:01:00Z",
          kind: "action",
          state: "pending",
          title: "Approve run",
        } as unknown as Extract<SyncSseEvent, { kind: "approval_updated" }>["approval"],
      },
    ];

    for (const ev of events) {
      engine.handleSseEntityEvent(sid, ev);
    }
    // Duplicate seq 5 ignored.
    engine.handleSseEntityEvent(sid, {
      kind: "chat_message",
      seq: 5,
      roomId: 10,
      message: { id: 51, text: "Should be ignored", mine: false, at: "2026-12-24T10:01:00Z", time: "now" },
    });

    expect(mirror.getSyncMeta(sid)?.lastSeq).toBe(7);
    expect(mirror.listSpaces(sid).map((s) => s.name)).toEqual(["Product"]);
    expect(mirror.listRooms(sid).map((r) => r.name)).toEqual(["Launch"]);
    expect(mirror.listAgents(sid).map((a) => a.id)).toEqual(["helper"]);
    expect(mirror.listRoomMembers(sid, 10)[0]?.isGuest).toBe(true);
    expect(mirror.listMessages(sid, 10)[0]?.text).toBe("Guest hello");
    expect(mirror.listMessages(sid, 10)[0]?.isGuestAuthored).toBe(true);
    expect(mirror.listThreads(sid).map((t) => t.id)).toEqual([90]);
    expect(mirror.getEntity(sid, "approvals", "400")).not.toBeNull();

    engine.dispose();
    adapter.closeSync();
  });

  it("Global Home SSE sends Last-Event-ID, suspends 3 s polling while connected, and falls back cleanly on 404", async () => {
    const seenHeaders: (string | null)[] = [];
    const seenUrls: string[] = [];
    const received: SyncSseEvent[] = [];
    const controller = new AbortController();

    const http = new OpenSecondHttp({
      baseUrl: () => "https://home.example.com",
      fetch: (url, init) => {
        seenUrls.push(url);
        seenHeaders.push(new Headers(init.headers).get("Last-Event-ID"));
        if (seenUrls.length === 1) {
          return Promise.resolve(
            sseStreamResponse([
              'id: 42\nevent: room_updated\ndata: {"seq":42,"roomId":10,"room":{"id":10,"name":"Live","active":true,"busy":false,"project":false,"unread":0}}\n\n',
            ]),
          );
        }
        return Promise.resolve(new Response(null, { status: 404 }));
      },
      auth: { accessToken: () => Promise.resolve("tok"), currentAccess: () => "tok", noteResponse: () => undefined },
    });

    let unsupported = false;
    await followHomeLive(http, {
      signal: controller.signal,
      getSince: () => 41,
      retryMs: 1,
      onEvent: (ev) => received.push(ev),
      onUnsupported: () => {
        unsupported = true;
      },
    });

    expect(seenUrls[0]).toContain("v=5");
    expect(seenUrls[0]).toContain("scope=home");
    expect(seenHeaders[0]).toBe("41");
    expect(seenHeaders[1]).toBe("42");
    expect(received).toHaveLength(1);
    expect(unsupported).toBe(true);

    // Polling suspends only when Home SSE is healthy & connected.
    expect(effectiveStatePollMs({ failing: false, following: false, homeFollowing: true })).toBe(false);
    expect(effectiveStatePollMs({ failing: false, following: false, homeFollowing: false })).toBe(pollMs);
    expect(effectiveStatePollMs({ failing: true, following: false, homeFollowing: true })).toBe(1_000);
  });

  it("multiplexes ephemeral room events over single Home SSE stream and updates focus via PUT /api/live/focus", async () => {
    const seenUrls: string[] = [];
    const receivedStreamEvents: { event: RoomStreamEvent; focusedRoomId: number | null }[] = [];
    const focusPayloads: { streamId: string; room: number | null }[] = [];
    const controller = new AbortController();
    let readyStreamId = "";
    let focusRoom: number | null = 10;

    const http = new OpenSecondHttp({
      baseUrl: () => "https://home.example.com",
      fetch: (url, init) => {
        const parsed = new URL(url);
        seenUrls.push(url);
        if (parsed.pathname === "/api/live") {
          return Promise.resolve(
            sseStreamResponse([
              'event: snapshot\ndata: {"seq":1,"live":{"text":"Draft","doing":"Thinking","steps":[],"turn":7},"lanes":[]}\n\n',
              'event: think\ndata: {"turn":7,"seq":2,"start":true,"text":"Checking notes"}\n\n',
              'event: delta\ndata: {"turn":7,"seq":3,"start":true,"text":"Live answer"}\n\n',
              'event: step\ndata: {"turn":7,"doing":"Searching","steps":[]}\n\n',
              'event: typing\ndata: {"turn":7,"agentId":"main","agentName":"Core","state":"composing","startedAt":"2026-12-25T10:00:00Z","thinkingSteps":[]}\n\n',
              'event: turn_end\ndata: {"turn":7,"reason":"replied"}\n\n',
            ]),
          );
        }
        if (parsed.pathname === "/api/live/focus" && init.method === "PUT") {
          focusPayloads.push(JSON.parse(String(init.body)) as { streamId: string; room: number | null });
          return Promise.resolve(
            new Response(JSON.stringify({ ok: true, room: focusPayloads.at(-1)?.room ?? null, fullEphemeral: true }), {
              status: 200,
              headers: { "Content-Type": "application/json" },
            }),
          );
        }
        return Promise.resolve(new Response(null, { status: 404 }));
      },
      auth: { accessToken: () => Promise.resolve("tok"), currentAccess: () => "tok", noteResponse: () => undefined },
    });

    await followHomeLive(http, {
      signal: controller.signal,
      getSince: () => 0,
      streamId: "mobile-stream-test",
      getFocusRoom: () => focusRoom,
      onStreamReady: (sid) => {
        readyStreamId = sid;
      },
      onEvent: () => undefined,
      onStreamEvent: (event, focused) => {
        receivedStreamEvents.push({ event, focusedRoomId: focused });
        if (event.kind === "turn_end") {
          controller.abort();
        }
      },
    });

    expect(readyStreamId).toBe("mobile-stream-test");
    expect(seenUrls[0]).toContain("delivery=streaming");
    expect(seenUrls[0]).toContain("streamId=mobile-stream-test");
    expect(seenUrls[0]).toContain("focusRoom=10");
    expect(receivedStreamEvents.map((e) => e.event.kind)).toEqual(["snapshot", "think", "delta", "step", "typing", "turn_end"]);

    const liveStore = createLiveStore();
    liveStore.getState().setFollowing(10, true);
    applyRoomStreamEvent({ room: 10, event: receivedStreamEvents[0]!.event, liveStore });
    applyRoomStreamEvent({ room: 10, event: receivedStreamEvents[1]!.event, liveStore });
    expect(liveStore.getState().byRoom[10]?.thinking).toBe("Checking notes");
    applyRoomStreamEvent({ room: 10, event: receivedStreamEvents[2]!.event, liveStore });
    expect(liveStore.getState().byRoom[10]?.text).toBe("Live answer");
    applyRoomStreamEvent({ room: 10, event: receivedStreamEvents[3]!.event, liveStore });
    expect(liveStore.getState().byRoom[10]?.doing).toBe("Searching");
    applyRoomStreamEvent({ room: 10, event: receivedStreamEvents[4]!.event, liveStore });
    expect(liveStore.getState().typingStateByRoom[10]?.main).toBe("composing");
    applyRoomStreamEvent({ room: 10, event: receivedStreamEvents[5]!.event, liveStore });
    expect(liveStore.getState().byRoom[10]).toBeNull();

    focusRoom = 22;
    const focusRes = await setLiveFocus(http, { streamId: readyStreamId, room: focusRoom });
    expect(focusRes).toEqual({ ok: true, room: 22, fullEphemeral: true });
    expect(focusPayloads).toEqual([{ streamId: "mobile-stream-test", room: 22 }]);
    expect(shouldUsePerRoomSse({ homeSseSupported: true, homeFocusSupported: true })).toBe(false);
    expect(shouldUsePerRoomSse({ homeSseSupported: true, homeFocusSupported: null })).toBe(false);
    expect(shouldUsePerRoomSse({ homeSseSupported: true, homeFocusSupported: false })).toBe(true);
    expect(shouldUsePerRoomSse({ homeSseSupported: false, homeFocusSupported: true })).toBe(true);
  });

  it("parses fullEphemeral strictly as boolean true in setLiveFocus", async () => {
    let payload: Record<string, unknown> = { ok: true, room: 10 };
    const http = new OpenSecondHttp({
      baseUrl: () => "https://home.example.com",
      fetch: () => Promise.resolve(new Response(JSON.stringify(payload), { status: 200, headers: { "Content-Type": "application/json" } })),
      auth: { accessToken: () => Promise.resolve("tok"), currentAccess: () => "tok", noteResponse: () => undefined },
    });

    expect(await setLiveFocus(http, { streamId: "s1", room: 10 })).toEqual({ ok: true, room: 10, fullEphemeral: false });

    payload = { ok: true, room: 10, fullEphemeral: false };
    expect(await setLiveFocus(http, { streamId: "s1", room: 10 })).toEqual({ ok: true, room: 10, fullEphemeral: false });

    payload = { ok: true, room: 10, fullEphemeral: "true" };
    expect(await setLiveFocus(http, { streamId: "s1", room: 10 })).toEqual({ ok: true, room: 10, fullEphemeral: false });

    payload = { ok: true, room: 10, fullEphemeral: true };
    expect(await setLiveFocus(http, { streamId: "s1", room: 10 })).toEqual({ ok: true, room: 10, fullEphemeral: true });
  });

  it("gates single multiplexed Home SSE on PUT /api/live/focus returning fullEphemeral: true", async () => {
    async function runProbe(focusBody: Record<string, unknown>) {
      const adapter = createNodeSqliteAdapter(":memory:");
      const mirror = createMirrorDb(adapter);
      let focusCalls = 0;
      const http = new OpenSecondHttp({
        baseUrl: () => "https://home.example.com",
        fetch: (url, init) => {
          const parsed = new URL(url);
          if (parsed.pathname === "/api/live") {
            const body = new ReadableStream<Uint8Array>({
              start(controller) {
                init.signal?.addEventListener("abort", () => {
                  try {
                    controller.close();
                  } catch {
                    // Stream already closed.
                  }
                });
              },
            });
            return Promise.resolve(new Response(body, { status: 200, headers: { "Content-Type": "text/event-stream" } }));
          }
          if (parsed.pathname === "/api/live/focus" && init.method === "PUT") {
            focusCalls += 1;
            return Promise.resolve(
              new Response(JSON.stringify(focusBody), { status: 200, headers: { "Content-Type": "application/json" } }),
            );
          }
          return Promise.resolve(new Response(null, { status: 404 }));
        },
        auth: { accessToken: () => Promise.resolve("tok"), currentAccess: () => "tok", noteResponse: () => undefined },
      });
      const api = createApi(http);
      const engine = createSyncEngine({
        mirror,
        api,
        queryClient: new QueryClient(),
        chatStore: createChatStore(api),
        isForeground: () => true,
      });

      try {
        engine.setFocusedRoom(10);
        engine.startHomeStream("machine:focus-gate");
        await vi.waitFor(() => {
          expect(focusCalls).toBe(1);
          expect(engine.isHomeFocusSupported()).not.toBeNull();
        });
        return {
          homeSseSupported: engine.isHomeSseSupported(),
          homeFocusSupported: engine.isHomeFocusSupported(),
        };
      } finally {
        engine.dispose();
        adapter.closeSync();
      }
    }

    const legacy = await runProbe({ ok: true, room: 10 });
    expect(legacy.homeFocusSupported).toBe(false);
    expect(shouldUsePerRoomSse(legacy)).toBe(true);

    const explicitFalse = await runProbe({ ok: true, room: 10, fullEphemeral: false });
    expect(explicitFalse.homeFocusSupported).toBe(false);
    expect(shouldUsePerRoomSse(explicitFalse)).toBe(true);

    const full = await runProbe({ ok: true, room: 10, fullEphemeral: true });
    expect(full.homeFocusSupported).toBe(true);
    expect(shouldUsePerRoomSse(full)).toBe(false);
  });

  it("distinguishes transient stream-not-found 404 from unsupported older servers on PUT /api/live/focus", async () => {
    let body = { error: "Active live stream not found." };
    const http = new OpenSecondHttp({
      baseUrl: () => "https://home.example.com",
      fetch: () => Promise.resolve(new Response(JSON.stringify(body), { status: 404, headers: { "Content-Type": "application/json" } })),
      auth: { accessToken: () => Promise.resolve("tok"), currentAccess: () => "tok", noteResponse: () => undefined },
    });

    const transient = await setLiveFocus(http, { streamId: "stream-a", room: 1 });
    expect(transient).toEqual({ ok: false, unsupported: false, streamNotFound: true, status: 404 });

    body = { error: "Not found" };
    const legacy = await setLiveFocus(http, { streamId: "stream-a", room: 1 });
    expect(legacy).toEqual({ ok: false, unsupported: true, streamNotFound: false, status: 404 });
  });

  it("negotiates sseCompress=zstd on Home SSE, decodes real zstd frames preserving id, and skips bad frames", async () => {
    const seenUrls: URL[] = [];
    const seenLastEventIds: (string | null)[] = [];
    const events: SyncSseEvent[] = [];
    const controller = new AbortController();

    const payload = {
      seq: 42,
      roomId: 9,
      message: { id: 500, text: "Compressed home message", mine: false, at: "2026-12-25T12:00:00Z", time: "12:00" },
    };
    const b64 = Buffer.from(zstdCompressSync(Buffer.from(JSON.stringify(payload), "utf8"))).toString("base64");
    const wrapped = JSON.stringify({ event: "chat_message", encoding: "zstd", data: b64 });

    const http = new OpenSecondHttp({
      baseUrl: () => "https://home.example.com",
      fetch: (url, init) => {
        seenUrls.push(new URL(url));
        seenLastEventIds.push(new Headers(init.headers).get("Last-Event-ID"));
        if (seenUrls.length === 1) {
          return Promise.resolve(
            sseStreamResponse([
              `id: 41\nevent: zstd\ndata: {"event":"chat_message","encoding":"zstd","data":"not-base64!!!"}\n\n`,
              `id: 42\nevent: zstd\ndata: ${wrapped}\n\n`,
            ]),
          );
        }
        controller.abort();
        return Promise.resolve(sseStreamResponse([]));
      },
      auth: { accessToken: () => Promise.resolve("tok"), currentAccess: () => "tok", noteResponse: () => undefined },
    });

    await followHomeLive(http, {
      signal: controller.signal,
      retryMs: 5,
      getSince: () => 10,
      decompressZstd: (data) => new Uint8Array(zstdDecompressSync(data)),
      onEvent: (event) => events.push(event),
    });

    expect(seenUrls[0]!.searchParams.get("sseCompress")).toBe("zstd");
    expect(seenLastEventIds[0]).toBe("10");
    expect(seenLastEventIds[1]).toBe("42");
    expect(events).toHaveLength(1);
    expect(events[0]).toMatchObject({
      kind: "chat_message",
      seq: 42,
      roomId: 9,
      message: { id: 500, text: "Compressed home message" },
    });
  });
});
