import { agentEvent } from "./agentSteps";
import { ApiError } from "./errors";
import type { Query } from "./fetch";
import type { OpenSecondHttp } from "./http";
import { parseSse, type SseMessage } from "./sse";
import type {
  ApprovalsEvent,
  Live,
  LiveDelta,
  LiveMessageEvent,
  LivePlanEvent,
  LiveQueueEvent,
  LiveSnapshot,
  LiveStepEvent,
  LiveSubagentEvent,
  LiveThink,
  LiveTurnEnd,
  RoomContextEvent,
  RoomContextUsage,
  RoomNotificationsEvent,
  RoomsEvent,
  RoomStreamEvent,
  SessionLiveEvent,
  TaskLiveEvent,
} from "./types";

export interface StreamOptions {
  signal: AbortSignal;
  /** No bytes for this long (the server pings every 15 s): the connection is dead, open a new one. */
  idleMs?: number;
}

/** One connection to a server-sent event stream, its messages until it ends or goes quiet. */
async function* openStream(http: OpenSecondHttp, path: string, query: Query, options: StreamOptions): AsyncGenerator<SseMessage> {
  const idle = new AbortController();
  const abort = () => idle.abort();
  options.signal.addEventListener("abort", abort);
  let timer: ReturnType<typeof setTimeout> | undefined;
  const alive = () => {
    clearTimeout(timer);
    timer = setTimeout(abort, options.idleMs ?? 45_000);
  };
  try {
    alive();
    const response = await http.send(path, { query, timeoutMs: 0, signal: idle.signal, headers: { Accept: "text/event-stream" } });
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

/** Query version (`v=2`) for the sequenced v2 room live stream. */
export const LIVE_STREAM_V2 = 2;
/** Query version (`v=3`) for the sequenced v3 room live stream (plan, grouped activity, subagents). */
export const LIVE_STREAM_V3 = 3;
/** Query version (`v=4`): v3 plus every other Agent's live turn in the room, each on its own lane. */
export const LIVE_STREAM_V4 = 4;

/** SSE `event:` names for the v2/v3 room live stream. */
export const SNAPSHOT_EVENT = "snapshot";
export const DELTA_EVENT = "delta";
export const THINK_EVENT = "think";
export const STEP_EVENT = "step";
export const PLAN_EVENT = "plan";
export const SUBAGENT_EVENT = "subagent";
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
      const payload = parseJson<LiveSnapshot>(http, data);
      return payload && typeof payload === "object" && "seq" in payload ? { kind: "snapshot", payload } : undefined;
    }
    case DELTA_EVENT: {
      const payload = parseJson<LiveDelta>(http, data);
      return payload && typeof payload === "object" && typeof payload.turn === "number" ? { kind: "delta", payload } : undefined;
    }
    case THINK_EVENT: {
      const payload = parseJson<LiveThink>(http, data);
      return payload && typeof payload === "object" && typeof payload.turn === "number" ? { kind: "think", payload } : undefined;
    }
    case STEP_EVENT: {
      const payload = parseJson<LiveStepEvent>(http, data);
      return payload && typeof payload === "object" && typeof payload.turn === "number" ? { kind: "step", payload } : undefined;
    }
    case PLAN_EVENT: {
      const payload = parseJson<LivePlanEvent>(http, data);
      return payload && typeof payload === "object" && typeof payload.turn === "number" && Array.isArray(payload.items)
        ? { kind: "plan", payload }
        : undefined;
    }
    case SUBAGENT_EVENT: {
      const payload = parseJson<LiveSubagentEvent>(http, data);
      return payload && typeof payload === "object" && typeof payload.turn === "number" && Array.isArray(payload.subagents)
        ? { kind: "subagent", payload }
        : undefined;
    }
    case MESSAGE_EVENT: {
      const payload = parseJson<LiveMessageEvent>(http, data);
      return payload && typeof payload === "object" && payload.message ? { kind: "chat_message", payload } : undefined;
    }
    case TURN_END_EVENT: {
      const payload = parseJson<LiveTurnEnd>(http, data);
      return payload && typeof payload === "object" && typeof payload.turn === "number" ? { kind: "turn_end", payload } : undefined;
    }
    case QUEUE_EVENT: {
      const payload = parseJson<LiveQueueEvent>(http, data);
      return payload && typeof payload === "object" && Array.isArray(payload.queued)
        ? { kind: "queue", payload: { queued: payload.queued } }
        : undefined;
    }
    default:
      return undefined;
  }
}

/**
 * A room's live stream while OpenSecond works (GET /api/live?v=4): handles v2/v3 incremental events
 * (`snapshot`, `delta`, `think`, `step`, `plan`, `subagent`, `chat_message`, `turn_end`), legacy
 * unnamed v1 `LiveEvent` frames, and `approvals` updates.
 */
export function followRoomLive(
  http: OpenSecondHttp,
  room: number,
  onLive: (live: Live | null) => void,
  options: RoomLiveOptions,
): Promise<void> {
  return follow(
    (signal) => openStream(http, "/api/live", { room, v: LIVE_STREAM_V4 }, { signal, idleMs: options.idleMs }),
    (message) => {
      if (message.event === APPROVALS_EVENT) {
        const event = parseJson<ApprovalsEvent>(http, message.data);
        if (typeof event === "object" && event !== null && typeof event.id === "number") options.onApprovals?.(event);
        return;
      }
      if (message.event === ROOM_NOTIFICATIONS_EVENT) {
        const event = parseJson<RoomNotificationsEvent>(http, message.data);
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
        const event = parseJson<RoomContextEvent>(http, message.data);
        if (typeof event !== "object" || event === null || typeof event.room !== "number") return;
        if (event.context === undefined || event.context === null) {
          options.onRoomContext?.({ room: event.room, context: null });
        } else if (isRoomContextUsage(event.context)) {
          options.onRoomContext?.({ room: event.room, context: event.context });
        }
        return;
      }
      if (message.event === ROOMS_EVENT) {
        const event = parseJson<RoomsEvent>(http, message.data);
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
        const event = parseJson<TaskLiveEvent>(http, message.data);
        if (typeof event === "object" && event !== null && typeof event.taskId === "number" && typeof event.state === "string") {
          options.onTaskLive?.(event);
        }
        return;
      }
      const streamEvent = decodeRoomStreamEvent(http, message.event, message.data);
      if (streamEvent !== undefined) {
        options.onStreamEvent?.(streamEvent);
        return;
      }
      if (message.event !== "message") return;
      const live = parseJson<Live | null>(http, message.data);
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
      const event = parseJson<SessionLiveEvent>(http, message.data);
      if (event === undefined || event === null) return;
      if (event.type === "step") after = Math.max(after, event.step.seq);
      const shown = agentEvent(id, from.agent, event);
      if (shown !== null) onEvent(shown);
    },
    options,
  );
}

/** An event's data, in the app's words; undefined when it isn't JSON. */
function parseJson<T>(http: OpenSecondHttp, data: string): T | undefined {
  try {
    return http.dialect.read(JSON.parse(data)) as T;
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
