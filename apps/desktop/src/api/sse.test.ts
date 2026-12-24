import { describe, expect, it } from "vitest";
import {
  decodeGoalsEvent,
  decodePluginLiveEvent,
  decodeProvisionProgressEvent,
  decodeRoomContextEvent,
  decodeRoomNotificationsEvent,
  decodeRoomsEvent,
  decodeRoomStreamEvent,
  decodeTaskLiveEvent,
  decodeWorkspaceMigrationEvent,
  parseSse,
} from "./sse.ts";

function streamFromChunks(chunks: string[]): ReadableStream<Uint8Array> {
  const encoder = new TextEncoder();
  return new ReadableStream<Uint8Array>({
    start(controller) {
      for (const chunk of chunks) {
        controller.enqueue(encoder.encode(chunk));
      }
      controller.close();
    },
  });
}

describe("SSE parser and v3 event decoder", () => {
  it("parses LF, CRLF, CR frames, ping comments, and multi-line data", async () => {
    const stream = streamFromChunks([
      ": keepalive ping\r\n",
      'event: delta\r\nid: 7\r\ndata: {"turn":1,',
      '"seq":2}\r\n\r\nevent: message\ndata: first line\ndata: second line\n\n',
    ]);

    const messages = [];
    for await (const msg of parseSse(stream)) {
      messages.push(msg);
    }

    expect(messages).toEqual([
      { event: "delta", id: "7", data: '{"turn":1,"seq":2}' },
      { event: "message", id: "7", data: "first line\nsecond line" },
    ]);
  });

  it("decodes v3 live stream events cleanly and ignores invalid JSON", () => {
    const delta = decodeRoomStreamEvent("delta", JSON.stringify({ turn: 4, seq: 12, text: "Hello" }));
    expect(delta).toEqual({ kind: "delta", payload: { turn: 4, seq: 12, text: "Hello" } });

    const plan = decodeRoomStreamEvent(
      "plan",
      JSON.stringify({ turn: 4, seq: 13, items: [{ id: "1", title: "Verify", status: "in_progress" }] }),
    );
    expect(plan?.kind).toBe("plan");

    const sub = decodeRoomStreamEvent(
      "subagent",
      JSON.stringify({ turn: 4, seq: 14, subagents: [{ id: "a1", role: "Auditor", status: "running" }] }),
    );
    expect(sub?.kind).toBe("subagent");

    expect(decodeRoomStreamEvent("delta", "{invalid")).toBeUndefined();
    expect(decodeRoomStreamEvent("unknown", "{}")).toBeUndefined();
  });

  it("decodes v5 typing events carrying server thinkingSteps and rejects malformed frames", () => {
    const typing = decodeRoomStreamEvent(
      "typing",
      JSON.stringify({
        turn: 9,
        seq: 3,
        agentId: "main",
        agentName: "Maya",
        state: "thinking",
        startedAt: "2026-12-24T12:00:00Z",
        thinkingSteps: [
          { id: "s1", label: "Reviewed launch brief", state: "done" },
          { id: "s2", label: "Comparing options", state: "doing" },
        ],
      }),
    );
    expect(typing).toEqual({
      kind: "typing",
      payload: {
        turn: 9,
        seq: 3,
        agentId: "main",
        agentName: "Maya",
        state: "thinking",
        startedAt: "2026-12-24T12:00:00Z",
        thinkingSteps: [
          { id: "s1", label: "Reviewed launch brief", state: "done" },
          { id: "s2", label: "Comparing options", state: "doing" },
        ],
      },
    });
    expect(decodeRoomStreamEvent("typing", JSON.stringify({ turn: 9 }))).toBeUndefined();
    expect(decodeRoomStreamEvent("typing", "{bad")).toBeUndefined();
  });

  it("decodes room_notifications SSE payloads for badge and image icons and rejects invalid frames", () => {
    const badgeEvt = decodeRoomNotificationsEvent(
      JSON.stringify({
        room: 2,
        notifications: {
          mode: "important",
          priority: "time_sensitive",
          sound: "chime",
          preview: "room_only",
          customTitle: "Production Ops",
          icon: { kind: "badge", glyph: "🔥", color: "#E0501E" },
        },
        effectiveMode: "important",
        updatedAt: "2026-12-03T11:30:00.000Z",
      }),
    );
    expect(badgeEvt?.room).toBe(2);
    expect(badgeEvt?.notifications.icon).toEqual({ kind: "badge", glyph: "🔥", color: "#E0501E" });

    const imageEvt = decodeRoomNotificationsEvent(
      JSON.stringify({
        room: 5,
        notifications: {
          mode: "muted",
          mutedUntil: 1800003600,
          priority: "passive",
          sound: "silent",
          preview: "hidden",
          icon: { kind: "image", path: "avatars/ops.png" },
        },
        effectiveMode: "muted",
        updatedAt: "2026-12-03T11:35:00.000Z",
      }),
    );
    expect(imageEvt?.notifications.icon).toEqual({ kind: "image", path: "avatars/ops.png" });

    expect(decodeRoomNotificationsEvent("{bad")).toBeUndefined();
    expect(decodeRoomNotificationsEvent(JSON.stringify({ room: "2" }))).toBeUndefined();
    expect(decodeRoomNotificationsEvent(JSON.stringify({ room: 2, notifications: {} }))).toBeUndefined();
  });

  it("decodes room_context SSE updates and null resets and rejects malformed frames", () => {
    const update = decodeRoomContextEvent(
      JSON.stringify({
        room: 3,
        context: {
          usedTokens: 48_200,
          maxTokens: 200_000,
          percent: 24,
          inputTokens: 2_000,
          cacheReadTokens: 44_000,
          cacheWriteTokens: 2_200,
          model: "claude-sonnet-4-6",
          estimated: false,
          compactedAt: "2026-12-03T11:20:00.000Z",
          updatedAt: "2026-12-03T11:30:00.000Z",
        },
      }),
    );
    expect(update?.room).toBe(3);
    expect(update?.context?.usedTokens).toBe(48_200);
    expect(update?.context?.percent).toBe(24);

    const cleared = decodeRoomContextEvent(JSON.stringify({ room: 3, context: null }));
    expect(cleared).toEqual({ room: 3, context: null });

    expect(decodeRoomContextEvent("{bad")).toBeUndefined();
    expect(decodeRoomContextEvent(JSON.stringify({ room: "3", context: null }))).toBeUndefined();
    expect(decodeRoomContextEvent(JSON.stringify({ room: 3, context: { usedTokens: "bad" } }))).toBeUndefined();
  });

  it("decodes task_live SSE payloads with doing/idle/planStep and rejects invalid frames", () => {
    const started = decodeTaskLiveEvent(
      JSON.stringify({
        taskId: 42,
        status: "working",
        state: "running",
        doing: "Running cargo test",
        planStep: "Verify backend",
        updatedAt: "2026-12-05T04:10:00.000Z",
      }),
    );
    expect(started).toEqual({
      taskId: 42,
      status: "working",
      state: "running",
      doing: "Running cargo test",
      planStep: "Verify backend",
      updatedAt: "2026-12-05T04:10:00.000Z",
    });

    const idle = decodeTaskLiveEvent(
      JSON.stringify({
        taskId: 43,
        status: "todo",
        state: "todo",
        idle: { code: "no_brief", message: "Add a short brief so the assistant knows what to do." },
        updatedAt: "2026-12-05T04:11:00.000Z",
      }),
    );
    expect(idle?.idle).toEqual({
      code: "no_brief",
      message: "Add a short brief so the assistant knows what to do.",
    });

    expect(decodeTaskLiveEvent("{bad")).toBeUndefined();
    expect(decodeTaskLiveEvent(JSON.stringify({ taskId: "42", status: "working", state: "running", updatedAt: "x" }))).toBeUndefined();
    expect(
      decodeTaskLiveEvent(JSON.stringify({ taskId: 42, status: "todo", state: "todo", idle: { code: 123 }, updatedAt: "x" })),
    ).toBeUndefined();
  });

  it("decodes plugin_event SSE payloads and rejects malformed frames", () => {
    const evt = decodePluginLiveEvent(
      JSON.stringify({
        pluginId: "demo",
        topic: "demo.updated",
        payload: { count: 2 },
        emittedAt: "2026-12-06T10:00:00.000Z",
      }),
    );
    expect(evt).toEqual({
      pluginId: "demo",
      topic: "demo.updated",
      payload: { count: 2 },
      emittedAt: "2026-12-06T10:00:00.000Z",
    });

    expect(decodePluginLiveEvent("{bad")).toBeUndefined();
    expect(decodePluginLiveEvent(JSON.stringify({ pluginId: "demo", topic: "t", emittedAt: "now" }))).toBeUndefined();
    expect(decodePluginLiveEvent(JSON.stringify({ pluginId: 123, topic: "t", payload: null, emittedAt: "now" }))).toBeUndefined();
  });
});

describe("queue event", () => {
  it("decodes the room's queued messages, whole", () => {
    expect(
      decodeRoomStreamEvent(
        "queue",
        JSON.stringify({ queued: [{ id: 3, text: "Also…", fullText: "Also Friday", at: "2026-12-10T08:00:00Z" }] }),
      ),
    ).toEqual({
      kind: "queue",
      payload: { queued: [{ id: 3, text: "Also…", fullText: "Also Friday", at: "2026-12-10T08:00:00Z" }] },
    });
    expect(decodeRoomStreamEvent("queue", JSON.stringify({ queued: [] }))).toEqual({ kind: "queue", payload: { queued: [] } });
    expect(decodeRoomStreamEvent("queue", JSON.stringify({ nope: 1 }))).toBeUndefined();
  });
});

describe("goals event", () => {
  it("decodes valid goals SSE frames and rejects malformed payloads", () => {
    expect(decodeGoalsEvent(JSON.stringify({ goalId: 3, change: "snoozed" }))).toEqual({ goalId: 3, change: "snoozed" });
    expect(decodeGoalsEvent(JSON.stringify({ change: "set" }))).toEqual({ change: "set" });
    expect(decodeGoalsEvent("{bad")).toBeUndefined();
    expect(decodeGoalsEvent(JSON.stringify({ goalId: "3", change: "set" }))).toBeUndefined();
    expect(decodeGoalsEvent(JSON.stringify({ goalId: 3 }))).toBeUndefined();
  });
});

describe("Wave 4 migration and provisioning events", () => {
  it("decodes valid migration SSE frames and rejects malformed payloads", () => {
    const valid = decodeWorkspaceMigrationEvent(
      JSON.stringify({
        id: "mig_1",
        seq: 2,
        phase: "transferring",
        bytesTransferred: 1024,
        totalBytes: 2048,
        message: "Streaming bundle",
        timestamp: "2026-12-20T12:00:00Z",
      }),
    );
    expect(valid).toMatchObject({ id: "mig_1", seq: 2, phase: "transferring", bytesTransferred: 1024, totalBytes: 2048 });
    expect(decodeWorkspaceMigrationEvent("{bad")).toBeUndefined();
    expect(decodeWorkspaceMigrationEvent(JSON.stringify({ id: "mig_1", seq: "2" }))).toBeUndefined();
  });

  it("decodes valid provision SSE frames and rejects malformed payloads", () => {
    const valid = decodeProvisionProgressEvent(
      JSON.stringify({
        runId: "prov_1",
        sequence: 0,
        stage: "validating",
        elapsedMs: 120,
        event: { kind: "entered" },
        timestamp: "2026-12-20T12:00:00Z",
      }),
    );
    expect(valid).toMatchObject({ runId: "prov_1", sequence: 0, stage: "validating", event: { kind: "entered" } });
    expect(decodeProvisionProgressEvent("{bad")).toBeUndefined();
    expect(decodeProvisionProgressEvent(JSON.stringify({ runId: "prov_1", sequence: 0, stage: "validating" }))).toBeUndefined();
  });

  it("decodes valid rooms SSE frames and rejects malformed payloads", () => {
    const valid = decodeRoomsEvent(
      JSON.stringify({
        room: 14,
        kind: "deleted",
        name: "release-notes",
        archived: false,
        at: "2026-12-21T20:00:00.000Z",
      }),
    );
    expect(valid).toEqual({
      room: 14,
      kind: "deleted",
      name: "release-notes",
      archived: false,
      at: "2026-12-21T20:00:00.000Z",
    });
    expect(decodeRoomsEvent("{bad")).toBeUndefined();
    expect(decodeRoomsEvent(JSON.stringify({ room: "14", kind: "deleted", name: "x", at: "now" }))).toBeUndefined();
    expect(decodeRoomsEvent(JSON.stringify({ room: 14, kind: "deleted", name: "x", archived: "no", at: "now" }))).toBeUndefined();
  });
});
