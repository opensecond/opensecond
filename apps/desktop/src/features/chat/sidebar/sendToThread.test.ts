import { describe, expect, it, vi } from "vitest";
import { resolveThreadSendTarget, sendToThread, type ThreadSendClient } from "./sendToThread.ts";

function makeClient() {
  const steerThread = vi.fn().mockResolvedValue({ ok: true });
  const postTalk = vi.fn().mockResolvedValue({ ok: true });
  const messageTask = vi.fn().mockResolvedValue({ ok: true });
  const sendToSession = vi.fn().mockResolvedValue({ ok: true });
  const client: ThreadSendClient = { steerThread, postTalk, messageTask, sendToSession };
  return { client, steerThread, postTalk, messageTask, sendToSession };
}

describe("resolveThreadSendTarget", () => {
  it("uses steer_thread when threadRoomId exists and thread is working or backed by a task", () => {
    expect(resolveThreadSendTarget({ threadRoomId: 40, parentRoomId: 1, taskId: 12, isWorking: false })).toEqual({
      transport: "steer_thread",
      roomId: 40,
    });
    expect(resolveThreadSendTarget({ threadRoomId: 40, parentRoomId: 1, taskId: null, isWorking: true })).toEqual({
      transport: "steer_thread",
      roomId: 40,
    });
  });

  it("uses talk_room for idle discussion thread rooms with no task", () => {
    expect(resolveThreadSendTarget({ threadRoomId: 40, parentRoomId: 1, taskId: null, isWorking: false })).toEqual({
      transport: "talk_room",
      roomId: 40,
    });
  });

  it("falls back to message_task when taskId exists without threadRoomId", () => {
    expect(resolveThreadSendTarget({ threadRoomId: null, parentRoomId: 1, taskId: 12 })).toEqual({
      transport: "message_task",
      taskId: 12,
    });
  });

  it("uses session_send for standalone unlinked sessions", () => {
    expect(resolveThreadSendTarget({ threadRoomId: null, parentRoomId: 1, sessionId: "r-abc" })).toEqual({
      transport: "session_send",
      sessionId: "r-abc",
    });
  });

  it("falls back to steer_parent when no threadRoomId, taskId, or sessionId is known", () => {
    expect(resolveThreadSendTarget({ threadRoomId: null, parentRoomId: 7 })).toEqual({
      transport: "steer_parent",
      roomId: 7,
    });
  });
});

describe("sendToThread", () => {
  const payload = { text: "Keep going", files: [] };

  it("prefers canonical POST /api/threads/{id}/messages when available", async () => {
    const base = makeClient();
    const sendThreadMessage = vi.fn().mockResolvedValue({
      ok: true,
      threadId: 40,
      messageId: 77,
      delivery: "worker",
      queued: true,
      started: false,
      status: "active",
      activity: "thinking",
    });
    const client: ThreadSendClient = { ...base.client, sendThreadMessage };
    await expect(sendToThread(client, { threadRoomId: 40, parentRoomId: 1, taskId: 12 }, { ...payload, sendNow: true })).resolves.toEqual({
      transport: "thread_messages",
      messageId: 77,
      queued: true,
    });
    expect(sendThreadMessage).toHaveBeenCalledWith("40", { ...payload, sendNow: true });
    expect(base.steerThread).not.toHaveBeenCalled();
  });

  it("routes task-only targets to POST /api/threads/task:{id}/messages without calling messageTask", async () => {
    const base = makeClient();
    const sendThreadMessage = vi.fn().mockResolvedValue({
      ok: true,
      threadId: 40,
      delivery: "worker",
      queued: false,
      started: true,
      status: "active",
      activity: "thinking",
    });
    const client: ThreadSendClient = { ...base.client, sendThreadMessage };
    await expect(sendToThread(client, { threadRoomId: null, parentRoomId: 1, taskId: 19 }, payload)).resolves.toEqual({
      transport: "thread_messages",
      queued: false,
    });
    expect(sendThreadMessage).toHaveBeenCalledWith("task:19", payload);
    expect(base.messageTask).not.toHaveBeenCalled();
  });

  it("falls back cleanly to legacy routes on 404/405/501 from older servers", async () => {
    const base = makeClient();
    const sendThreadMessage = vi.fn().mockRejectedValue({ status: 404 });
    const client: ThreadSendClient = { ...base.client, sendThreadMessage };
    await expect(sendToThread(client, { threadRoomId: 40, parentRoomId: 1, taskId: 12 }, payload)).resolves.toEqual({
      transport: "steer_thread",
    });
    expect(base.steerThread).toHaveBeenCalledWith(40, payload);
  });

  it("dispatches cleanly to the exact matching legacy client method for all 5 paths", async () => {
    const c1 = makeClient();
    await expect(sendToThread(c1.client, { threadRoomId: 40, parentRoomId: 1, taskId: 12 }, payload)).resolves.toEqual({
      transport: "steer_thread",
    });
    expect(c1.steerThread).toHaveBeenCalledWith(40, payload);

    const c2 = makeClient();
    await expect(sendToThread(c2.client, { threadRoomId: 41, parentRoomId: 1 }, payload)).resolves.toEqual({
      transport: "talk_room",
    });
    expect(c2.postTalk).toHaveBeenCalledWith({ room: 41, text: "Keep going", files: [] });

    const c3 = makeClient();
    await expect(sendToThread(c3.client, { threadRoomId: null, parentRoomId: 1, taskId: 19 }, payload)).resolves.toEqual({
      transport: "message_task",
    });
    expect(c3.messageTask).toHaveBeenCalledWith(19, payload);

    const c4 = makeClient();
    await expect(sendToThread(c4.client, { threadRoomId: null, parentRoomId: 1, sessionId: "r-9" }, payload)).resolves.toEqual({
      transport: "session_send",
    });
    expect(c4.sendToSession).toHaveBeenCalledWith("r-9", "Keep going", []);

    const c5 = makeClient();
    await expect(sendToThread(c5.client, { threadRoomId: null, parentRoomId: 3 }, payload)).resolves.toEqual({
      transport: "steer_parent",
    });
    expect(c5.steerThread).toHaveBeenCalledWith(3, payload);
  });
});
