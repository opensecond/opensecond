import type {
  ConnectionEvent,
  ConnectionEventKind,
  GoalsEvent,
  LiveDelta,
  LiveMessageEvent,
  LivePlanEvent,
  LiveQueueEvent,
  LiveSnapshot,
  LiveStepEvent,
  LiveSubagentEvent,
  LiveThink,
  LiveTurnEnd,
  LiveTypingEvent,
  OnboardingChangedEvent,
  PluginLiveEvent,
  ProvisionProgressEvent,
  RoomContextEvent,
  RoomContextUsage,
  RoomNotificationsEvent,
  RoomsEvent,
  RoomStreamEvent,
  TaskIdle,
  TaskLiveEvent,
  WorkspaceMigrationEvent,
} from "./types.ts";
import { CONNECTION_SSE_EVENTS, SSE_EVENTS } from "./wire.ts";

export interface SseMessage {
  event: string;
  data: string;
  id?: string;
}

export interface ParseSseOptions {
  onChunk?: () => void;
  signal?: AbortSignal;
}

/** Parses a `text/event-stream` response body following WHATWG SSE line rules (LF, CRLF, CR, comments, multi-line data). */
export async function* parseSse(body: ReadableStream<Uint8Array>, options: ParseSseOptions = {}): AsyncGenerator<SseMessage> {
  const reader = body.getReader();
  const stop = () => {
    void reader.cancel().catch(() => undefined);
  };
  if (options.signal?.aborted) stop();
  options.signal?.addEventListener("abort", stop);

  const decoder = new TextDecoder();
  let buffer = "";
  let event = "";
  let data: string[] = [];
  let id: string | undefined;

  try {
    for (;;) {
      const { done, value } = await reader.read();
      if (!done) options.onChunk?.();
      buffer += done ? decoder.decode() : decoder.decode(value, { stream: true });

      for (;;) {
        const end = buffer.search(/\r\n|\r|\n/);
        if (end < 0 || (end === buffer.length - 1 && buffer[end] === "\r" && !done)) break;
        const line = buffer.slice(0, end);
        buffer = buffer.slice(end + (buffer.startsWith("\r\n", end) ? 2 : 1));

        if (line === "") {
          if (data.length > 0) {
            yield {
              event: event || "message",
              data: data.join("\n"),
              ...(id === undefined ? {} : { id }),
            };
          }
          event = "";
          data = [];
          continue;
        }
        if (line.startsWith(":")) continue;

        const colon = line.indexOf(":");
        const field = colon < 0 ? line : line.slice(0, colon);
        const raw = colon < 0 ? "" : line.slice(colon + 1);
        const val = raw.startsWith(" ") ? raw.slice(1) : raw;

        if (field === "data") data.push(val);
        else if (field === "event") event = val;
        else if (field === "id") id = val;
      }

      if (done) return;
    }
  } finally {
    options.signal?.removeEventListener("abort", stop);
    reader.releaseLock();
  }
}

function safeJsonParse(raw: string): unknown {
  try {
    return JSON.parse(raw);
  } catch {
    return undefined;
  }
}

/** Decodes one named SSE event from `/api/live?v=3` into a typed `RoomStreamEvent`. */
export function decodeRoomStreamEvent(event: string, data: string): RoomStreamEvent | undefined {
  const parsed = safeJsonParse(data);
  if (!parsed || typeof parsed !== "object") return undefined;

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
      return p.message && typeof p.message === "object" ? { kind: "chat_message", payload: p as LiveMessageEvent } : undefined;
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

/** Decodes a `room_notifications` SSE event payload from `/api/live`. */
export function decodeRoomNotificationsEvent(data: string): RoomNotificationsEvent | undefined {
  const parsed = safeJsonParse(data);
  if (!parsed || typeof parsed !== "object") return undefined;
  const p = parsed as Partial<RoomNotificationsEvent>;
  if (
    typeof p.room !== "number" ||
    !p.notifications ||
    typeof p.notifications !== "object" ||
    typeof p.effectiveMode !== "string" ||
    typeof p.updatedAt !== "string"
  ) {
    return undefined;
  }
  return p as RoomNotificationsEvent;
}

function isValidRoomContextUsage(value: unknown): value is RoomContextUsage {
  if (!value || typeof value !== "object") return false;
  const u = value as Partial<RoomContextUsage>;
  return (
    typeof u.usedTokens === "number" &&
    Number.isFinite(u.usedTokens) &&
    typeof u.maxTokens === "number" &&
    Number.isFinite(u.maxTokens) &&
    typeof u.percent === "number" &&
    Number.isFinite(u.percent) &&
    typeof u.estimated === "boolean" &&
    typeof u.updatedAt === "string"
  );
}

/** Decodes a `room_context` SSE event payload from `/api/live`. */
export function decodeRoomContextEvent(data: string): RoomContextEvent | undefined {
  const parsed = safeJsonParse(data);
  if (!parsed || typeof parsed !== "object") return undefined;
  const p = parsed as Partial<RoomContextEvent>;
  if (typeof p.room !== "number" || !Number.isFinite(p.room)) return undefined;
  if (p.context !== undefined && p.context !== null && !isValidRoomContextUsage(p.context)) {
    return undefined;
  }
  return p as RoomContextEvent;
}

function isValidTaskIdle(value: unknown): value is TaskIdle {
  if (!value || typeof value !== "object") return false;
  const i = value as Partial<TaskIdle>;
  return typeof i.code === "string" && typeof i.message === "string";
}

/** Decodes a `task_live` SSE event payload from `/api/live`. */
export function decodeTaskLiveEvent(data: string): TaskLiveEvent | undefined {
  const parsed = safeJsonParse(data);
  if (!parsed || typeof parsed !== "object") return undefined;
  const p = parsed as Partial<TaskLiveEvent>;
  if (
    typeof p.taskId !== "number" ||
    !Number.isFinite(p.taskId) ||
    typeof p.status !== "string" ||
    typeof p.state !== "string" ||
    typeof p.updatedAt !== "string"
  ) {
    return undefined;
  }
  if (p.doing !== undefined && p.doing !== null && typeof p.doing !== "string") {
    return undefined;
  }
  if (p.idle !== undefined && p.idle !== null && !isValidTaskIdle(p.idle)) {
    return undefined;
  }
  if (p.planStep !== undefined && p.planStep !== null && typeof p.planStep !== "string") {
    return undefined;
  }
  return p as TaskLiveEvent;
}

/** Decodes a `plugin_event` SSE frame payload from `/api/live`. */
export function decodePluginLiveEvent(data: string): PluginLiveEvent | undefined {
  const parsed = safeJsonParse(data);
  if (!parsed || typeof parsed !== "object") return undefined;
  const p = parsed as Partial<PluginLiveEvent> & { timestamp?: unknown };
  const emittedAt = typeof p.emittedAt === "string" ? p.emittedAt : typeof p.timestamp === "string" ? p.timestamp : undefined;
  if (typeof p.pluginId !== "string" || typeof p.topic !== "string" || !emittedAt || !("payload" in p)) {
    return undefined;
  }
  return {
    pluginId: p.pluginId,
    topic: p.topic,
    payload: p.payload,
    emittedAt,
  };
}

/** Decodes an `onboarding_changed` SSE frame payload from `/api/live`. */
export function decodeOnboardingChangedEvent(data: string): OnboardingChangedEvent | undefined {
  const parsed = safeJsonParse(data);
  if (!parsed || typeof parsed !== "object") return undefined;
  const p = parsed as Partial<OnboardingChangedEvent>;
  if (
    typeof p.stage !== "string" ||
    typeof p.doneCount !== "number" ||
    typeof p.totalCount !== "number" ||
    typeof p.requiredDoneCount !== "number" ||
    typeof p.requiredTotalCount !== "number" ||
    typeof p.dismissed !== "boolean" ||
    typeof p.completed !== "boolean" ||
    typeof p.emittedAt !== "string"
  ) {
    return undefined;
  }
  return p as OnboardingChangedEvent;
}

/** Decodes a `goals` SSE frame payload from `/api/live`. */
export function decodeGoalsEvent(data: string): GoalsEvent | undefined {
  const parsed = safeJsonParse(data);
  if (!parsed || typeof parsed !== "object") return undefined;
  const p = parsed as Partial<GoalsEvent>;
  if (typeof p.change !== "string") return undefined;
  if (p.goalId !== undefined && p.goalId !== null && typeof p.goalId !== "number") return undefined;
  return p as GoalsEvent;
}

/** Decodes a `rooms` SSE frame payload from `/api/live`. */
export function decodeRoomsEvent(data: string): RoomsEvent | undefined {
  const parsed = safeJsonParse(data);
  if (!parsed || typeof parsed !== "object") return undefined;
  const p = parsed as Partial<RoomsEvent>;
  if (
    typeof p.room !== "number" ||
    !Number.isFinite(p.room) ||
    typeof p.kind !== "string" ||
    typeof p.name !== "string" ||
    typeof p.at !== "string"
  ) {
    return undefined;
  }
  if (p.archived !== undefined && typeof p.archived !== "boolean") return undefined;
  return p as RoomsEvent;
}

const CONNECTION_EVENT_KINDS = new Set<string>(Object.values(CONNECTION_SSE_EVENTS));

/** Decodes a named event from `GET /api/connections/events`. */
export function decodeConnectionEvent(event: string, data: string): { kind: ConnectionEventKind; event: ConnectionEvent } | undefined {
  if (!CONNECTION_EVENT_KINDS.has(event)) return undefined;
  const parsed = safeJsonParse(data);
  if (!parsed || typeof parsed !== "object") return undefined;
  const p = parsed as Partial<ConnectionEvent>;
  if (typeof p.id !== "string") return undefined;
  return { kind: event as ConnectionEventKind, event: p as ConnectionEvent };
}

/** Decodes a `migration` SSE event payload from `GET /api/workspace/migrations/{id}/events`. */
export function decodeWorkspaceMigrationEvent(data: string): WorkspaceMigrationEvent | undefined {
  const parsed = safeJsonParse(data);
  if (!parsed || typeof parsed !== "object") return undefined;
  const p = parsed as Partial<WorkspaceMigrationEvent>;
  if (
    typeof p.id !== "string" ||
    typeof p.seq !== "number" ||
    !Number.isFinite(p.seq) ||
    typeof p.phase !== "string" ||
    typeof p.bytesTransferred !== "number" ||
    !Number.isFinite(p.bytesTransferred) ||
    typeof p.message !== "string" ||
    typeof p.timestamp !== "string"
  ) {
    return undefined;
  }
  return p as WorkspaceMigrationEvent;
}

/** Decodes a `provision` SSE event payload from `GET /api/provisioning/runs/{id}/events` or `/api/live`. */
export function decodeProvisionProgressEvent(data: string): ProvisionProgressEvent | undefined {
  const parsed = safeJsonParse(data);
  if (!parsed || typeof parsed !== "object") return undefined;
  const p = parsed as Partial<ProvisionProgressEvent>;
  if (
    typeof p.runId !== "string" ||
    typeof p.sequence !== "number" ||
    !Number.isFinite(p.sequence) ||
    typeof p.stage !== "string" ||
    typeof p.elapsedMs !== "number" ||
    !Number.isFinite(p.elapsedMs) ||
    typeof p.timestamp !== "string" ||
    !p.event ||
    typeof p.event !== "object" ||
    typeof (p.event as { kind?: unknown }).kind !== "string"
  ) {
    return undefined;
  }
  return p as ProvisionProgressEvent;
}
