import { createScheduledClient, type ScheduledClient } from "@opensecond/client-api/endpoints/scheduled";
import {
  adaptClientHttpToTasksHttp,
  createWorkItemsEndpoints,
  isWorkItemRefusalError,
  WORK_ITEM_ERROR_CODES,
  type WorkItemsClient,
} from "@opensecond/ext-tasks/api";
import { agentProviderEndpoints } from "./endpoints/agentProvider";
import { agentEndpoints } from "./endpoints/agents";
import { approvalEndpoints } from "./endpoints/approvals";
import { authEndpoints } from "./endpoints/auth";
import { browserEndpoints } from "./endpoints/browser";
import { chatEndpoints } from "./endpoints/chat";
import { cloudVmEndpoints } from "./endpoints/cloudVm";
import { deviceEndpoints } from "./endpoints/devices";
import { emberEndpoints } from "./endpoints/ember";
import { engineSetupEndpoints } from "./endpoints/engineSetup";
import { fileEndpoints } from "./endpoints/files";
import { focusEndpoints } from "./endpoints/focus";
import { healthDataEndpoints } from "./endpoints/healthData";
import { issueEndpoints } from "./endpoints/issues";
import { liveScreenEndpoints } from "./endpoints/liveScreen";
import { machineEndpoints } from "./endpoints/machines";
import { noteEndpoints } from "./endpoints/notes";
import { opsEndpoints } from "./endpoints/ops";
import { providerEndpoints } from "./endpoints/providers";
import { roomNotificationEndpoints } from "./endpoints/roomNotifications";
import { scopeEndpoints } from "./endpoints/scopes";
import { sessionEndpoints } from "./endpoints/sessions";
import { spaceEndpoints } from "./endpoints/spaces";
import { settingsEndpoints } from "./endpoints/settings";
import { stateEndpoints } from "./endpoints/state";
import { taskEndpoints } from "./endpoints/tasks";
import { taskViewEndpoints } from "./endpoints/taskViews";
import { themeEndpoints } from "./endpoints/theme";
import { threadEndpoints } from "./endpoints/threads";
import type { OpenSecondHttp } from "./http";

export interface ApiOptions {
  /** Synchronous peek of the account's sign-in token for Ember Lite, sent with each message; null when signed out. */
  liteToken?: () => string | null;
}

/** Every endpoint the app uses, grouped as the server's routes are. */
export function createApi(http: OpenSecondHttp, options: ApiOptions = {}) {
  return {
    http,
    auth: authEndpoints(http),
    state: stateEndpoints(http),
    chat: chatEndpoints(http, options.liteToken),
    files: fileEndpoints(http),
    tasks: taskEndpoints(http),
    issues: issueEndpoints(http),
    workItems: createWorkItemsEndpoints(adaptClientHttpToTasksHttp(http)),
    scheduled: createScheduledClient(http),
    threads: threadEndpoints(http),
    taskViews: taskViewEndpoints(http),
    settings: settingsEndpoints(http),
    sessions: sessionEndpoints(http),
    browser: browserEndpoints(http),
    devices: deviceEndpoints(http),
    healthData: healthDataEndpoints(http),
    cloudVm: cloudVmEndpoints(http),
    liveScreen: liveScreenEndpoints(http),
    machines: machineEndpoints(http),
    theme: themeEndpoints(http),
    ember: emberEndpoints(http),
    engineSetup: engineSetupEndpoints(http),
    focus: focusEndpoints(http),
    agents: agentEndpoints(http),
    agentProvider: agentProviderEndpoints(http),
    approvals: approvalEndpoints(http),
    notes: noteEndpoints(http),
    ops: opsEndpoints(http),
    roomNotifications: roomNotificationEndpoints(http),
    scopes: scopeEndpoints(http),
    providers: providerEndpoints(http),
    spaces: spaceEndpoints(http),
  };
}

export type OpenSecondApi = ReturnType<typeof createApi>;

export { agentEvent, agentStep } from "./agentSteps";
export {
  AuthSession,
  type AuthEvent,
  type KeptMachine,
  type KeptSession,
  type PairOptions,
  type PairOutcome,
  type SecureStorage,
} from "./auth";
export {
  checkServerAddress,
  createServerAddress,
  serverUrlFrom,
  slotPrefix,
  type AddressCheck,
  type ServerAddress,
  type Slot,
} from "./server";
export { createHealthCheck, healthTimeoutMs, type HealthCheck } from "./health";
export {
  CLIENT_API_VERSION,
  MIN_SERVER_API_VERSION,
  checkCompatibility,
  hasFeature,
  type Compatibility,
  type Feature,
  type ServerHandshake,
} from "./compat";
export { ApiError, StorageError, errorCodeOf, failureKindOf, type ApiErrorOptions } from "./errors";
export { SCOPES_UNSUPPORTED } from "./endpoints/scopes";
export { IMPORT_UNSUPPORTED, SPACES_CREATE_UNSUPPORTED, isMissingRoute } from "./endpoints/spaces";
export { isUnsupportedThreadRoute } from "./endpoints/threads";
export { isWorkItemRefusalError, WORK_ITEM_ERROR_CODES, type ScheduledClient, type WorkItemsClient };
export {
  CELLULAR_UPLOAD_CHUNK_BYTES,
  CHUNK_UPLOAD_THRESHOLD_BYTES,
  DEFAULT_UPLOAD_CHUNK_BYTES,
  type FileSliceSource,
  type OpenFileSliceSource,
} from "./chunkedUpload";
export { isServerPath, isTimeoutAbort, markTimeoutAbort, TimeoutAbortError, type Fetch, type UploadFile } from "./fetch";
export { OpenSecondHttp, type RequestAuth } from "./http";
export { createServerHttp, type ServerHttpOptions, type ServerPlace } from "./places";
export { createReach, firstReachable, type Reach, type RouteAnswer } from "./reach";
export {
  ASSISTANT,
  EXTERNAL_THREADS_GROUP,
  LINK_SCHEME,
  LITE_TOKEN_HEADER,
  LOOKING_HEADER,
  OWNER,
  PLAN_HISTORY_OPENINGS,
  PUSH_CHANNEL,
  SESSION_TASK_ROUTE,
  TASK_PATH,
  LIVE_STEP_KIND,
  LIVE_STEP_STATUS,
  STEP_STATE,
  TASK_KEY_PATTERN,
  CONTRACT_TASK_KEY_PREFIX,
  TASK_KEY_PREFIX,
  taskKeyPrefixFrom,
  taskKey,
  type Author,
} from "./wire";
export {
  AGENT_UPDATED_EVENT,
  APPROVAL_UPDATED_EVENT,
  APPROVALS_EVENT,
  DELTA_EVENT,
  GROUP_INFO_UPDATED_EVENT,
  LIVE_DELIVERY_BUFFERED,
  LIVE_DELIVERY_STREAMING,
  LIVE_FOCUS_PATH,
  LIVE_STREAM_V2,
  LIVE_STREAM_V3,
  LIVE_STREAM_V4,
  MESSAGE_EVENT,
  PLAN_EVENT,
  ROOM_CONTEXT_EVENT,
  ROOM_NOTIFICATIONS_EVENT,
  ROOM_UPDATED_EVENT,
  ROOMS_EVENT,
  SNAPSHOT_EVENT,
  SPACE_UPDATED_EVENT,
  STEP_EVENT,
  SUBAGENT_EVENT,
  TASK_LIVE_EVENT,
  THINK_EVENT,
  THREAD_UPDATED_EVENT,
  TURN_END_EVENT,
  TYPING_EVENT,
  decodeRoomStreamEvent,
  followRoomLive,
  followSession,
  setLiveFocus,
  type RoomEntityStreamEvent,
  type RoomLiveOptions,
  type SetLiveFocusResult,
} from "./live";
export { parseSse, unwrapCompressedSseFrame, ZSTD_SSE_EVENT, type ParseSseOptions, type SseMessage, type ZstdDecompressor } from "./sse";
export * from "./types";
