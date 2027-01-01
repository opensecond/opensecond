// License: PolyForm-Noncommercial-1.0.0

import type {
  AssignThreadRequest,
  AssignThreadResponse,
  CancelDelegationRequest,
  CancelDelegationResponse,
  CreateThreadRequest,
  DelegationGroupListResponse,
  SendNowThreadReply,
  SendNowThreadRequest,
  SendThreadMessageReply,
  SendThreadMessageRequest,
  ThreadDetail,
  ThreadListQuery,
  ThreadListResponse,
  ThreadSteerReply,
  ThreadSteerRequest,
  UpdateThreadRequest,
} from "@opensecond/api-types";
import { ApiError } from "../errors";
import type { Query } from "../fetch";
import type { OpenSecondHttp } from "../http";
import { fileForSend, roomSteerPath } from "./chat";

export { roomSteerPath } from "./chat";

/** Structural HTTP surface required by the canonical `/api/threads/*` client helpers. */
export type ThreadsHttp = Pick<OpenSecondHttp, "get" | "post" | "patch">;

/** Route for listing or creating unified Threads (`GET` / `POST /api/threads`). */
export const THREADS_PATH = "/api/threads";

/** Timeout used for thread creation, message, send-now, and steering mutations. */
export const THREADS_SEND_TIMEOUT_MS = 30_000;

function assertPositiveId(id: number, label: string): number {
  if (!Number.isSafeInteger(id) || id <= 0) {
    throw new RangeError(`${label} must be a positive safe integer, got ${String(id)}`);
  }
  return id;
}

function encodeThreadRef(threadRef: string | number): string {
  if (typeof threadRef === "number") {
    return String(assertPositiveId(threadRef, "threadRef"));
  }
  const trimmed = threadRef.trim();
  if (trimmed === "") {
    throw new RangeError("threadRef must be a non-empty string or positive safe integer");
  }
  return encodeURIComponent(trimmed);
}

/** Path helper for `GET` / `PATCH /api/threads/{id}`. */
export function threadPath(threadRef: string | number): string {
  return `${THREADS_PATH}/${encodeThreadRef(threadRef)}`;
}

/** Returns `true` when an error indicates an older server lacking canonical `/api/threads/*` routes. */
export function isUnsupportedThreadRoute(error: unknown): boolean {
  return error instanceof ApiError && (error.status === 404 || error.status === 405 || error.status === 501);
}

/** Path helper for `POST /api/threads/{id}/messages`. */
export function threadMessagesPath(id: string | number): string {
  return `${threadPath(id)}/messages`;
}

/** Path helper for `POST /api/threads/{id}/send-now`. */
export function threadSendNowPath(id: string | number): string {
  return `${threadPath(id)}/send-now`;
}

/** Path helper for `POST /api/threads/{id}/assign`. */
export function threadAssignPath(id: string | number): string {
  return `${threadPath(id)}/assign`;
}

/** Path helper for `GET /api/threads/{id}/delegations`. */
export function threadDelegationsPath(id: string | number): string {
  return `${threadPath(id)}/delegations`;
}

/** Path helper for `POST /api/threads/{id}/delegation/cancel`. */
export function threadCancelDelegationPath(id: string | number): string {
  return `${threadPath(id)}/delegation/cancel`;
}

function buildThreadListQuery(query: ThreadListQuery): Query | undefined {
  const params: Query = {};
  if (query.spaceId !== undefined) params.spaceId = query.spaceId;
  if (query.channelId !== undefined) params.channelId = query.channelId;
  if (query.status !== undefined) params.status = query.status;
  if (query.activity !== undefined) params.activity = query.activity;
  if (query.q !== undefined) params.q = query.q;
  if (query.includeArchived) params.includeArchived = true;
  if (query.limit !== undefined) params.limit = query.limit;
  return Object.keys(params).length > 0 ? params : undefined;
}

/** Creates a typed client facade bound to `http` covering canonical `/api/threads/*` and room steering endpoints. */
export function createThreadsClient(http: ThreadsHttp) {
  return {
    /** GET /api/threads: lists unified Threads with optional Space/Channel/status/activity filters. */
    list: (query: ThreadListQuery = {}, signal?: AbortSignal): Promise<ThreadListResponse> =>
      http.get<ThreadListResponse>(THREADS_PATH, buildThreadListQuery(query), signal ? { signal } : undefined),
    /** POST /api/threads: creates a unified Thread anchored to a Space/Channel. */
    create: (request: CreateThreadRequest): Promise<ThreadDetail> =>
      http.post<ThreadDetail>(THREADS_PATH, request.files !== undefined ? { ...request, files: request.files.map(fileForSend) } : request, {
        timeoutMs: THREADS_SEND_TIMEOUT_MS,
      }),
    /** GET /api/threads/{id}: reads one unified Thread detail. */
    get: (id: string | number, signal?: AbortSignal): Promise<ThreadDetail> =>
      http.get<ThreadDetail>(threadPath(id), undefined, signal ? { signal } : undefined),
    /** PATCH /api/threads/{id}: updates title, status, pin, parked date, brief, or execution state. */
    update: (id: string | number, patch: UpdateThreadRequest): Promise<ThreadDetail> => http.patch<ThreadDetail>(threadPath(id), patch),
    /** POST /api/threads/{id}/messages: sends a message or steering instruction to a unified Thread. */
    sendMessage: (id: string | number, request: SendThreadMessageRequest): Promise<SendThreadMessageReply> =>
      http.post<SendThreadMessageReply>(
        threadMessagesPath(id),
        request.files !== undefined ? { ...request, files: request.files.map(fileForSend) } : request,
        { timeoutMs: THREADS_SEND_TIMEOUT_MS },
      ),
    /** POST /api/threads/{id}/send-now: interrupts the running turn and delivers queued messages immediately. */
    sendNow: (id: string | number, request: SendNowThreadRequest = {}): Promise<SendNowThreadReply> =>
      http.post<SendNowThreadReply>(threadSendNowPath(id), request, { timeoutMs: THREADS_SEND_TIMEOUT_MS }),
    /** POST /api/threads/{id}/assign: transfers accountable Thread ownership and bumps its fence token. */
    assign: (id: string | number, request: AssignThreadRequest): Promise<AssignThreadResponse> =>
      http.post<AssignThreadResponse>(threadAssignPath(id), request),
    /** GET /api/threads/{id}/delegations: lists delegation groups created under a Thread. */
    listDelegations: (id: string | number, signal?: AbortSignal): Promise<DelegationGroupListResponse> =>
      http.get<DelegationGroupListResponse>(threadDelegationsPath(id), undefined, signal ? { signal } : undefined),
    /** POST /api/threads/{id}/delegation/cancel: cancels delegated work under a Thread. */
    cancelDelegation: (id: string | number, request: CancelDelegationRequest = { mode: "cascade" }): Promise<CancelDelegationResponse> =>
      http.post<CancelDelegationResponse>(threadCancelDelegationPath(id), request),
    /**
     * POST /api/rooms/{id}/steer: sends a steering message targeting the canonical room steer route
     * (there is no `/api/threads/{id}/steer` server route; unified thread steering uses `sendMessage` with `sendNow: true`).
     */
    steer: (roomId: number, request: ThreadSteerRequest): Promise<ThreadSteerReply> =>
      http.post<ThreadSteerReply>(
        roomSteerPath(roomId),
        { ...request, files: (request.files ?? []).map(fileForSend) },
        { timeoutMs: THREADS_SEND_TIMEOUT_MS },
      ),
  };
}

export type ThreadsClient = ReturnType<typeof createThreadsClient>;
