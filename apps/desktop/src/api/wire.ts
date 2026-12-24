/** Wire constants matching `crates/opensecond-api` and OpenAPI contract. */
export const OWNER = "owner";
export const ASSISTANT = "assistant";
export const LOOKING_HEADER = "X-OpenSecond-Looking";
export const LINK_SCHEME = "opensecond://";
export const LIVE_STREAM_V3 = 3;
/** `?v=4`: v3 plus every other Agent's live turn in the room, each on its own lane. */
export const LIVE_STREAM_V4 = 4;
/** `?v=5&delivery=buffered`: calm typing events with server-sanitized thinking steps. */
export const LIVE_DELIVERY_BUFFERED = "buffered";
export const HISTORY_PAGE_SIZE = 60;
export const REPLY_QUOTE_MAX = 1000;
export const MAX_REPLY_QUOTES = 8;
export const QUOTE_COMMENT_MAX = 4000;
export const COMPOSER_TEXT_MAX = 10_000;
export const CONTRACT_TASK_KEY_PREFIX = "T-";
export const TASK_PATH = "/api/tasks/";
export const SESSION_TASK_ROUTE = "task";
export const EXTERNAL_THREAD_ACTIVITY_PATH = "/api/t3/activity";
export const EXTERNAL_THREADS_GROUP = "t3";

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
} as const;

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

export const LIVE_STEP_KIND = {
  thinking: "thinking",
  tool: "tool",
  subagent: "subagent",
  system: "system",
} as const;

export const LIVE_STEP_STATUS = {
  running: "running",
  done: "done",
  failed: "failed",
} as const;

export const STEP_STATE = {
  todo: "todo",
  doing: "doing",
  done: "done",
  blocked: "blocked",
  skipped: "skipped",
} as const;

export type Author = typeof OWNER | typeof ASSISTANT;

export function taskKey(id: number | string): string {
  return `${CONTRACT_TASK_KEY_PREFIX}${id}`;
}
