import { ApiError } from "@/api/errors";
import { markTimeoutAbort } from "@/api/fetch";
import type { OpenSecondHttp } from "@/api/http";
import {
  AGENT_UPDATED_EVENT,
  APPROVAL_UPDATED_EVENT,
  decodeRoomStreamEvent,
  GROUP_INFO_UPDATED_EVENT,
  LIVE_DELIVERY_STREAMING,
  MESSAGE_EVENT,
  ROOM_UPDATED_EVENT,
  SPACE_UPDATED_EVENT,
  THREAD_UPDATED_EVENT,
} from "@/api/live";
import { parseSse, unwrapCompressedSseFrame, type SseMessage } from "@/api/sse";
import {
  LIVE_STREAM_V5,
  type Agent,
  type AgentInfoResponse,
  type AgentRow,
  type Approval,
  type GroupInfoResponse,
  type GroupMemberView,
  type LiveDeliveryMode,
  type RoomPatchResponse,
  type RoomRow,
  type RoomStreamEvent,
  type SpaceView,
  type ThreadDetail,
  type ThreadSummary,
} from "@/api/types";
import type { MirrorChatMsg } from "@/mirror";
import { generateClientId } from "./outbox";
import { extractRoomId, parseSseSeq, type SyncSseEvent } from "./types";

function parseJsonObject(data: string): Record<string, unknown> | null {
  try {
    const parsed: unknown = JSON.parse(data);
    return typeof parsed === "object" && parsed !== null && !Array.isArray(parsed) ? (parsed as Record<string, unknown>) : null;
  } catch {
    return null;
  }
}

/** Decodes one typed SSE `v=5` entity frame into a normalized `SyncSseEvent`. */
export function decodeSyncEntityFrame(message: SseMessage, fallbackRoomId?: number): SyncSseEvent | undefined {
  const payload = parseJsonObject(message.data);
  if (!payload) return undefined;
  const seq = parseSseSeq(message.id, payload.seq);

  switch (message.event) {
    case MESSAGE_EVENT: {
      const rawMessage = payload.message;
      if (typeof rawMessage !== "object" || rawMessage === null) return undefined;
      const msg = rawMessage as MirrorChatMsg;
      const roomId = extractRoomId(
        payload,
        fallbackRoomId ?? (typeof (rawMessage as { room?: unknown }).room === "number" ? (rawMessage as { room: number }).room : undefined),
      );
      if (roomId === null) return undefined;
      const clientId = typeof payload.clientId === "string" ? payload.clientId : typeof msg.clientId === "string" ? msg.clientId : null;
      const isGuestAuthored =
        typeof payload.isGuestAuthored === "boolean"
          ? payload.isGuestAuthored
          : typeof msg.isGuestAuthored === "boolean"
            ? msg.isGuestAuthored
            : undefined;
      return {
        kind: "chat_message",
        seq,
        roomId,
        turn: typeof payload.turn === "number" ? payload.turn : null,
        agentId: typeof payload.agentId === "string" ? payload.agentId : null,
        clientId,
        message: {
          ...msg,
          ...(clientId !== null ? { clientId } : {}),
          ...(isGuestAuthored !== undefined ? { isGuestAuthored } : {}),
        },
      };
    }

    case AGENT_UPDATED_EVENT: {
      const agentObj =
        typeof payload.agent === "object" && payload.agent !== null ? (payload.agent as Agent | AgentInfoResponse | AgentRow) : undefined;
      const agentId = typeof payload.agentId === "string" ? payload.agentId : typeof agentObj?.id === "string" ? agentObj.id : null;
      if (!agentId) return undefined;
      return {
        kind: "agent_updated",
        seq,
        agentId,
        deleted: payload.deleted === true,
        agent: agentObj,
      };
    }

    case ROOM_UPDATED_EVENT: {
      const roomObj = typeof payload.room === "object" && payload.room !== null ? (payload.room as RoomRow | RoomPatchResponse) : undefined;
      const roomId = extractRoomId(payload, typeof roomObj?.id === "number" ? roomObj.id : fallbackRoomId);
      if (roomId === null) return undefined;
      return {
        kind: "room_updated",
        seq,
        roomId,
        deleted: payload.deleted === true,
        room: roomObj,
      };
    }

    case GROUP_INFO_UPDATED_EVENT: {
      const groupInfo =
        typeof payload.groupInfo === "object" && payload.groupInfo !== null ? (payload.groupInfo as GroupInfoResponse) : undefined;
      const roomId = extractRoomId(payload, groupInfo?.room ?? fallbackRoomId);
      if (roomId === null) return undefined;
      return {
        kind: "group_info_updated",
        seq,
        roomId,
        groupInfo,
        members: Array.isArray(payload.members) ? (payload.members as GroupMemberView[]) : undefined,
        member: typeof payload.member === "object" && payload.member !== null ? (payload.member as GroupMemberView) : undefined,
        removedAgentId: typeof payload.removedAgentId === "string" ? payload.removedAgentId : undefined,
      };
    }

    case THREAD_UPDATED_EVENT: {
      const threadObj =
        typeof payload.thread === "object" && payload.thread !== null ? (payload.thread as ThreadSummary | ThreadDetail) : undefined;
      const threadId =
        typeof payload.threadId === "number"
          ? payload.threadId
          : typeof payload.id === "number"
            ? payload.id
            : typeof threadObj?.id === "number"
              ? threadObj.id
              : null;
      if (threadId === null) return undefined;
      return {
        kind: "thread_updated",
        seq,
        threadId,
        deleted: payload.deleted === true,
        thread: threadObj,
      };
    }

    case APPROVAL_UPDATED_EVENT: {
      const approvalObj = typeof payload.approval === "object" && payload.approval !== null ? (payload.approval as Approval) : undefined;
      const approvalId =
        typeof payload.approvalId === "number"
          ? payload.approvalId
          : typeof payload.id === "number"
            ? payload.id
            : typeof approvalObj?.id === "number"
              ? approvalObj.id
              : null;
      if (approvalId === null) return undefined;
      return {
        kind: "approval_updated",
        seq,
        approvalId,
        deleted: payload.deleted === true,
        approval: approvalObj,
      };
    }

    case SPACE_UPDATED_EVENT: {
      const spaceObj = typeof payload.space === "object" && payload.space !== null ? (payload.space as SpaceView) : undefined;
      const spaceId =
        typeof payload.spaceId === "number"
          ? payload.spaceId
          : typeof payload.id === "number"
            ? payload.id
            : typeof spaceObj?.id === "number"
              ? spaceObj.id
              : null;
      if (spaceId === null) return undefined;
      return {
        kind: "space_updated",
        seq,
        spaceId,
        deleted: payload.deleted === true,
        space: spaceObj,
      };
    }

    default:
      return undefined;
  }
}

export interface FollowHomeLiveOptions {
  signal: AbortSignal;
  getSince: () => number;
  onEvent: (event: SyncSseEvent) => void;
  /** Optional explicit stream ID (defaults to a fresh UUID per connection). */
  streamId?: string;
  /** Optional factory producing valid ASCII stream IDs for multiplexed Home SSE. */
  createStreamId?: () => string;
  /** Returns the currently focused room id for multiplexed ephemeral live frames. */
  getFocusRoom?: () => number | null;
  /** Fired as soon as a multiplexed Home SSE connection opens with its active `streamId`. */
  onStreamReady?: (streamId: string) => void;
  /** Receives ephemeral room live events (`snapshot`, `step`, `turn_end`, `typing`, etc.) multiplexed onto Home SSE. */
  onStreamEvent?: (event: RoomStreamEvent, focusedRoomId: number | null) => void;
  /** Reply delivery mode for focused-room ephemeral frames (defaults to `"streaming"` so 1:1 direct chats stream live while group channels stay buffered client-side). */
  delivery?: LiveDeliveryMode;
  /** Optional Zstd frame decompressor enabling `?sseCompress=zstd` on `GET /api/live`. */
  decompressZstd?: (data: Uint8Array) => Uint8Array;
  onConnection?: (connected: boolean) => void;
  onUnsupported?: () => void;
  retryMs?: number;
  idleMs?: number;
}

function waitMs(ms: number, signal: AbortSignal): Promise<void> {
  return new Promise((resolve) => {
    const done = () => {
      clearTimeout(timer);
      signal.removeEventListener("abort", done);
      resolve();
    };
    const timer = setTimeout(done, ms);
    signal.addEventListener("abort", done);
  });
}

/**
 * Connects to the single multiplexed Global Home SSE stream
 * (`GET /api/live?v=5&scope=home&delivery=streaming&streamId=<uuid>&focusRoom=<opt>`).
 * Sends `Last-Event-ID` and `?since=` on reconnects, dispatches both typed entity frames and
 * focused-room ephemeral live frames (`delta`/`think`/`step`/`typing`/`turn_end`) over one
 * connection, and stops cleanly on `400`/`404`/`405` so pre-delta servers fall back to standard
 * polling without retry spam.
 */
export async function followHomeLive(http: OpenSecondHttp, options: FollowHomeLiveOptions): Promise<void> {
  const { signal } = options;
  let lastEventId = options.getSince();

  while (!signal.aborted) {
    let connected = false;
    const idle = new AbortController();
    const onParentAbort = () => idle.abort(signal.reason);
    signal.addEventListener("abort", onParentAbort);
    let timer: ReturnType<typeof setTimeout> | undefined;
    const resetIdle = () => {
      clearTimeout(timer);
      timer = setTimeout(() => markTimeoutAbort(idle, "Home live stream idle timeout"), options.idleMs ?? 45_000);
    };

    try {
      resetIdle();
      const since = Math.max(lastEventId, options.getSince());
      const streamId = options.streamId ?? options.createStreamId?.() ?? generateClientId();
      const focusRoom = options.getFocusRoom?.() ?? null;
      const headers: Record<string, string> = { Accept: "text/event-stream" };
      if (since > 0) {
        headers["Last-Event-ID"] = String(since);
      }
      const response = await http.send("/api/live", {
        query: {
          v: LIVE_STREAM_V5,
          scope: "home",
          delivery: options.delivery ?? LIVE_DELIVERY_STREAMING,
          streamId,
          ...(focusRoom !== null && focusRoom > 0 ? { focusRoom } : {}),
          ...(since > 0 ? { since } : {}),
          ...(options.decompressZstd ? { sseCompress: "zstd" } : {}),
        },
        timeoutMs: 0,
        signal: idle.signal,
        headers,
      });

      if (response.status === 400 || response.status === 404 || response.status === 405) {
        options.onUnsupported?.();
        return;
      }

      if (!response.ok || response.body === null) {
        throw new ApiError(response.status, `HTTP ${response.status}`);
      }

      connected = true;
      options.onStreamReady?.(streamId);
      options.onConnection?.(true);

      for await (const rawMsg of parseSse(response.body, { onChunk: resetIdle, signal: idle.signal })) {
        const msg = unwrapCompressedSseFrame(rawMsg, options.decompressZstd);
        if (!msg) continue;
        const parsedSeq = parseSseSeq(msg.id);
        if (parsedSeq !== null && parsedSeq > lastEventId) {
          lastEventId = parsedSeq;
        }
        const event = decodeSyncEntityFrame(msg);
        if (event) {
          if (event.seq !== null && event.seq > lastEventId) {
            lastEventId = event.seq;
          }
          options.onEvent(event);
          continue;
        }
        if (options.onStreamEvent) {
          const streamEvent = decodeRoomStreamEvent(http, msg.event, msg.data);
          if (streamEvent !== undefined && streamEvent.kind !== "chat_message") {
            options.onStreamEvent(streamEvent, options.getFocusRoom?.() ?? null);
          }
        }
      }
    } catch {
      // Transient drop or unreachable: retry unless parent aborted.
    } finally {
      clearTimeout(timer);
      signal.removeEventListener("abort", onParentAbort);
      idle.abort();
    }

    if (connected) {
      options.onConnection?.(false);
    }
    if (signal.aborted) return;
    await waitMs(options.retryMs ?? 2_000, signal);
  }
}
