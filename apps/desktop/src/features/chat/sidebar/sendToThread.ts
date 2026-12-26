import type { ChatFile } from "@/api/types.ts";

export interface ThreadSendTarget {
  /** Backing bounded thread room id (`room.id`) when one exists. */
  threadRoomId?: number | null;
  /** Parent Channel room id used only when neither a thread room, task, nor session exists. */
  parentRoomId: number;
  /** Legacy backing task id during the compatibility window. */
  taskId?: number | null;
  /** Linked runner/worker session id when available. */
  sessionId?: string | null;
  /** True when the thread has an active turn or running worker/session. */
  isWorking?: boolean;
}

export interface ThreadSendPayload {
  text: string;
  files: ChatFile[];
  sendNow?: boolean;
  clientId?: string;
}

export interface ThreadSendResult {
  transport: ThreadSendTransport;
  messageId?: number;
  queued?: boolean;
}

export type ThreadSendTransport = "thread_messages" | "steer_thread" | "talk_room" | "message_task" | "session_send" | "steer_parent";

export type ResolvedThreadSend =
  | { transport: "steer_thread"; roomId: number }
  | { transport: "talk_room"; roomId: number }
  | { transport: "message_task"; taskId: number }
  | { transport: "session_send"; sessionId: string }
  | { transport: "steer_parent"; roomId: number };

export interface ThreadSendClient {
  sendThreadMessage?(id: string | number, request: ThreadSendPayload): Promise<unknown>;
  steerThread(roomId: number, request: { text: string; files: ChatFile[] }): Promise<unknown>;
  postTalk(body: { room: number; text: string; files: ChatFile[] }): Promise<unknown>;
  messageTask(taskId: number, request: { text: string; files: ChatFile[] }): Promise<unknown>;
  sendToSession(sessionId: string, text: string, files?: ChatFile[]): Promise<unknown>;
}

/** Runs a canonical `/api/threads/*` call, falling back on older servers (404/405/501). */
export async function tryThreadRoute<T, F = T>(
  ref: string | null,
  run: ((id: string) => Promise<T>) | undefined,
  fallback: () => Promise<F>,
): Promise<T | F> {
  if (ref && run) {
    try {
      return await run(ref);
    } catch (err) {
      if (!isUnsupportedThreadRoute(err)) throw err;
    }
  }
  return fallback();
}

/** True when an error indicates an older server lacking the canonical `/api/threads/*` endpoint. */
export function isUnsupportedThreadRoute(err: unknown): boolean {
  const status = (err as { status?: number } | null)?.status;
  return status === 404 || status === 405 || status === 501;
}

/** Returns the best canonical `/api/threads/{id}` reference for a send target, or null if none exists. */
export function canonicalThreadRef(target: Pick<ThreadSendTarget, "threadRoomId" | "taskId" | "sessionId">): string | null {
  if (target.threadRoomId != null) return String(target.threadRoomId);
  if (target.taskId != null) return `task:${target.taskId}`;
  if (target.sessionId) return `session:${target.sessionId}`;
  return null;
}

/**
 * Resolves the legacy fallback transport when communicating with an older server before
 * `/api/threads/{id}/messages`.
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

/** Unified dispatcher preferring `POST /api/threads/{id}/messages` with graceful fallback for older servers. */
export async function sendToThread(
  client: ThreadSendClient,
  target: ThreadSendTarget,
  payload: ThreadSendPayload,
): Promise<ThreadSendResult> {
  const ref = canonicalThreadRef(target);
  if (ref && typeof client.sendThreadMessage === "function") {
    try {
      const reply = (await client.sendThreadMessage(ref, payload)) as { messageId?: unknown; queued?: unknown } | null | undefined;
      return {
        transport: "thread_messages",
        ...(typeof reply?.messageId === "number" ? { messageId: reply.messageId } : {}),
        ...(typeof reply?.queued === "boolean" ? { queued: reply.queued } : {}),
      };
    } catch (err) {
      if (!isUnsupportedThreadRoute(err)) throw err;
    }
  }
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
