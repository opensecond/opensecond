// Wire constants and pure normalization helpers matching the server API contract.
// Zero imports and zero environment reads so Node config scripts can load this directly.

/**
 * How the server names the person OpenSecond works for: a task's owner, a history line's or a session step's author, who
 * controls the browser.
 */
export const OWNER = "owner";

/** How the server names the assistant itself in the same places, and as a task reply's recipient. */
export const ASSISTANT = "assistant";

/** Who a task, a line, or a step is from. */
export type Author = typeof OWNER | typeof ASSISTANT;

/** The request header that tells the server which room is on screen (GET /api/state). */
export const LOOKING_HEADER = "X-OpenSecond-Looking";

/** The request header carrying the caller's Space/room scope for canonical thread and work-item routes. */
export const CALLER_SCOPE_HEADER = "x-opensecond-scope";

/** The request header carrying a lite account sign-in token on POST /api/talk. */
export const LITE_TOKEN_HEADER = "X-Ember-Lite-Token";

/** The Android notification channel the server's pushes name. */
export const PUSH_CHANNEL = "opensecond";

/** The app's link scheme: the links pushes and messages carry (a task, a room, a session). */
export const LINK_SCHEME = "opensecond://";

/** How the API contract's task keys start: task 12's key is this followed by 12. */
export const CONTRACT_TASK_KEY_PREFIX = "T-";

/**
 * How a task key's prefix may be spelt: letters, then digits or letters, then a dash.
 * Keeps regex metacharacters out of task-key patterns.
 */
const KEY_PREFIX = /^[A-Za-z][A-Za-z0-9]*-$/;

/** Validates and resolves a task-key prefix override; unset or blank defaults to the contract prefix. */
export function taskKeyPrefixFrom(value: string | undefined): string {
  const given = value?.trim() ?? "";
  if (given === "") return CONTRACT_TASK_KEY_PREFIX;
  if (!KEY_PREFIX.test(given)) throw new Error(`The task-key prefix "${given}" isn't letters and digits ending in a dash`);
  return given;
}

/** Formats a task key using the given prefix (defaults to `CONTRACT_TASK_KEY_PREFIX`). */
export function formatTaskKey(id: number | string, prefix = CONTRACT_TASK_KEY_PREFIX): string {
  return `${prefix}${id}`;
}

/** A task's canonical contract key from its numeric or string id. */
export function taskKey(id: number | string): string {
  return formatTaskKey(id, CONTRACT_TASK_KEY_PREFIX);
}

/** A task key regex source capturing its numeric id for the given prefix. */
export function taskKeyPattern(prefix = CONTRACT_TASK_KEY_PREFIX): string {
  return `${prefix}(\\d+)`;
}

/** Trims whitespace and trailing slashes from a server base URL. */
export function normalizeBaseUrl(baseUrl: string): string {
  return baseUrl.trim().replace(/\/+$/, "");
}

/** Ensures a wire path is trimmed and begins with a single leading slash when non-empty. */
export function normalizeWirePath(path: string): string {
  const trimmed = path.trim();
  if (trimmed === "") return "/";
  return trimmed.startsWith("/") ? trimmed : `/${trimmed}`;
}

/** The environments page's group (GET /api/environments) that holds the external threads' apps. */
export const EXTERNAL_THREADS_GROUP = "t3";

/** Where an external thread's latest activity is read (GET, read-only). */
export const EXTERNAL_THREAD_ACTIVITY_PATH = "/api/t3/activity";

/** The last part of the route that moves a session to another task (POST /api/runner/sessions/<id>/<this>). */
export const SESSION_TASK_ROUTE = "task";

/** How one task's path starts, its id after it (`/api/tasks/<id>`). */
export const TASK_PATH = "/api/tasks/";

/** Query version (`v=2`) for the sequenced v2 room live stream. */
export const LIVE_STREAM_V2 = 2;
/** Query version (`v=3`) for the sequenced v3 room live stream (plan, grouped activity, subagents). */
export const LIVE_STREAM_V3 = 3;
/** Query version (`v=4`): v3 plus every other Agent's live turn in the room, each on its own lane. */
export const LIVE_STREAM_V4 = 4;
/** Delivery query value (`?delivery=buffered`) for server-buffered typing heartbeats on live streams. */
export const LIVE_DELIVERY_BUFFERED = "buffered";
/** Delivery query value (`?delivery=streaming`) for incremental live token streaming (`delta`/`think`). */
export const LIVE_DELIVERY_STREAMING = "streaming";

export const HISTORY_PAGE_SIZE = 60;
export const REPLY_QUOTE_MAX = 1000;
export const MAX_REPLY_QUOTES = 8;
export const QUOTE_COMMENT_MAX = 4000;
export const COMPOSER_TEXT_MAX = 10_000;

export const SSE_EVENTS = {
  SNAPSHOT: "snapshot",
  DELTA: "delta",
  THINK: "think",
  STEP: "step",
  PLAN: "plan",
  SUBAGENT: "subagent",
  TYPING: "typing",
  CHAT_MESSAGE: "chat_message",
  TURN_END: "turn_end",
  QUEUE: "queue",
  APPROVALS: "approvals",
  ROOMS: "rooms",
  ROOM_CONTEXT: "room_context",
  ROOM_NOTIFICATIONS: "room_notifications",
  TASK_LIVE: "task_live",
  ONBOARDING_CHANGED: "onboarding_changed",
  PLUGIN_EVENT: "plugin_event",
  GOALS: "goals",
  PROVISION: "provision",
  ZSTD: "zstd",
} as const;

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

/** Parses a strictly positive integer monotonic `seq` from SSE `id:` or JSON payload `seq`. */
export function parseSseSeq(idHeader?: string | null, bodySeq?: unknown): number | null {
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
export function extractRoomId(value: Record<string, unknown>, fallback?: number): number | null {
  if (typeof value.roomId === "number" && Number.isFinite(value.roomId)) return value.roomId;
  if (typeof value.room === "number" && Number.isFinite(value.room)) return value.room;
  if (fallback !== undefined && Number.isFinite(fallback)) return fallback;
  return null;
}

export const WORKSPACE_MIGRATION_SSE_EVENT = "migration";
export const WORKSPACE_TRANSFER_KEY_HEADER = "x-workspace-transfer-key";
export const WORKSPACE_RESTORE_MACHINE_KEY_HEADER = "x-workspace-restore-machine-key";
export const WORKSPACE_FINGERPRINT_HEADER = "x-workspace-fingerprint";
export const PROVIDER_API_TOKEN_HEADER = "x-provider-api-token";

export const CONNECTION_SSE_EVENTS = {
  CHANGED: "connection.changed",
  REMOVED: "connection.removed",
  FLOW: "connection.flow",
  AUTH_EXPIRED: "connection.auth_expired",
  RECOVERED: "connection.recovered",
  ROUTING_CHANGED: "connection.routing_changed",
} as const;

/** What kind of step a turn's live step is (`Live.steps[].kind`). An open set: a newer word reads as a tool call. */
export const LIVE_STEP_KIND = { thinking: "thinking", tool: "tool", subagent: "subagent", system: "system" } as const;

/** Where a turn's live step is (`Live.steps[].status`). An open set: a word the app doesn't know reads as running. */
export const LIVE_STEP_STATUS = { running: "running", done: "done", failed: "failed" } as const;

/**
 * Where a step of a task's plan is (a plan step's and the current step's `state`): not started, being worked on, done
 * (ticked), stuck on what its note says, left out. An open set: a state the app doesn't know reads as not started.
 */
export const STEP_STATE = { todo: "todo", doing: "doing", done: "done", blocked: "blocked", skipped: "skipped" } as const;

/** One of the plan step states the app knows. */
export type StepState = (typeof STEP_STATE)[keyof typeof STEP_STATE];

/**
 * How the lines a server that keeps plans writes in a task's history start when they are about its plan.
 */
export const PLAN_HISTORY_OPENINGS = [
  "Ticked: ",
  "Started: ",
  "Skipped: ",
  "Reopened: ",
  "Blocked: ",
  "Added step: ",
  "Renamed step: ",
  "Updated step: ",
  "Note on ",
  "Plan set: ",
  "Plan estimate",
  "A turn ended with no plan",
] as const;
