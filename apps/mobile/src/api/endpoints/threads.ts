import { ApiError } from "../errors";
import type { OpenSecondHttp } from "../http";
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
  UpdateThreadRequest,
  UpdateThreadWorkRequest,
} from "../types";
import { fileForSend } from "./chat";

/** True when an error indicates an older server lacking the canonical `/api/threads/*` endpoint. */
export function isUnsupportedThreadRoute(error: unknown): boolean {
  return error instanceof ApiError && (error.status === 404 || error.status === 405 || error.status === 501);
}

/** Canonical `/api/threads/*` endpoints converging rooms, work facets, and runner sessions. */
export function threadEndpoints(http: OpenSecondHttp) {
  return {
    list(query: ThreadListQuery = {}, signal?: AbortSignal): Promise<ThreadListResponse> {
      const params: Record<string, string | number | boolean | undefined> = {
        spaceId: query.spaceId,
        channelId: query.channelId,
        status: query.status,
        activity: query.activity,
        q: query.q,
        includeArchived: query.includeArchived ? true : undefined,
        limit: query.limit,
      };
      return http.get<ThreadListResponse>("/api/threads", params, { signal });
    },
    create(request: CreateThreadRequest): Promise<ThreadDetail> {
      return http.post<ThreadDetail>("/api/threads", request.files ? { ...request, files: request.files.map(fileForSend) } : request, {
        timeoutMs: 30_000,
      });
    },
    get(id: string | number, signal?: AbortSignal): Promise<ThreadDetail> {
      return http.get<ThreadDetail>(`/api/threads/${encodeURIComponent(String(id))}`, undefined, { signal });
    },
    update(id: string | number, request: UpdateThreadRequest): Promise<ThreadDetail> {
      return http.patch<ThreadDetail>(`/api/threads/${encodeURIComponent(String(id))}`, request);
    },
    sendMessage(id: string | number, request: SendThreadMessageRequest): Promise<SendThreadMessageReply> {
      return http.post<SendThreadMessageReply>(
        `/api/threads/${encodeURIComponent(String(id))}/messages`,
        request.files ? { ...request, files: request.files.map(fileForSend) } : request,
        { timeoutMs: 30_000 },
      );
    },
    sendNow(id: string | number, request: SendNowThreadRequest = {}): Promise<SendNowThreadReply> {
      return http.post<SendNowThreadReply>(`/api/threads/${encodeURIComponent(String(id))}/send-now`, request, { timeoutMs: 30_000 });
    },
    updateWork(id: string | number, request: UpdateThreadWorkRequest): Promise<ThreadDetail> {
      return http.patch<ThreadDetail>(`/api/threads/${encodeURIComponent(String(id))}/work`, request);
    },
    assign(id: string | number, request: AssignThreadRequest): Promise<AssignThreadResponse> {
      return http.post<AssignThreadResponse>(`/api/threads/${encodeURIComponent(String(id))}/assign`, request);
    },
    delegations(id: string | number, signal?: AbortSignal): Promise<DelegationGroupListResponse> {
      return http.get<DelegationGroupListResponse>(`/api/threads/${encodeURIComponent(String(id))}/delegations`, undefined, { signal });
    },
    cancelDelegation(id: string | number, request: CancelDelegationRequest = { mode: "cascade" }): Promise<CancelDelegationResponse> {
      return http.post<CancelDelegationResponse>(`/api/threads/${encodeURIComponent(String(id))}/delegation/cancel`, request);
    },
  };
}
