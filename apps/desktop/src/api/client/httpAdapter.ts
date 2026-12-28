// License: PolyForm-Noncommercial-1.0.0

import type { EtagJsonResult, OpenSecondHttp, RequestOptions } from "@opensecond/client-api/http";
import type { ApiTransport } from "./transport.ts";
import type { QueryParams, RequestOpts } from "./types.ts";

/** Structural HTTP surface shared by `@opensecond/client-api` endpoint facades. */
export type SharedEndpointHttp = Pick<OpenSecondHttp, "get" | "getWithEtag" | "post" | "put" | "patch" | "delete">;

function pickOpts(options?: {
  query?: QueryParams;
  signal?: AbortSignal;
  timeoutMs?: number;
  headers?: Record<string, string>;
}): RequestOpts | undefined {
  if (!options) return undefined;
  return {
    query: options.query,
    signal: options.signal,
    timeoutMs: options.timeoutMs,
    headers: options.headers,
  };
}

/** Adapts Desktop's `ApiTransport` to the structural HTTP surface expected by `@opensecond/client-api` facades. */
export function toOpenSecondHttp(t: ApiTransport): SharedEndpointHttp {
  return {
    get: (path, query, options) => t.get(path, query, pickOpts(options)),
    async getWithEtag<T>(
      path: string,
      query?: QueryParams,
      options?: Omit<RequestOptions, "query" | "method">,
    ): Promise<EtagJsonResult<T>> {
      const headers: Record<string, string> = { Accept: "application/json", ...(options?.headers ?? {}) };
      if (options?.ifNoneMatch !== undefined) headers["If-None-Match"] = options.ifNoneMatch;
      const urlPath = path.startsWith("/") ? path : `/api/${path}`;
      const res = await t.request(urlPath, {
        method: "GET",
        query,
        headers,
        signal: options?.signal,
        timeoutMs: options?.timeoutMs,
      });
      const etag = res.headers.get("ETag");
      if (res.status === 304) return { status: 304, etag };
      if (!res.ok) throw await t.readError(res);
      return { status: res.status, etag, data: (await res.json()) as T };
    },
    post: (path, json, options) => t.post(path, json, pickOpts(options)),
    put: (path, json, options) => t.put(path, json, pickOpts(options)),
    patch: (path, json, options) => t.patch(path, json, pickOpts(options)),
    delete: (path, options) => t.del(path, options?.query, pickOpts(options)),
  };
}
