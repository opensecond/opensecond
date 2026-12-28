// License: PolyForm-Noncommercial-1.0.0

import type { EtagJsonResult, OpenSecondHttp, RequestOptions } from "@opensecond/client-api/http";
import type { ApiTransport } from "./transport.ts";
import type { QueryParams, RequestOpts } from "./types.ts";

/** Structural HTTP surface shared by `@opensecond/client-api` endpoint facades and sync clients. */
export type SharedEndpointHttp = Pick<OpenSecondHttp, "get" | "getWithEtag" | "post" | "put" | "patch" | "delete" | "send" | "readBody">;

function hasHeader(headers: Record<string, string>, name: string): boolean {
  const lower = name.toLowerCase();
  return Object.keys(headers).some((key) => key.toLowerCase() === lower);
}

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
  const send = async (path: string, options?: RequestOptions): Promise<Response> => {
    const headers: Record<string, string> = { ...(options?.headers ?? {}) };
    if (options?.ifNoneMatch !== undefined && !hasHeader(headers, "if-none-match")) {
      headers["If-None-Match"] = options.ifNoneMatch;
    }
    let body: BodyInit | undefined = options?.body;
    if (options?.json !== undefined) {
      body = JSON.stringify(options.json);
      headers["Content-Type"] = "application/json";
    } else if (body !== undefined && options?.contentType) {
      headers["Content-Type"] = options.contentType;
    } else if (body !== undefined && !hasHeader(headers, "content-type")) {
      headers["Content-Type"] = "application/octet-stream";
    }
    const method = options?.method ?? (body === undefined ? "GET" : "POST");
    const urlPath = path.startsWith("/") ? path : `/api/${path}`;
    const res = await t.request(urlPath, {
      method,
      query: options?.query,
      headers,
      body,
      signal: options?.signal,
      timeoutMs: options?.timeoutMs,
    });
    if (res.status === 401) {
      throw await t.readError(res);
    }
    return res;
  };
  return {
    send,
    readBody: (res) => res.json().catch(() => undefined),
    get: (path, query, options) => t.get(path, query, pickOpts(options)),
    async getWithEtag<T>(
      path: string,
      query?: QueryParams,
      options?: Omit<RequestOptions, "query" | "method">,
    ): Promise<EtagJsonResult<T>> {
      const res = await send(path, {
        ...options,
        method: "GET",
        query,
        headers: { Accept: "application/json", ...(options?.headers ?? {}) },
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

/** Minimal `HostHttpClient` adapter shared by lazy extension API clients. */
export function toHostHttp(t: ApiTransport) {
  const opts = (o?: { query?: QueryParams; signal?: AbortSignal; timeoutMs?: number }) =>
    o ? { query: o.query, signal: o.signal, timeoutMs: o.timeoutMs } : undefined;
  return {
    get: <T>(path: string, o?: { query?: QueryParams; signal?: AbortSignal; timeoutMs?: number }) => t.get<T>(path, o?.query, opts(o)),
    post: <T>(path: string, body?: unknown, o?: { query?: QueryParams; signal?: AbortSignal; timeoutMs?: number }) =>
      t.post<T>(path, body, opts(o)),
    put: <T>(path: string, body?: unknown, o?: { query?: QueryParams; signal?: AbortSignal; timeoutMs?: number }) =>
      t.put<T>(path, body, opts(o)),
    patch: <T>(path: string, body?: unknown, o?: { query?: QueryParams; signal?: AbortSignal; timeoutMs?: number }) =>
      t.patch<T>(path, body, opts(o)),
    delete: <T>(path: string, o?: { query?: QueryParams; signal?: AbortSignal; timeoutMs?: number }) => t.del<T>(path, o?.query, opts(o)),
  };
}
