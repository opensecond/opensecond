import type { ChatFile } from "@/api/types.ts";

export interface ThreadSendTarget {
  /** Backing bounded thread room id (`room.id`) when one exists. */
  threadRoomId?: number | null;
  /** Parent Channel room id used only when neither a thread room, task, nor session exists. */
  parentRoomId: number;
  /** Legacy backing task id during the Phase 2 compatibility window. */
  taskId?: number | null;
  /** Linked runner/worker session id when available. */
  sessionId?: string | null;
  /** True when the thread has an active turn or running worker/session. */
  isWorking?: boolean;
}

export interface ThreadSendPayload {
  text: string;
  files: ChatFile[];
}

export type ThreadSendTransport = "steer_thread" | "talk_room" | "message_task" | "session_send" | "steer_parent";

export type ResolvedThreadSend =
  | { transport: "steer_thread"; roomId: number }
  | { transport: "talk_room"; roomId: number }
  | { transport: "message_task"; taskId: number }
  | { transport: "session_send"; sessionId: string }
  | { transport: "steer_parent"; roomId: number };

export interface ThreadSendClient {
  steerThread(roomId: number, request: { text: string; files: ChatFile[] }): Promise<unknown>;
  postTalk(body: { room: number; text: string; files: ChatFile[] }): Promise<unknown>;
  messageTask(taskId: number, request: { text: string; files: ChatFile[] }): Promise<unknown>;
  sendToSession(sessionId: string, text: string, files?: ChatFile[]): Promise<unknown>;
}

/**
 * Resolves the single best transport for sending a message into a Thread while keeping
 * full backward compatibility with the current server API (before `/api/threads/{id}/messages`).
 */
export function resolveThreadSendTarget(target: ThreadSendTarget): ResolvedThreadSend {
  if (target.threadRoomId != null) {
    if (target.isWorking || target.taskId != null) {
      return { transport: "steer_thread", roomId: target.threadRoomId };
    }
    return { transport: "talk_room", roomId: target.threadRoomId };
  }
  if (target.taskId != null) {
    return { transport: "message_task", taskId: target.taskId };
  }
  if (target.sessionId) {
    return { transport: "session_send", sessionId: target.sessionId };
  }
  return { transport: "steer_parent", roomId: target.parentRoomId };
}

/** Unified dispatcher replacing ad-hoc send branching across ThreadPane and NeedsYou. */
export async function sendToThread(
  client: ThreadSendClient,
  target: ThreadSendTarget,
  payload: ThreadSendPayload,
): Promise<{ transport: ThreadSendTransport }> {
  const route = resolveThreadSendTarget(target);
  switch (route.transport) {
    case "steer_thread":
      await client.steerThread(route.roomId, payload);
      break;
    case "talk_room":
      await client.postTalk({ room: route.roomId, text: payload.text, files: payload.files });
      break;
    case "message_task":
      await client.messageTask(route.taskId, payload);
      break;
    case "session_send":
      await client.sendToSession(route.sessionId, payload.text, payload.files);
      break;
    case "steer_parent":
      await client.steerThread(route.roomId, payload);
      break;
  }
  return { transport: route.transport };
}
