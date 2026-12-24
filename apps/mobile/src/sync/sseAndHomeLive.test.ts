import { QueryClient } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createApi, OpenSecondHttp } from "@/api";
import { createMirrorDb } from "@/mirror";
import { createNodeSqliteAdapter } from "@/mirror/nodeSqliteAdapter";
import { createChatStore } from "@/state/chat";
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
});
