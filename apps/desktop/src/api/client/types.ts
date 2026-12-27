import type {
  ApprovalsEvent,
  ChatFile,
  ConnectionEvent,
  ConnectionEventKind,
  GoalsEvent,
  Live,
  LiveDeliveryMode,
  OnboardingChangedEvent,
  PluginLiveEvent,
  ProvisionProgressEvent,
  RoomContextEvent,
  RoomNotificationsEvent,
  RoomsEvent,
  RoomStreamEvent,
  TaskLiveEvent,
  WorkspaceMigrationEvent,
} from "../types.ts";
import type { AuthHandler } from "../sessionKeeper.ts";
import type { ApiTransport } from "./transport.ts";

export interface ApiClientConfig {
  baseUrl: string;
  accessToken?: string | null;
  fetchImpl?: typeof fetch;
  /** The session to send and renew; without one, `accessToken` is sent as it is and a 401 is the caller's. */
  auth?: AuthHandler | null;
}

export interface FollowRoomLiveOptions {
  room: number;
  signal: AbortSignal;
  /** Reply delivery mode (`"streaming"` for 1:1 direct chats, `"buffered"` for group channels). Defaults to `"buffered"`. */
  delivery?: LiveDeliveryMode;
  idleMs?: number;
  /** The first wait before reconnecting; it doubles with each failure in a row, up to `maxRetryMs`. */
  retryMs?: number;
  maxRetryMs?: number;
  onConnection?: (connected: boolean) => void;
  onStreamEvent?: (event: RoomStreamEvent) => void;
  onLegacyLive?: (live: Live | null) => void;
  onApprovals?: (event: ApprovalsEvent) => void;
  onRoomContext?: (event: RoomContextEvent) => void;
  onRoomNotifications?: (event: RoomNotificationsEvent) => void;
  onRooms?: (event: RoomsEvent) => void;
  onTaskLive?: (event: TaskLiveEvent) => void;
  onGoals?: (event: GoalsEvent) => void;
  onOnboardingChanged?: (event: OnboardingChangedEvent) => void;
  onPluginEvent?: (event: PluginLiveEvent) => void;
  onProvision?: (event: ProvisionProgressEvent) => void;
}

export interface FollowWorkspaceMigrationOptions {
  signal: AbortSignal;
  idleMs?: number;
  retryMs?: number;
  maxRetryMs?: number;
  onEvent: (event: WorkspaceMigrationEvent) => void;
  onConnection?: (connected: boolean) => void;
  onError?: (err: unknown) => void;
}

export interface FollowProvisionRunOptions {
  signal: AbortSignal;
  idleMs?: number;
  retryMs?: number;
  maxRetryMs?: number;
  onEvent: (event: ProvisionProgressEvent) => void;
  onConnection?: (connected: boolean) => void;
  onError?: (err: unknown) => void;
}

export interface FollowConnectionEventsOptions {
  signal: AbortSignal;
  idleMs?: number;
  retryMs?: number;
  maxRetryMs?: number;
  onEvent: (kind: ConnectionEventKind, event: ConnectionEvent) => void;
  onConnection?: (connected: boolean) => void;
}

export type QueryParams = Record<string, string | number | boolean | undefined | null>;

const filesFor = (f?: ChatFile[]) => (f ? f.map(fileForSend) : []);

export function fileForSend(file: ChatFile): Required<Pick<ChatFile, "name" | "url" | "kind" | "path">> {
  return {
    name: file.name,
    url: file.url,
    kind: file.kind,
    path: file.path ?? "",
  };
}

/** Complete typed HTTP + SSE v3 client aligned with `crates/opensecond-server/openapi.json`. */
const enc = encodeURIComponent;
const providerPath = (device: string, id: string) => `/api/providers/${enc(device)}/${enc(id)}`;

const T30 = { timeoutMs: 30_000 };
const T60 = { timeoutMs: 60_000 };
const T120 = { timeoutMs: 120_000 };
type RequestOpts = AbortSignal | { query?: QueryParams; signal?: AbortSignal; timeoutMs?: number; headers?: Record<string, string> };
const normOpts = (o?: RequestOpts) => (o instanceof AbortSignal ? { signal: o } : o);

export { enc, filesFor, normOpts, providerPath, T30, T60, T120 };
export type { RequestOpts };

export interface ApiClientBase {
  readonly transport?: ApiTransport;
  setLiteToken(token: string | null): void;
  getBaseUrl(): string;
  getAccessToken(): string | null;
  resolveUrl(path: string, query?: QueryParams): string;
}
