import { agentEvent } from "./agentSteps";
import { ApiError, reasonOf } from "./errors";
import { markTimeoutAbort, type Query } from "./fetch";
import type { OpenSecondHttp } from "./http";
import { parseSse, type SseMessage } from "./sse";
import {
  LIVE_STREAM_V5,
  type Agent,
  type AgentInfoResponse,
  type AgentRow,
  type Approval,
  type ApprovalsEvent,
  type GroupInfoResponse,
  type GroupMemberView,
  type Live,
  type LiveDelta,
  type LiveFocusReply,
  type LiveFocusRequest,
  type LiveMessageEvent,
  type LivePlanEvent,
  type LiveQueueEvent,
  type LiveSnapshot,
  type LiveStepEvent,
  type LiveSubagentEvent,
  type LiveThink,
  type LiveTurnEnd,
  type LiveTypingEvent,
  type RoomContextEvent,
  type RoomContextUsage,
  type RoomNotificationsEvent,
  type RoomPatchResponse,
  type RoomRow,
  type RoomsEvent,
  type RoomStreamEvent,
  type SessionLiveEvent,
  type SpaceView,
  type TaskLiveEvent,
  type ThreadDetail,
  type ThreadSummary,
} from "./types";

export interface StreamOptions {
  signal: AbortSignal;
  /** No bytes for this long (the server pings every 15 s): the connection is dead, open a new one. */
  idleMs?: number;
  /** Optional `Last-Event-ID` header sent on reconnect so buffered streams resume cleanly. */
  lastEventId?: string | number | null;
}

/** One connection to a server-sent event stream, its messages until it ends or goes quiet. */
async function* openStream(http: OpenSecondHttp, path: string, query: Query, options: StreamOptions): AsyncGenerator<SseMessage> {
  const idle = new AbortController();
  const abort = () => idle.abort(options.signal.reason);
  options.signal.addEventListener("abort", abort);
  let timer: ReturnType<typeof setTimeout> | undefined;
  const alive = () => {
    clearTimeout(timer);
    timer = setTimeout(() => markTimeoutAbort(idle, "Live stream idle timeout"), options.idleMs ?? 45_000);
  };
  try {
    alive();
    const headers: Record<string, string> = { Accept: "text/event-stream" };
    if (options.lastEventId !== undefined && options.lastEventId !== null && String(options.lastEventId) !== "") {
      headers["Last-Event-ID"] = String(options.lastEventId);
    }
    const response = await http.send(path, { query, timeoutMs: 0, signal: idle.signal, headers });
    if (!response.ok || response.body === null) throw new ApiError(response.status, `HTTP ${response.status}`);
    for await (const message of parseSse(response.body, { onChunk: alive, signal: idle.signal })) yield message;
  } finally {
    clearTimeout(timer);
    options.signal.removeEventListener("abort", abort);
    idle.abort();
  }
}

export interface FollowOptions {
  signal: AbortSignal;
  /** Between a dropped connection and the next. */
  retryMs?: number;
  idleMs?: number;
  /** Connected (true) or dropped (false). */
  onConnection?: (connected: boolean) => void;
}

/** Keeps a stream open until `signal` aborts, reconnecting after drops; `connect` opens one connection. */
async function follow(
  connect: (signal: AbortSignal) => AsyncIterable<SseMessage>,
  onMessage: (message: SseMessage) => void,
  options: FollowOptions,
): Promise<void> {
  const { signal } = options;
  while (!signal.aborted) {
    let connected = false;
    try {
      for await (const message of connect(signal)) {
        if (!connected) {
          connected = true;
          options.onConnection?.(true);
        }
        onMessage(message);
      }
    } catch {
      // dropped, refused or unreachable: try again shortly
    }
    if (connected) options.onConnection?.(false);
    if (signal.aborted) return;
    await sleep(options.retryMs ?? 2_000, signal);
  }
}

/** Route for updating the focused room on an active multiplexed Home SSE `v=5` stream. */
export const LIVE_FOCUS_PATH = "/api/live/focus";

export type SetLiveFocusResult =
  { ok: true; room: number | null; fullEphemeral: boolean } | { ok: false; unsupported: boolean; streamNotFound: boolean; status: number };

/**
 * Updates the focused room subscribed for ephemeral typing/step/snapshot events on an active
 * multiplexed Home SSE stream (`PUT /api/live/focus`).
 * Distinguishes transient stream-not-found `404`s from older servers that lack `/api/live/focus`.
 */
export async function setLiveFocus(http: OpenSecondHttp, request: LiveFocusRequest, signal?: AbortSignal): Promise<SetLiveFocusResult> {
  const response = await http.send(LIVE_FOCUS_PATH, {
    method: "PUT",
    json: request,
    timeoutMs: 10_000,
    signal,
  });
  const body = await http.readBody(response);
  if (response.ok) {
    const reply = (body && typeof body === "object" ? body : {}) as Partial<LiveFocusReply>;
    return {
      ok: true,
      room: reply.room ?? request.room ?? null,
      fullEphemeral: Boolean((reply as { fullEphemeral?: unknown }).fullEphemeral === true),
    };
  }
  const message = reasonOf(body) ?? "";
  if (response.status === 404 && /active live stream not found/i.test(message)) {
    return { ok: false, unsupported: false, streamNotFound: true, status: response.status };
  }
  if (response.status === 404 || response.status === 405) {
    return { ok: false, unsupported: true, streamNotFound: false, status: response.status };
  }
  return { ok: false, unsupported: false, streamNotFound: false, status: response.status };
}

/** Query version (`v=2`) for the sequenced v2 room live stream. */
export const LIVE_STREAM_V2 = 2;
/** Query version (`v=3`) for the sequenced v3 room live stream (plan, grouped activity, subagents). */
export const LIVE_STREAM_V3 = 3;
/** Query version (`v=4`): v3 plus every other Agent's live turn in the room, each on its own lane. */
export const LIVE_STREAM_V4 = 4;
/** Delivery query value (`?delivery=buffered`) for server-buffered typing heartbeats on v5 live streams. */
export const LIVE_DELIVERY_BUFFERED = "buffered";

/** SSE `event:` names for the v2/v3/v5 room live stream. */
export const SNAPSHOT_EVENT = "snapshot";
export const DELTA_EVENT = "delta";
export const THINK_EVENT = "think";
export const STEP_EVENT = "step";
export const PLAN_EVENT = "plan";
export const SUBAGENT_EVENT = "subagent";
export const TYPING_EVENT = "typing";
export const MESSAGE_EVENT = "chat_message";
export const TURN_END_EVENT = "turn_end";
export const QUEUE_EVENT = "queue";

/** The room stream's event when an approval request changes; its data is an ApprovalsEvent. */
export const APPROVALS_EVENT = "approvals";

/** The room stream's event when per-room notification preferences change; its data is a RoomNotificationsEvent. */
export const ROOM_NOTIFICATIONS_EVENT = "room_notifications";

/** The room stream's event when a room's context window usage updates or resets. */
export const ROOM_CONTEXT_EVENT = "room_context";

/** The room stream's event when a room is created, updated, archived, restored, or deleted. */
export const ROOMS_EVENT = "rooms";

/** The room stream's event when a task's live state updates (`task_live` event). */
export const TASK_LIVE_EVENT = "task_live";

/** Typed SSE `v=5` entity events shared by room streams and the global home stream. */
export const AGENT_UPDATED_EVENT = "agent_updated";
export const ROOM_UPDATED_EVENT = "room_updated";
export const GROUP_INFO_UPDATED_EVENT = "group_info_updated";
export const THREAD_UPDATED_EVENT = "thread_updated";
export const APPROVAL_UPDATED_EVENT = "approval_updated";
export const SPACE_UPDATED_EVENT = "space_updated";

export type RoomEntityStreamEvent =
  | {
      kind: "chat_message";
      seq: number | null;
      roomId: number;
      turn?: number | null;
      agentId?: string | null;
      clientId?: string | null;
      message: LiveMessageEvent["message"] & {
        clientId?: string | null;
        isGuestAuthored?: boolean | null;
        senderKind?: string | null;
        senderId?: string | null;
        authorName?: string | null;
        updatedAt?: string | null;
      };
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
      room?: RoomRow | RoomPatchResponse;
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

export interface RoomLiveOptions extends FollowOptions {
  /** An approval request changed (an `approvals` event): what shows approvals should be fetched again. */
  onApprovals?: (event: ApprovalsEvent) => void;
  /** Any room's notification preferences changed (`room_notifications` event). */
  onRoomNotifications?: (event: RoomNotificationsEvent) => void;
  /** A room's context window usage updated or reset (`room_context` event). */
  onRoomContext?: (event: RoomContextEvent) => void;
  /** A room was created, updated, archived, restored, or deleted (`rooms` event). */
  onRooms?: (event: RoomsEvent) => void;
  /** A task's live state changed (`task_live` event). */
  onTaskLive?: (event: TaskLiveEvent) => void;
  /** A typed v2 live stream event (`snapshot`, `delta`, `think`, `step`, `chat_message`, `turn_end`, `queue`). */
  onStreamEvent?: (event: RoomStreamEvent) => void;
  /** A typed SSE `v=5` entity event carrying optional monotonic `seq` for mirror patching. */
  onEntityEvent?: (event: RoomEntityStreamEvent) => void;
  /** Supplies the last applied monotonic `seq` for the `Last-Event-ID` reconnect header. */
  getLastEventId?: () => string | number | null;
}

function parseSeq(idHeader?: string | null, bodySeq?: unknown): number | null {
  if (typeof bodySeq === "number" && Number.isInteger(bodySeq) && bodySeq > 0) return bodySeq;
  if (typeof idHeader === "string" && idHeader.trim() !== "") {
    const n = Number(idHeader.trim());
    if (Number.isInteger(n) && n > 0) return n;
  }
  return null;
}

function decodeEntityEvent(message: SseMessage, fallbackRoomId: number): RoomEntityStreamEvent | undefined {
  const payload = parseJson<Record<string, unknown>>(message.data);
  if (!payload || typeof payload !== "object") return undefined;
  const seq = parseSeq(message.id, payload.seq);
  const roomIdFrom = (obj: Record<string, unknown>, fb?: number): number =>
    typeof obj.roomId === "number" ? obj.roomId : typeof obj.room === "number" ? obj.room : (fb ?? fallbackRoomId);

  switch (message.event) {
    case MESSAGE_EVENT: {
      type EntityMsg = Extract<RoomEntityStreamEvent, { kind: "chat_message" }>["message"];
      const msg = payload.message as EntityMsg | undefined;
      if (!msg || typeof msg !== "object") return undefined;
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
        roomId: roomIdFrom(payload, fallbackRoomId),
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
      const agent =
        typeof payload.agent === "object" && payload.agent !== null ? (payload.agent as Agent | AgentInfoResponse | AgentRow) : undefined;
      const agentId = typeof payload.agentId === "string" ? payload.agentId : agent?.id;
      if (!agentId) return undefined;
      return { kind: "agent_updated", seq, agentId, deleted: payload.deleted === true, agent };
    }
    case ROOM_UPDATED_EVENT: {
      const room = typeof payload.room === "object" && payload.room !== null ? (payload.room as RoomRow | RoomPatchResponse) : undefined;
      return {
        kind: "room_updated",
        seq,
        roomId: roomIdFrom(payload, room?.id ?? fallbackRoomId),
        deleted: payload.deleted === true,
        room,
      };
    }
    case GROUP_INFO_UPDATED_EVENT: {
      const groupInfo =
        typeof payload.groupInfo === "object" && payload.groupInfo !== null ? (payload.groupInfo as GroupInfoResponse) : undefined;
      return {
        kind: "group_info_updated",
        seq,
        roomId: roomIdFrom(payload, groupInfo?.room ?? fallbackRoomId),
        groupInfo,
        members: Array.isArray(payload.members) ? (payload.members as GroupMemberView[]) : undefined,
        member: typeof payload.member === "object" && payload.member !== null ? (payload.member as GroupMemberView) : undefined,
        removedAgentId: typeof payload.removedAgentId === "string" ? payload.removedAgentId : undefined,
      };
    }
    case THREAD_UPDATED_EVENT: {
      const thread =
        typeof payload.thread === "object" && payload.thread !== null ? (payload.thread as ThreadSummary | ThreadDetail) : undefined;
      const threadId = typeof payload.threadId === "number" ? payload.threadId : typeof payload.id === "number" ? payload.id : thread?.id;
      if (threadId === undefined) return undefined;
      return { kind: "thread_updated", seq, threadId, deleted: payload.deleted === true, thread };
    }
    case APPROVAL_UPDATED_EVENT: {
      const approval = typeof payload.approval === "object" && payload.approval !== null ? (payload.approval as Approval) : undefined;
      const approvalId =
        typeof payload.approvalId === "number" ? payload.approvalId : typeof payload.id === "number" ? payload.id : approval?.id;
      if (approvalId === undefined) return undefined;
      return { kind: "approval_updated", seq, approvalId, deleted: payload.deleted === true, approval };
    }
    case SPACE_UPDATED_EVENT: {
      const space = typeof payload.space === "object" && payload.space !== null ? (payload.space as SpaceView) : undefined;
      const spaceId = typeof payload.spaceId === "number" ? payload.spaceId : typeof payload.id === "number" ? payload.id : space?.id;
      if (spaceId === undefined) return undefined;
      return { kind: "space_updated", seq, spaceId, deleted: payload.deleted === true, space };
    }
    default:
      return undefined;
  }
}

function isRoomContextUsage(value: unknown): value is RoomContextUsage {
  if (typeof value !== "object" || value === null) return false;
  const candidate = value as Partial<RoomContextUsage>;
  return (
    typeof candidate.usedTokens === "number" &&
    Number.isFinite(candidate.usedTokens) &&
    typeof candidate.maxTokens === "number" &&
    Number.isFinite(candidate.maxTokens) &&
    typeof candidate.percent === "number" &&
    Number.isFinite(candidate.percent) &&
    typeof candidate.estimated === "boolean" &&
    typeof candidate.updatedAt === "string"
  );
}

/** Decodes one named v2 SSE event payload into a typed [`RoomStreamEvent`]. */
export function decodeRoomStreamEvent(http: OpenSecondHttp, event: string, data: string): RoomStreamEvent | undefined {
  switch (event) {
    case SNAPSHOT_EVENT: {
      const payload = parseJson<LiveSnapshot>(data);
      return payload && typeof payload === "object" && "seq" in payload ? { kind: "snapshot", payload } : undefined;
    }
    case DELTA_EVENT: {
      const payload = parseJson<LiveDelta>(data);
      return payload && typeof payload === "object" && typeof payload.turn === "number" ? { kind: "delta", payload } : undefined;
    }
    case THINK_EVENT: {
      const payload = parseJson<LiveThink>(data);
      return payload && typeof payload === "object" && typeof payload.turn === "number" ? { kind: "think", payload } : undefined;
    }
    case STEP_EVENT: {
      const payload = parseJson<LiveStepEvent>(data);
      return payload && typeof payload === "object" && typeof payload.turn === "number" ? { kind: "step", payload } : undefined;
    }
    case PLAN_EVENT: {
      const payload = parseJson<LivePlanEvent>(data);
      return payload && typeof payload === "object" && typeof payload.turn === "number" && Array.isArray(payload.items)
        ? { kind: "plan", payload }
        : undefined;
    }
    case SUBAGENT_EVENT: {
      const payload = parseJson<LiveSubagentEvent>(data);
      return payload && typeof payload === "object" && typeof payload.turn === "number" && Array.isArray(payload.subagents)
        ? { kind: "subagent", payload }
        : undefined;
    }
    case TYPING_EVENT: {
      const payload = parseJson<LiveTypingEvent>(data);
      return payload &&
        typeof payload === "object" &&
        typeof payload.turn === "number" &&
        typeof payload.agentId === "string" &&
        typeof payload.state === "string"
        ? { kind: "typing", payload }
        : undefined;
    }
    case MESSAGE_EVENT: {
      const payload = parseJson<LiveMessageEvent>(data);
      return payload && typeof payload === "object" && payload.message ? { kind: "chat_message", payload } : undefined;
    }
    case TURN_END_EVENT: {
      const payload = parseJson<LiveTurnEnd>(data);
      return payload && typeof payload === "object" && typeof payload.turn === "number" ? { kind: "turn_end", payload } : undefined;
    }
    case QUEUE_EVENT: {
      const payload = parseJson<LiveQueueEvent>(data);
      return payload && typeof payload === "object" && Array.isArray(payload.queued)
        ? { kind: "queue", payload: { queued: payload.queued } }
        : undefined;
    }
    default:
      return undefined;
  }
}

/**
 * A room's live stream while OpenSecond works (GET /api/live?v=5&delivery=buffered): handles buffered
 * `typing` heartbeats, debounced `step`/`plan`/`subagent` updates, `chat_message`, `turn_end`,
 * `queue`, legacy unnamed v1 `LiveEvent` frames, and room metadata events.
 */
export function followRoomLive(
  http: OpenSecondHttp,
  room: number,
  onLive: (live: Live | null) => void,
  options: RoomLiveOptions,
): Promise<void> {
  return follow(
    (signal) =>
      openStream(
        http,
        "/api/live",
        { room, v: LIVE_STREAM_V5, delivery: LIVE_DELIVERY_BUFFERED },
        { signal, idleMs: options.idleMs, lastEventId: options.getLastEventId?.() ?? null },
      ),
    (message) => {
      if (message.event === APPROVALS_EVENT) {
        const event = parseJson<ApprovalsEvent>(message.data);
        if (typeof event === "object" && event !== null && typeof event.id === "number") options.onApprovals?.(event);
        return;
      }
      if (message.event === ROOM_NOTIFICATIONS_EVENT) {
        const event = parseJson<RoomNotificationsEvent>(message.data);
        if (
          typeof event === "object" &&
          event !== null &&
          typeof event.room === "number" &&
          typeof event.notifications === "object" &&
          event.notifications !== null
        ) {
          options.onRoomNotifications?.(event);
        }
        return;
      }
      if (message.event === ROOM_CONTEXT_EVENT) {
        const event = parseJson<RoomContextEvent>(message.data);
        if (typeof event !== "object" || event === null || typeof event.room !== "number") return;
        if (event.context === undefined || event.context === null) {
          options.onRoomContext?.({ room: event.room, context: null });
        } else if (isRoomContextUsage(event.context)) {
          options.onRoomContext?.({ room: event.room, context: event.context });
        }
        return;
      }
      if (message.event === ROOMS_EVENT) {
        const event = parseJson<RoomsEvent>(message.data);
        if (
          typeof event === "object" &&
          event !== null &&
          typeof event.room === "number" &&
          typeof event.kind === "string" &&
          typeof event.name === "string"
        ) {
          options.onRooms?.(event);
        }
        return;
      }
      if (message.event === TASK_LIVE_EVENT) {
        const event = parseJson<TaskLiveEvent>(message.data);
        if (typeof event === "object" && event !== null && typeof event.taskId === "number" && typeof event.state === "string") {
          options.onTaskLive?.(event);
        }
        return;
      }
      if (options.onEntityEvent) {
        const entityEvent = decodeEntityEvent(message, room);
        if (entityEvent !== undefined && entityEvent.kind !== "chat_message") {
          options.onEntityEvent(entityEvent);
          return;
        }
        if (entityEvent !== undefined && entityEvent.kind === "chat_message") {
          options.onEntityEvent(entityEvent);
        }
      }
      const streamEvent = decodeRoomStreamEvent(http, message.event, message.data);
      if (streamEvent !== undefined) {
        options.onStreamEvent?.(streamEvent);
        return;
      }
      if (message.event !== "message") return;
      const live = parseJson<Live | null>(message.data);
      if (live !== undefined) onLive(live);
    },
    options,
  );
}

/**
 * A runner session's live events (GET /api/runner/sessions/<id>/live). Each reconnect asks only for the steps after the last
 * one seen, so nothing comes twice. With `agent`, only that sub-agent's own steps reach `onEvent` (agentEvent).
 */
export function followSession(
  http: OpenSecondHttp,
  id: string,
  from: { after: number; agent?: string },
  onEvent: (event: SessionLiveEvent) => void,
  options: FollowOptions,
): Promise<void> {
  let after = from.after;
  return follow(
    (signal) =>
      openStream(
        http,
        `/api/runner/sessions/${encodeURIComponent(id)}/live`,
        { after, agent: from.agent },
        { signal, idleMs: options.idleMs },
      ),
    (message) => {
      const event = parseJson<SessionLiveEvent>(message.data);
      if (event === undefined || event === null) return;
      if (event.type === "step") after = Math.max(after, event.step.seq);
      const shown = agentEvent(id, from.agent, event);
      if (shown !== null) onEvent(shown);
    },
    options,
  );
}

/** An event's data as JSON; undefined when it isn't JSON. */
function parseJson<T>(data: string): T | undefined {
  try {
    return JSON.parse(data) as T;
  } catch {
    return undefined;
  }
}

function sleep(ms: number, signal: AbortSignal): Promise<void> {
  return new Promise((resolve) => {
    const timer = setTimeout(done, ms);
    signal.addEventListener("abort", done);
    function done() {
      clearTimeout(timer);
      signal.removeEventListener("abort", done);
      resolve();
    }
  });
}
