import { zstdCompressSync, zstdDecompressSync } from "node:zlib";
import type { RoomStreamEvent } from "@opensecond/api-types";
import {
  HOME_ENTITY_SSE_EVENTS as CLIENT_API_HOME_ENTITY_SSE_EVENTS,
  LIVE_DELIVERY_BUFFERED,
  OpenSecondHttp,
  extractRoomId,
  parseSseSeq,
} from "@opensecond/client-api";
import { describe, expect, it, vi } from "vitest";
import {
  HOME_ENTITY_SSE_EVENTS,
  decodeRoomStreamEvent,
  decodeSyncEntityFrame,
  extractHomeLiveRoomId,
  followHomeLive,
  generateStreamId,
  parseHomeLiveSeq,
  type HomeLiveEvent,
} from "./homeLive";
import { applyRoomStreamEvent, createLiveStore } from "./liveStore";

const UUID_V7_REGEX = /^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/;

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

function makeHttp(fetchImpl: (url: string, init: RequestInit) => Promise<Response>): OpenSecondHttp {
  return new OpenSecondHttp({
    baseUrl: () => "https://home.example.com",
    fetch: fetchImpl,
    auth: { accessToken: () => Promise.resolve("tok"), currentAccess: () => "tok", noteResponse: () => undefined },
  });
}

describe("homeLive — IDs, seq, and room helpers", () => {
  it("generates valid UUIDv7 identifiers via randomBytes, Web Crypto, and Math.random fallback", () => {
    const fixed = new Uint8Array(16).fill(0xab);
    const idFromBytes = generateStreamId(0x019500001234, (size) => {
      expect(size).toBe(16);
      return fixed;
    });
    expect(idFromBytes).toMatch(UUID_V7_REGEX);
    expect(idFromBytes.startsWith("01950000-1234-7bab-abab-")).toBe(true);
    // Does not mutate caller's buffer.
    expect(fixed.every((b) => b === 0xab)).toBe(true);

    // Web Crypto default path.
    expect(generateStreamId()).toMatch(UUID_V7_REGEX);

    // Math.random fallback when crypto is unavailable.
    const origCrypto = Object.getOwnPropertyDescriptor(globalThis, "crypto");
    Object.defineProperty(globalThis, "crypto", { value: undefined, configurable: true });
    try {
      expect(generateStreamId(Date.now())).toMatch(UUID_V7_REGEX);
    } finally {
      if (origCrypto) Object.defineProperty(globalThis, "crypto", origCrypto);
    }
  });

  it("parses monotonic seq numbers and extracts room ids", () => {
    expect(parseHomeLiveSeq("12", 15)).toBe(15);
    expect(parseHomeLiveSeq("12", 0)).toBe(12);
    expect(parseHomeLiveSeq("12", "bad")).toBe(12);
    expect(parseHomeLiveSeq("abc")).toBeNull();
    expect(parseHomeLiveSeq("-1")).toBeNull();

    expect(extractHomeLiveRoomId({ roomId: 4, room: 9 }, 2)).toBe(4);
    expect(extractHomeLiveRoomId({ room: 9 }, 2)).toBe(9);
    expect(extractHomeLiveRoomId({}, 2)).toBe(2);
    expect(extractHomeLiveRoomId({})).toBeNull();

    expect(HOME_ENTITY_SSE_EVENTS).toBe(CLIENT_API_HOME_ENTITY_SSE_EVENTS);
    expect(parseHomeLiveSeq).toBe(parseSseSeq);
    expect(extractHomeLiveRoomId).toBe(extractRoomId);
  });
});

describe("homeLive — frame decoders", () => {
  it("decodes all 7 typed SSE v5 entity frames and rejects malformed payloads", () => {
    const frames = [
      {
        id: "1",
        event: HOME_ENTITY_SSE_EVENTS.SPACE_UPDATED,
        data: JSON.stringify({ seq: 1, spaceId: 2, space: { id: 2, name: "Product" } }),
      },
      {
        id: "2",
        event: HOME_ENTITY_SSE_EVENTS.ROOM_UPDATED,
        data: JSON.stringify({ seq: 2, roomId: 10, room: { id: 10, name: "Launch" } }),
      },
      {
        id: "3",
        event: HOME_ENTITY_SSE_EVENTS.AGENT_UPDATED,
        data: JSON.stringify({ seq: 3, agent: { id: "helper", name: "Helper" } }),
      },
      {
        id: "4",
        event: HOME_ENTITY_SSE_EVENTS.GROUP_INFO_UPDATED,
        data: JSON.stringify({ seq: 4, roomId: 10, removedAgentId: "old" }),
      },
      {
        id: "5",
        event: HOME_ENTITY_SSE_EVENTS.CHAT_MESSAGE,
        data: JSON.stringify({
          seq: 5,
          roomId: 10,
          clientId: "cid-1",
          isGuestAuthored: true,
          turn: 7,
          agentId: "helper",
          message: { id: 51, text: "Guest hello", mine: false },
        }),
      },
      {
        id: "6",
        event: HOME_ENTITY_SSE_EVENTS.THREAD_UPDATED,
        data: JSON.stringify({ seq: 6, threadId: 90, changeKind: "status", deleted: false }),
      },
      {
        id: "7",
        event: HOME_ENTITY_SSE_EVENTS.APPROVAL_UPDATED,
        data: JSON.stringify({ seq: 7, approvalId: 400, deleted: true }),
      },
    ];

    const decoded = frames.map((f) => decodeSyncEntityFrame(f));
    expect(decoded.map((e) => e?.kind)).toEqual([
      "space_updated",
      "room_updated",
      "agent_updated",
      "group_info_updated",
      "chat_message",
      "thread_updated",
      "approval_updated",
    ]);
    expect(decoded[4]).toMatchObject({
      kind: "chat_message",
      seq: 5,
      roomId: 10,
      clientId: "cid-1",
      turn: 7,
      agentId: "helper",
      message: { id: 51, text: "Guest hello", clientId: "cid-1", isGuestAuthored: true },
    });
    expect(decoded[5]).toMatchObject({ kind: "thread_updated", seq: 6, threadId: 90, changeKind: "status", deleted: false });
    expect(decoded[6]).toMatchObject({ kind: "approval_updated", seq: 7, approvalId: 400, deleted: true });

    // Malformed payloads rejected cleanly.
    expect(decodeSyncEntityFrame({ event: "chat_message", data: "not-json" })).toBeUndefined();
    expect(decodeSyncEntityFrame({ event: "chat_message", data: JSON.stringify({ roomId: 1, message: [] }) })).toBeUndefined();
    expect(decodeSyncEntityFrame({ event: "agent_updated", data: JSON.stringify({}) })).toBeUndefined();
    expect(decodeSyncEntityFrame({ event: "unknown_event", data: JSON.stringify({ seq: 1 }) })).toBeUndefined();
    expect(decodeSyncEntityFrame({ event: "room_updated", data: JSON.stringify({}) }, 12)).toMatchObject({
      kind: "room_updated",
      roomId: 12,
    });
  });

  it("decodes all 10 RoomStreamEvent kinds with strict payload validation", () => {
    expect(decodeRoomStreamEvent("snapshot", JSON.stringify({ seq: 1, live: null }))?.kind).toBe("snapshot");
    expect(decodeRoomStreamEvent("delta", JSON.stringify({ turn: 1, seq: 2, text: "hi" }))?.kind).toBe("delta");
    expect(decodeRoomStreamEvent("think", JSON.stringify({ turn: 1, seq: 3, text: "hmm" }))?.kind).toBe("think");
    expect(decodeRoomStreamEvent("step", JSON.stringify({ turn: 1, seq: 4, doing: "Reading" }))?.kind).toBe("step");
    expect(decodeRoomStreamEvent("plan", JSON.stringify({ turn: 1, seq: 5, items: [] }))?.kind).toBe("plan");
    expect(decodeRoomStreamEvent("subagent", JSON.stringify({ turn: 1, seq: 6, subagents: [] }))?.kind).toBe("subagent");
    expect(decodeRoomStreamEvent("typing", JSON.stringify({ turn: 1, agentId: "main", state: "thinking" }))?.kind).toBe("typing");
    expect(decodeRoomStreamEvent("chat_message", JSON.stringify({ message: { id: 1 } }))?.kind).toBe("chat_message");
    expect(decodeRoomStreamEvent("turn_end", JSON.stringify({ turn: 1, reason: "replied" }))?.kind).toBe("turn_end");
    expect(decodeRoomStreamEvent("queue", JSON.stringify({ queued: [] }))?.kind).toBe("queue");

    expect(decodeRoomStreamEvent("delta", JSON.stringify({ turn: 1, text: 123 }))).toBeUndefined();
    expect(decodeRoomStreamEvent("chat_message", JSON.stringify({ message: [] }))).toBeUndefined();
    expect(decodeRoomStreamEvent("snapshot", JSON.stringify({ live: null }))).toBeUndefined();
    expect(decodeRoomStreamEvent("other", JSON.stringify({}))).toBeUndefined();
  });
});

describe("homeLive — followHomeLive", () => {
  it("sends Last-Event-ID & ?since=, reconnects, and stops cleanly on 400/404/405", async () => {
    for (const unsupportedStatus of [400, 404, 405] as const) {
      const seenHeaders: (string | null)[] = [];
      const seenUrls: string[] = [];
      const received: HomeLiveEvent[] = [];
      const connections: boolean[] = [];
      let unsupported = false;
      const controller = new AbortController();

      const http = makeHttp((url, init) => {
        seenUrls.push(url);
        seenHeaders.push(new Headers(init.headers).get("Last-Event-ID"));
        if (seenUrls.length === 1) {
          return Promise.resolve(
            sseStreamResponse(['id: 42\nevent: room_updated\ndata: {"seq":42,"roomId":10,"room":{"id":10,"name":"Live"}}\n\n']),
          );
        }
        return Promise.resolve(new Response(null, { status: unsupportedStatus }));
      });

      await followHomeLive(http, {
        signal: controller.signal,
        getSince: () => 41,
        retryMs: 1,
        onEvent: (ev) => received.push(ev),
        onConnection: (c) => connections.push(c),
        onUnsupported: () => {
          unsupported = true;
        },
      });

      expect(seenUrls[0]).toContain("v=5");
      expect(seenUrls[0]).toContain("scope=home");
      expect(seenUrls[0]).toContain("delivery=streaming");
      expect(seenUrls[0]).toContain("since=41");
      expect(seenHeaders[0]).toBe("41");
      expect(seenHeaders[1]).toBe("42");
      expect(seenUrls[1]).toContain("since=42");
      expect(received).toHaveLength(1);
      expect(connections).toEqual([true, false]);
      expect(unsupported).toBe(true);
    }
  });

  it("supports explicit buffered delivery and streamId factory precedence", async () => {
    const seenUrls: URL[] = [];
    const controller = new AbortController();
    const http = makeHttp((url) => {
      seenUrls.push(new URL(url));
      controller.abort();
      return Promise.resolve(sseStreamResponse([]));
    });

    await followHomeLive(http, {
      signal: controller.signal,
      getSince: () => 0,
      delivery: LIVE_DELIVERY_BUFFERED,
      createStreamId: () => "from-create-stream-id",
      generateClientId: () => "from-generate-client-id",
      onEvent: () => undefined,
    });
    expect(seenUrls[0]!.searchParams.get("delivery")).toBe("buffered");
    expect(seenUrls[0]!.searchParams.get("streamId")).toBe("from-create-stream-id");

    const controller2 = new AbortController();
    const http2 = makeHttp((url) => {
      seenUrls.push(new URL(url));
      controller2.abort();
      return Promise.resolve(sseStreamResponse([]));
    });
    await followHomeLive(http2, {
      signal: controller2.signal,
      getSince: () => 0,
      generateClientId: () => "from-generate-client-id",
      onEvent: () => undefined,
    });
    expect(seenUrls[1]!.searchParams.get("streamId")).toBe("from-generate-client-id");
  });

  it("multiplexes ephemeral room events onto Home SSE and integrates with liveStore without leaking chat_message", async () => {
    const receivedStreamEvents: { event: RoomStreamEvent; focusedRoomId: number | null }[] = [];
    const entityEvents: HomeLiveEvent[] = [];
    const controller = new AbortController();
    let readyStreamId = "";

    const http = makeHttp(() =>
      Promise.resolve(
        sseStreamResponse([
          'event: snapshot\ndata: {"seq":1,"live":{"text":"Draft","doing":"Thinking","steps":[],"turn":7},"lanes":[]}\n\n',
          'event: think\ndata: {"turn":7,"seq":2,"start":true,"text":"Checking notes"}\n\n',
          'event: delta\ndata: {"turn":7,"seq":3,"start":true,"text":"Live answer"}\n\n',
          'event: step\ndata: {"turn":7,"doing":"Searching","steps":[]}\n\n',
          'event: typing\ndata: {"turn":7,"agentId":"main","agentName":"Core","state":"composing","startedAt":"2026-12-25T10:00:00Z","thinkingSteps":[]}\n\n',
          'id: 50\nevent: chat_message\ndata: {"seq":50,"roomId":10,"message":{"id":99,"text":"Saved","mine":false}}\n\n',
          'event: turn_end\ndata: {"turn":7,"reason":"replied"}\n\n',
        ]),
      ),
    );

    await followHomeLive(http, {
      signal: controller.signal,
      getSince: () => 0,
      streamId: "live-stream-test",
      getFocusRoom: () => 10,
      onStreamReady: (sid) => {
        readyStreamId = sid;
      },
      onEvent: (ev) => entityEvents.push(ev),
      onStreamEvent: (event, focused) => {
        receivedStreamEvents.push({ event, focusedRoomId: focused });
        if (event.kind === "turn_end") controller.abort();
      },
    });

    expect(readyStreamId).toBe("live-stream-test");
    expect(entityEvents).toHaveLength(1);
    expect(entityEvents[0]?.kind).toBe("chat_message");
    expect(receivedStreamEvents.map((e) => e.event.kind)).toEqual(["snapshot", "think", "delta", "step", "typing", "turn_end"]);

    const liveStore = createLiveStore();
    liveStore.getState().setFollowing(10, true);
    for (const item of receivedStreamEvents) {
      applyRoomStreamEvent({ room: 10, event: item.event, liveStore });
    }
    expect(liveStore.getState().byRoom[10]).toBeNull();
  });

  it("negotiates sseCompress=zstd, decodes real zstd frames preserving id, and skips bad frames", async () => {
    const seenUrls: URL[] = [];
    const seenLastEventIds: (string | null)[] = [];
    const events: HomeLiveEvent[] = [];
    const controller = new AbortController();

    const payload = {
      seq: 42,
      roomId: 9,
      message: { id: 500, text: "Compressed home message", mine: false, at: "2026-12-25T12:00:00Z", time: "12:00" },
    };
    const b64 = Buffer.from(zstdCompressSync(Buffer.from(JSON.stringify(payload), "utf8"))).toString("base64");
    const wrapped = JSON.stringify({ event: "chat_message", encoding: "zstd", data: b64 });

    const http = makeHttp((url, init) => {
      seenUrls.push(new URL(url));
      seenLastEventIds.push(new Headers(init.headers).get("Last-Event-ID"));
      if (seenUrls.length === 1) {
        return Promise.resolve(
          sseStreamResponse([
            'id: 41\nevent: zstd\ndata: {"event":"chat_message","encoding":"zstd","data":"not-base64!!!"}\n\n',
            `id: 42\nevent: zstd\ndata: ${wrapped}\n\n`,
          ]),
        );
      }
      controller.abort();
      return Promise.resolve(sseStreamResponse([]));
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

  it("reconnects after transient errors and exits cleanly when aborted during backoff", async () => {
    vi.useFakeTimers();
    try {
      let attempts = 0;
      const connections: boolean[] = [];
      const controller = new AbortController();

      const http = makeHttp(() => {
        attempts += 1;
        if (attempts === 1) return Promise.resolve(new Response(null, { status: 503 }));
        if (attempts === 2) return Promise.reject(new Error("network drop"));
        return Promise.resolve(sseStreamResponse(['id: 5\nevent: space_updated\ndata: {"seq":5,"spaceId":1}\n\n']));
      });

      const done = followHomeLive(http, {
        signal: controller.signal,
        getSince: () => 0,
        retryMs: 500,
        onEvent: () => {
          controller.abort();
        },
        onConnection: (c) => connections.push(c),
      });

      await vi.advanceTimersByTimeAsync(1_500);
      await done;
      expect(attempts).toBe(3);
      expect(connections).toEqual([true, false]);
    } finally {
      vi.useRealTimers();
    }
  });
});
