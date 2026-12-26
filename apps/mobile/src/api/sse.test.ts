import { zstdCompressSync, zstdDecompressSync } from "node:zlib";
import { describe, expect, it } from "vitest";
import {
  LIVE_DELIVERY_STREAMING,
  followRoomLive,
  followSession,
  type Live,
  type RoomEntityStreamEvent,
  type RoomStreamEvent,
  type SessionLiveEvent,
} from "@/api";
import { parseSse, type SseMessage } from "@/api/sse";
import { fakeApi, streamBody } from "@/test/fakes";

async function collect(chunks: string[]): Promise<SseMessage[]> {
  const encoder = new TextEncoder();
  const body = new ReadableStream<Uint8Array>({
    start(c) {
      for (const chunk of chunks) c.enqueue(encoder.encode(chunk));
      c.close();
    },
  });
  const out: SseMessage[] = [];
  for await (const message of parseSse(body)) out.push(message);
  return out;
}

const sse = (body: ReadableStream<Uint8Array>) => new Response(body, { status: 200, headers: { "Content-Type": "text/event-stream" } });

describe("parseSse", () => {
  it("reads data, event names and ids across arbitrary chunk splits", async () => {
    const text = 'data: {"text":"","doing":"Reading"}\n\n: ping\n\nevent: state\nid: 4\ndata: one\ndata: two\n\ndata: null\n\n';
    const whole = await collect([text]);
    expect(whole).toEqual([
      { event: "message", data: '{"text":"","doing":"Reading"}' },
      { event: "state", data: "one\ntwo", id: "4" },
      { event: "message", data: "null", id: "4" },
    ]);
    for (const size of [1, 2, 3, 7]) {
      const chunks = text.match(new RegExp(`[\\s\\S]{1,${size}}`, "g"))!;
      expect(await collect(chunks)).toEqual(whole);
    }
  });

  it("takes CRLF and CR line ends, also split between chunks", async () => {
    expect(await collect(["data: a\r", "\n\r", "\ndata:b\r\r"])).toEqual([
      { event: "message", data: "a" },
      { event: "message", data: "b" },
    ]);
  });

  it("drops a message cut off before its blank line", async () => {
    expect(await collect(["data: whole\n\ndata: cut"])).toEqual([{ event: "message", data: "whole" }]);
  });
});

describe("followRoomLive", () => {
  it("hands over each live line and the end of the turn, and reconnects after a drop", async () => {
    const { server, http } = fakeApi();
    const streams: ReturnType<typeof streamBody>[] = [];
    server.on("GET", "/api/live", () => {
      const s = streamBody();
      streams.push(s);
      return sse(s.body);
    });
    const seen: (Live | null)[] = [];
    const connections: boolean[] = [];
    const controller = new AbortController();
    const done = followRoomLive(http, 3, (live) => seen.push(live), {
      signal: controller.signal,
      retryMs: 5,
      onConnection: (c) => connections.push(c),
    });

    await until(() => streams.length === 1);
    streams[0]!.write('data: {"text":"","doing":"Checking the Mac"}\n\n');
    streams[0]!.write(": ping\n\ndata: null\n\n");
    await until(() => seen.length === 2);
    streams[0]!.end();
    await until(() => streams.length === 2);
    streams[1]!.write('data: {"text":"","doing":"Again"}\n\n');
    await until(() => seen.length === 3);
    controller.abort();
    await done;

    expect(seen).toEqual([{ text: "", doing: "Checking the Mac" }, null, { text: "", doing: "Again" }]);
    expect(connections).toEqual([true, false, true, false]);
    expect(server.to("/api/live")[0]!.url.searchParams.get("room")).toBe("3");
    expect(server.to("/api/live")[0]!.url.searchParams.get("v")).toBe("5");
    expect(server.to("/api/live")[0]!.url.searchParams.get("delivery")).toBe("buffered");
  });

  it("decodes v5 typing heartbeat events", async () => {
    const { server, http } = fakeApi();
    const streams: ReturnType<typeof streamBody>[] = [];
    server.on("GET", "/api/live", () => {
      const s = streamBody();
      streams.push(s);
      return sse(s.body);
    });
    const events: unknown[] = [];
    const controller = new AbortController();
    const done = followRoomLive(http, 3, () => undefined, {
      signal: controller.signal,
      retryMs: 5,
      onStreamEvent: (e) => events.push(e),
    });
    await until(() => streams.length === 1);
    streams[0]!.write(
      'event: typing\ndata: {"turn":9,"seq":12,"agentId":"main","agentName":"Assistant","state":"tooling","hint":"Reading files","startedAt":"2026-12-24T10:00:00Z"}\n\n',
    );
    await until(() => events.length === 1);
    controller.abort();
    await done;
    expect(events[0]).toMatchObject({
      kind: "typing",
      payload: { turn: 9, seq: 12, agentId: "main", state: "tooling", hint: "Reading files" },
    });
  });

  it("supports delivery=streaming for 1:1 direct rooms and decodes delta/think frames", async () => {
    const { server, http } = fakeApi();
    const streams: ReturnType<typeof streamBody>[] = [];
    server.on("GET", "/api/live", () => {
      const s = streamBody();
      streams.push(s);
      return sse(s.body);
    });
    const events: RoomStreamEvent[] = [];
    const controller = new AbortController();
    const done = followRoomLive(http, 1, () => undefined, {
      signal: controller.signal,
      retryMs: 5,
      delivery: LIVE_DELIVERY_STREAMING,
      onStreamEvent: (e) => events.push(e),
    });
    await until(() => streams.length === 1);
    streams[0]!.write('event: think\ndata: {"turn":4,"seq":1,"start":true,"text":"Checking notes"}\n\n');
    streams[0]!.write('event: delta\ndata: {"turn":4,"seq":2,"start":true,"text":"Hello live"}\n\n');
    await until(() => events.length === 2);
    controller.abort();
    await done;
    expect(server.to("/api/live")[0]!.url.searchParams.get("delivery")).toBe("streaming");
    expect(events.map((e) => e.kind)).toEqual(["think", "delta"]);
  });

  it("decodes v3 plan, subagent, and grouped step stream events", async () => {
    const { server, http } = fakeApi();
    const streams: ReturnType<typeof streamBody>[] = [];
    server.on("GET", "/api/live", () => {
      const s = streamBody();
      streams.push(s);
      return sse(s.body);
    });
    const events: unknown[] = [];
    const controller = new AbortController();
    const done = followRoomLive(http, 3, () => undefined, {
      signal: controller.signal,
      retryMs: 5,
      onStreamEvent: (e) => events.push(e),
    });
    await until(() => streams.length === 1);
    streams[0]!.write(
      'event: plan\ndata: {"turn":2,"seq":1,"source":"acp_steps","items":[{"id":"1","title":"Check","status":"in_progress"}]}\n\n',
    );
    streams[0]!.write(
      'event: subagent\ndata: {"turn":2,"seq":2,"subagents":[{"id":"s1","role":"Researcher","status":"running","toolCount":1}]}\n\n',
    );
    await until(() => events.length === 2);
    controller.abort();
    await done;
    expect(events[0]).toMatchObject({ kind: "plan", payload: { turn: 2, source: "acp_steps" } });
    expect(events[1]).toMatchObject({ kind: "subagent", payload: { turn: 2, subagents: [{ role: "Researcher" }] } });
  });

  it("decodes the room's queue, whole, whenever it changes", async () => {
    const { server, http } = fakeApi();
    const streams: ReturnType<typeof streamBody>[] = [];
    server.on("GET", "/api/live", () => {
      const s = streamBody();
      streams.push(s);
      return sse(s.body);
    });
    const events: unknown[] = [];
    const controller = new AbortController();
    const done = followRoomLive(http, 3, () => undefined, {
      signal: controller.signal,
      retryMs: 5,
      onStreamEvent: (e) => events.push(e),
    });
    await until(() => streams.length === 1);
    streams[0]!.write('event: queue\ndata: {"queued":[{"id":4,"text":"Also…","fullText":"Also Friday","at":"2026-12-10T08:00:00Z"}]}\n\n');
    streams[0]!.write('event: queue\ndata: {"queued":[]}\n\n');
    await until(() => events.length === 2);
    controller.abort();
    await done;
    expect(events[0]).toEqual({
      kind: "queue",
      payload: { queued: [{ id: 4, text: "Also…", fullText: "Also Friday", at: "2026-12-10T08:00:00Z" }] },
    });
    expect(events[1]).toEqual({ kind: "queue", payload: { queued: [] } });
  });

  it("dispatches task_live events to onTaskLive and ignores malformed payloads", async () => {
    const { server, http } = fakeApi();
    const streams: ReturnType<typeof streamBody>[] = [];
    server.on("GET", "/api/live", () => {
      const s = streamBody();
      streams.push(s);
      return sse(s.body);
    });
    const taskEvents: unknown[] = [];
    const controller = new AbortController();
    const done = followRoomLive(http, 3, () => undefined, {
      signal: controller.signal,
      retryMs: 5,
      onTaskLive: (e) => taskEvents.push(e),
    });
    await until(() => streams.length === 1);
    streams[0]!.write('event: task_live\ndata: {"bad":true}\n\n');
    streams[0]!.write(
      'event: task_live\ndata: {"taskId":42,"status":"working","state":"running","doing":"Starting","updatedAt":"2026-12-10T08:00:00Z"}\n\n',
    );
    await until(() => taskEvents.length === 1);
    controller.abort();
    await done;
    expect(taskEvents[0]).toEqual({
      taskId: 42,
      status: "working",
      state: "running",
      doing: "Starting",
      updatedAt: "2026-12-10T08:00:00Z",
    });
  });
});

describe("a quiet stream", () => {
  it("is dropped and opened again when nothing arrives, not even a ping", async () => {
    const { server, http } = fakeApi();
    let opened = 0;
    server.on("GET", "/api/live", () => {
      opened++;
      return sse(streamBody().body);
    });
    const controller = new AbortController();
    const done = followRoomLive(http, 1, () => undefined, { signal: controller.signal, retryMs: 1, idleMs: 15 });
    await until(() => opened >= 3);
    controller.abort();
    await done;
  });

  it("negotiates sseCompress=zstd and unwraps real zstd-compressed chat_message frames preserving id", async () => {
    const { server, http } = fakeApi();
    server.on("GET", "/api/live", () => {
      const payload = {
        seq: 42,
        roomId: 3,
        message: { id: 101, text: "Compressed room reply", mine: false, at: "2026-12-25T12:00:00Z", time: "12:00" },
      };
      const b64 = Buffer.from(zstdCompressSync(Buffer.from(JSON.stringify(payload), "utf8"))).toString("base64");
      const s = streamBody();
      s.write(`id: 42\nevent: zstd\ndata: ${JSON.stringify({ event: "chat_message", encoding: "zstd", data: b64 })}\n\n`);
      s.write(`id: 43\nevent: zstd\ndata: {"event":"chat_message","encoding":"zstd","data":"bad!!!"}\n\n`);
      s.end();
      return sse(s.body);
    });
    const entityEvents: RoomEntityStreamEvent[] = [];
    const streamEvents: RoomStreamEvent[] = [];
    const controller = new AbortController();
    const done = followRoomLive(http, 3, () => undefined, {
      signal: controller.signal,
      retryMs: 5,
      decompressZstd: (data) => new Uint8Array(zstdDecompressSync(data)),
      onEntityEvent: (event) => entityEvents.push(event),
      onStreamEvent: (event) => {
        streamEvents.push(event);
        controller.abort();
      },
    });
    await done;
    expect(server.to("/api/live")[0]!.url.searchParams.get("sseCompress")).toBe("zstd");
    expect(entityEvents).toMatchObject([{ kind: "chat_message", seq: 42, roomId: 3, message: { id: 101, text: "Compressed room reply" } }]);
    expect(streamEvents).toMatchObject([{ kind: "chat_message", payload: { message: { id: 101, text: "Compressed room reply" } } }]);
  });
});

describe("followSession", () => {
  it("asks only for steps after the last one seen when it reconnects", async () => {
    const { server, http } = fakeApi();
    const streams: ReturnType<typeof streamBody>[] = [];
    server.on("GET", "/api/runner/sessions/r-1a2b/live", () => {
      const s = streamBody();
      streams.push(s);
      return sse(s.body);
    });
    const events: SessionLiveEvent[] = [];
    const controller = new AbortController();
    const done = followSession(http, "r-1a2b", { after: 10 }, (e) => events.push(e), { signal: controller.signal, retryMs: 5 });

    await until(() => streams.length === 1);
    streams[0]!.write('data: {"type":"step","step":{"seq":11,"turn":"r-1a2b:2","at":null,"kind":"text","text":"Hi"}}\n\n');
    streams[0]!.write('data: {"type":"delta","turn":"r-1a2b:2","text":"Wor","start":true}\n\n');
    await until(() => events.length === 2);
    streams[0]!.end();
    await until(() => streams.length === 2);
    controller.abort();
    await done;

    expect(server.to("/api/runner/sessions/r-1a2b/live").map((r) => r.url.searchParams.get("after"))).toEqual(["10", "11"]);
    expect(events.map((e) => e.type)).toEqual(["step", "delta"]);
  });
});

async function until(check: () => boolean): Promise<void> {
  for (let i = 0; i < 200 && !check(); i++) await new Promise((resolve) => setTimeout(resolve, 2));
  expect(check()).toBe(true);
}
