import {
  LIVE_STREAM_V5,
  type Agent,
  type AgentInfoResponse,
  type AgentRow,
  type Approval,
  type ChatMsg,
  type GroupInfoResponse,
  type GroupMemberView,
  type LiveDeliveryMode,
  type LiveDelta,
  type LiveMessageEvent,
  type LivePlanEvent,
  type LiveQueueEvent,
  type LiveSnapshot,
  type LiveStepEvent,
  type LiveSubagentEvent,
  type LiveThink,
  type LiveTurnEnd,
  type LiveTypingEvent,
  type RoomRow,
  type RoomStreamEvent,
  type RoomUpdateResponse,
  type SpaceView,
  type ThreadDetail,
  type ThreadSummary,
} from "@opensecond/api-types";
import {
  ApiError,
  LIVE_DELIVERY_STREAMING,
  SSE_EVENTS,
  markTimeoutAbort,
  parseSse,
  unwrapCompressedSseFrame,
  type OpenSecondHttp,
  type SseMessage,
  type ZstdDecompressor,
} from "@opensecond/client-api";

/** HTTP route for the multiplexed Global Home SSE stream. */
export const HOME_LIVE_PATH = "/api/live";

/** Typed SSE `v=5` entity event names shared across room streams and the Global Home stream. */
export const AGENT_UPDATED_EVENT = "agent_updated";
export const ROOM_UPDATED_EVENT = "room_updated";
export const GROUP_INFO_UPDATED_EVENT = "group_info_updated";
export const THREAD_UPDATED_EVENT = "thread_updated";
export const APPROVAL_UPDATED_EVENT = "approval_updated";
export const SPACE_UPDATED_EVENT = "space_updated";

export const HOME_ENTITY_SSE_EVENTS = {
  CHAT_MESSAGE: SSE_EVENTS.CHAT_MESSAGE,
  AGENT_UPDATED: AGENT_UPDATED_EVENT,
  ROOM_UPDATED: ROOM_UPDATED_EVENT,
  GROUP_INFO_UPDATED: GROUP_INFO_UPDATED_EVENT,
  THREAD_UPDATED: THREAD_UPDATED_EVENT,
  APPROVAL_UPDATED: APPROVAL_UPDATED_EVENT,
  SPACE_UPDATED: SPACE_UPDATED_EVENT,
} as const;

export type HomeLiveHttp = Pick<OpenSecondHttp, "send">;

/** Forward-compatible chat message shape carried on `chat_message` Home SSE frames (structurally matches `MirrorChatMsg`). */
export type HomeLiveChatMsg = ChatMsg & {
  clientId?: string | null;
  isGuestAuthored?: boolean | null;
  senderKind?: string | null;
  senderId?: string | null;
  authorName?: string | null;
  updatedAt?: string | null;
};

/** Optional category emitted on `thread_updated` frames for work-item mutations (structurally matches `WorkItemChangeKind`). */
export type HomeLiveWorkItemChangeKind = "status" | "evidence" | "check" | "assignment" | "relation" | "build" | (string & {});

/**
 * Discriminated union of all 7 typed entity events delivered over SSE `v=5` (`scope=home`).
 * Structurally compatible with `@opensecond/client-sync`'s `SyncSseEvent` without importing it.
 */
export type HomeLiveEvent =
  | {
      kind: "chat_message";
      seq: number | null;
      roomId: number;
      turn?: number | null;
      agentId?: string | null;
      clientId?: string | null;
      message: HomeLiveChatMsg;
    }
  | {
      kind: "agent_updated";
      seq: number | null;
      agentId: string;
      deleted?: boolean;
      agent?: Agent | AgentInfoResponse | AgentRow;
    }
  | {
      kind: "room_updated";
      seq: number | null;
      roomId: number;
      deleted?: boolean;
      room?: RoomRow | RoomUpdateResponse;
    }
  | {
      kind: "group_info_updated";
      seq: number | null;
      roomId: number;
      groupInfo?: GroupInfoResponse;
      members?: GroupMemberView[];
      member?: GroupMemberView;
      removedAgentId?: string;
    }
  | {
      kind: "thread_updated";
      seq: number | null;
      threadId: number;
      deleted?: boolean;
      changeKind?: HomeLiveWorkItemChangeKind | null;
      thread?: ThreadSummary | ThreadDetail;
    }
  | {
      kind: "approval_updated";
      seq: number | null;
      approvalId: number;
      deleted?: boolean;
      approval?: Approval;
    }
  | {
      kind: "space_updated";
      seq: number | null;
      spaceId: number;
      deleted?: boolean;
      space?: SpaceView;
    };

/** Parses a strictly positive integer monotonic `seq` from SSE `id:` or JSON payload `seq`. */
export function parseHomeLiveSeq(idHeader?: string | null, bodySeq?: unknown): number | null {
  if (typeof bodySeq === "number" && Number.isInteger(bodySeq) && bodySeq > 0) {
    return bodySeq;
  }
  if (typeof idHeader === "string" && idHeader.trim() !== "") {
    const parsed = Number(idHeader.trim());
    if (Number.isInteger(parsed) && parsed > 0) {
      return parsed;
    }
  }
  return null;
}

/** Extracts a finite room ID from wire payloads using `roomId`, `room`, or `fallback`. */
export function extractHomeLiveRoomId(value: Record<string, unknown>, fallback?: number): number | null {
  if (typeof value.roomId === "number" && Number.isFinite(value.roomId)) return value.roomId;
  if (typeof value.room === "number" && Number.isFinite(value.room)) return value.room;
  if (fallback !== undefined && Number.isFinite(fallback)) return fallback;
  return null;
}

/**
 * Generates an RFC 9562 UUIDv7 stream identifier without native or Node crypto imports.
 * Uses injected `randomBytes`, else Web Crypto `globalThis.crypto.getRandomValues`, else `Math.random()`.
 */
export function generateStreamId(nowMs: number = Date.now(), randomBytes?: (size: number) => Uint8Array): string {
  const source = randomBytes
    ? randomBytes(16)
    : typeof globalThis.crypto?.getRandomValues === "function"
      ? globalThis.crypto.getRandomValues(new Uint8Array(16))
      : Uint8Array.from({ length: 16 }, () => Math.floor(Math.random() * 256));
  const bytes = new Uint8Array(16);
  bytes.set(source.subarray(0, 16));
  const ts = BigInt(Math.max(0, Math.floor(nowMs)));
  bytes[0] = Number((ts >> 40n) & 0xffn);
  bytes[1] = Number((ts >> 32n) & 0xffn);
  bytes[2] = Number((ts >> 24n) & 0xffn);
  bytes[3] = Number((ts >> 16n) & 0xffn);
  bytes[4] = Number((ts >> 8n) & 0xffn);
  bytes[5] = Number(ts & 0xffn);
  bytes[6] = ((bytes[6] ?? 0) & 0x0f) | 0x70;
  bytes[8] = ((bytes[8] ?? 0) & 0x3f) | 0x80;
  const hex = Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20, 32)}`;
}

function safeJsonParse(data: string): unknown {
  try {
    return JSON.parse(data);
  } catch {
    return undefined;
  }
}

function parseJsonObject(data: string): Record<string, unknown> | null {
  const parsed = safeJsonParse(data);
  return typeof parsed === "object" && parsed !== null && !Array.isArray(parsed) ? (parsed as Record<string, unknown>) : null;
}

/** Decodes one named SSE event from `/api/live` into a typed {@link RoomStreamEvent}. */
export function decodeRoomStreamEvent(event: string, data: string): RoomStreamEvent | undefined {
  const parsed = safeJsonParse(data);
  if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) return undefined;

  switch (event) {
    case SSE_EVENTS.SNAPSHOT: {
      const p = parsed as Partial<LiveSnapshot>;
      return typeof p.seq === "number" && "live" in p ? { kind: "snapshot", payload: p as LiveSnapshot } : undefined;
    }
    case SSE_EVENTS.DELTA: {
      const p = parsed as Partial<LiveDelta>;
      return typeof p.turn === "number" && typeof p.text === "string" ? { kind: "delta", payload: p as LiveDelta } : undefined;
    }
    case SSE_EVENTS.THINK: {
      const p = parsed as Partial<LiveThink>;
      return typeof p.turn === "number" && typeof p.text === "string" ? { kind: "think", payload: p as LiveThink } : undefined;
    }
    case SSE_EVENTS.STEP: {
      const p = parsed as Partial<LiveStepEvent>;
      return typeof p.turn === "number" ? { kind: "step", payload: p as LiveStepEvent } : undefined;
    }
    case SSE_EVENTS.PLAN: {
      const p = parsed as Partial<LivePlanEvent>;
      return typeof p.turn === "number" && Array.isArray(p.items) ? { kind: "plan", payload: p as LivePlanEvent } : undefined;
    }
    case SSE_EVENTS.SUBAGENT: {
      const p = parsed as Partial<LiveSubagentEvent>;
      return typeof p.turn === "number" && Array.isArray(p.subagents) ? { kind: "subagent", payload: p as LiveSubagentEvent } : undefined;
    }
    case SSE_EVENTS.TYPING: {
      const p = parsed as Partial<LiveTypingEvent>;
      return typeof p.turn === "number" && typeof p.agentId === "string" && typeof p.state === "string"
        ? { kind: "typing", payload: p as LiveTypingEvent }
        : undefined;
    }
    case SSE_EVENTS.CHAT_MESSAGE: {
      const p = parsed as Partial<LiveMessageEvent>;
      return p.message && typeof p.message === "object" && !Array.isArray(p.message)
        ? { kind: "chat_message", payload: p as LiveMessageEvent }
        : undefined;
    }
    case SSE_EVENTS.TURN_END: {
      const p = parsed as Partial<LiveTurnEnd>;
      return typeof p.turn === "number" ? { kind: "turn_end", payload: p as LiveTurnEnd } : undefined;
    }
    case SSE_EVENTS.QUEUE: {
      const p = parsed as Partial<LiveQueueEvent>;
      return Array.isArray(p.queued) ? { kind: "queue", payload: { queued: p.queued } } : undefined;
    }
    default:
      return undefined;
  }
}

/** Decodes one typed SSE `v=5` entity frame into a normalized {@link HomeLiveEvent}. */
export function decodeSyncEntityFrame(message: SseMessage, fallbackRoomId?: number): HomeLiveEvent | undefined {
  const payload = parseJsonObject(message.data);
  if (!payload) return undefined;
  const seq = parseHomeLiveSeq(message.id, payload.seq);

  switch (message.event) {
    case HOME_ENTITY_SSE_EVENTS.CHAT_MESSAGE: {
      const rawMessage = payload.message;
      if (typeof rawMessage !== "object" || rawMessage === null || Array.isArray(rawMessage)) return undefined;
      const msg = rawMessage as HomeLiveChatMsg;
      const roomId = extractHomeLiveRoomId(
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
      const roomObj =
        typeof payload.room === "object" && payload.room !== null ? (payload.room as RoomRow | RoomUpdateResponse) : undefined;
      const roomId = extractHomeLiveRoomId(payload, typeof roomObj?.id === "number" ? roomObj.id : fallbackRoomId);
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
      const roomId = extractHomeLiveRoomId(payload, groupInfo?.room ?? fallbackRoomId);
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
        ...(typeof payload.changeKind === "string" ? { changeKind: payload.changeKind } : {}),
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
  onEvent: (event: HomeLiveEvent) => void;
  /** Optional explicit stream ID (highest precedence). */
  streamId?: string;
  /** Optional factory producing valid ASCII stream IDs for multiplexed Home SSE. */
  createStreamId?: () => string;
  /** Optional client ID generator alias for stream ID creation when `streamId`/`createStreamId` are unset. */
  generateClientId?: () => string;
  /** Optional random-byte source used by the built-in UUIDv7 generator. */
  randomBytes?: (size: number) => Uint8Array;
  /** Returns the currently focused room id for multiplexed ephemeral live frames. */
  getFocusRoom?: () => number | null;
  /** Fired as soon as a multiplexed Home SSE connection opens with its active `streamId`. */
  onStreamReady?: (streamId: string) => void;
  /** Receives ephemeral room live events (`snapshot`, `step`, `turn_end`, `typing`, etc.) multiplexed onto Home SSE. */
  onStreamEvent?: (event: RoomStreamEvent, focusedRoomId: number | null) => void;
  /** Reply delivery mode for focused-room ephemeral frames (defaults to `"streaming"`). */
  delivery?: LiveDeliveryMode;
  /** Optional Zstd frame decompressor enabling `?sseCompress=zstd` on `GET /api/live`. */
  decompressZstd?: ZstdDecompressor;
  onConnection?: (connected: boolean) => void;
  onUnsupported?: () => void;
  retryMs?: number;
  idleMs?: number;
}

function waitMs(ms: number, signal: AbortSignal): Promise<void> {
  if (signal.aborted) return Promise.resolve();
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
export async function followHomeLive(http: HomeLiveHttp, options: FollowHomeLiveOptions): Promise<void> {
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
      const streamId =
        options.streamId ?? options.createStreamId?.() ?? options.generateClientId?.() ?? generateStreamId(Date.now(), options.randomBytes);
      const focusRoom = options.getFocusRoom?.() ?? null;
      const headers: Record<string, string> = { Accept: "text/event-stream" };
      if (since > 0) {
        headers["Last-Event-ID"] = String(since);
      }
      const response = await http.send(HOME_LIVE_PATH, {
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
        const parsedSeq = parseHomeLiveSeq(msg.id);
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
          const streamEvent = decodeRoomStreamEvent(msg.event, msg.data);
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
