// License: PolyForm-Noncommercial-1.0.0

import { createWorkItemsClient, type WorkItemsClient, type WorkItemsHttp } from "@opensecond/client-api/workItems";
import type { ApiTransport } from "./transport.ts";
import type { QueryParams } from "./types.ts";

function toQueryParams(query?: Record<string, string | number | boolean | null | undefined>): QueryParams | undefined {
  return query;
}

function toWorkItemsHttp(t: ApiTransport): WorkItemsHttp {
  return {
    get: (path, query, options) =>
      t.get(path, toQueryParams(query), {
        signal: options?.signal,
        timeoutMs: options?.timeoutMs,
        headers: options?.headers,
      }),
    post: (path, json, options) =>
      t.post(path, json, {
        query: toQueryParams(options?.query),
        signal: options?.signal,
        timeoutMs: options?.timeoutMs,
        headers: options?.headers,
      }),
    patch: (path, json, options) =>
      t.patch(path, json, {
        query: toQueryParams(options?.query),
        signal: options?.signal,
        timeoutMs: options?.timeoutMs,
        headers: options?.headers,
      }),
    delete: (path, options) =>
      t.del(path, toQueryParams(options?.query), {
        signal: options?.signal,
        timeoutMs: options?.timeoutMs,
        headers: options?.headers,
      }),
  };
}

export interface WorkItemsEndpoints {
  /** Typed client covering all work-item lifecycle endpoints (`/api/issues/board`, `/api/threads/{id}/work/*`). */
  workItems: WorkItemsClient;
}

/** Attaches the shared `@opensecond/client-api` work-item lifecycle client onto `OpenSecondApiClient`. */
export function createWorkItemsEndpoints(t: ApiTransport): WorkItemsEndpoints {
  return {
    workItems: createWorkItemsClient(toWorkItemsHttp(t)),
  };
}
