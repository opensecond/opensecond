import type { OpenFileSliceSource } from "./chunkedUpload";
import { ApiError, failureKindOf, reasonOf } from "./errors";
import { buildUrl, isTimeoutAbort, readJson, timeoutSignal, type Fetch, type Query, type UploadFile } from "./fetch";

export interface RequestOptions {
  /** GET without a body, POST with one, unless given. */
  method?: "GET" | "POST" | "PUT" | "PATCH" | "DELETE";
  query?: Query;
  /** A JSON body; makes the request a POST. */
  json?: unknown;
  /** A raw body (a file's bytes); makes the request a POST. */
  body?: BodyInit;
  /** A file on the device (its file:// URI) as the body, sent from disk through `uploadFile`; makes the request a POST. */
  file?: string;
  contentType?: string;
  headers?: Record<string, string>;
  /** Optional `If-None-Match` ETag header when not already supplied in `headers`. */
  ifNoneMatch?: string;
  /** 25 s by default so slow cellular links can complete; 0 for none (a stream). */
  timeoutMs?: number;
  signal?: AbortSignal;
  /** A file going up (`file`): how much of it has, 0 to 1. */
  onProgress?: (fraction: number) => void;
  /** Skip chunked upload negotiation when already falling back to single-shot `POST /api/uploads`. */
  skipChunked?: boolean;
}

/** What requests need of a session: an auth manager or a lightweight token provider. */
export interface RequestAuth {
  accessToken(): Promise<string | null>;
  currentAccess(): string | null;
  noteResponse(status: number, body: unknown): void;
}

export interface OpenSecondHttpOptions {
  /** The server base URL, read per request so failover/server changes apply immediately. */
  baseUrl: () => string;
  /** Custom streaming fetch implementation; defaults to `globalThis.fetch`. */
  fetch?: Fetch;
  /** Optional auth adapter; defaults to anonymous requests with no-op response tracking. */
  auth?: RequestAuth;
  uploadFile?: UploadFile;
  openFileSlice?: OpenFileSliceSource;
  /** Default request timeout in milliseconds (defaults to 25 000 ms). */
  defaultTimeoutMs?: number;
}

export type EtagJsonResult<T> = { status: 304; etag: string | null } | { status: number; etag: string | null; data: T };

const ANONYMOUS_AUTH: RequestAuth = {
  accessToken: () => Promise.resolve(null),
  currentAccess: () => null,
  noteResponse: () => undefined,
};

const DEFAULT_TIMEOUT_MS = 25_000;

/** Requests to OpenSecond's server with injected auth, ETag, timeout, fetch, and upload adapters. */
export class OpenSecondHttp {
  private readonly fetchImpl: Fetch;
  private readonly auth: RequestAuth;
  private readonly defaultTimeoutMs: number;

  constructor(private readonly options: OpenSecondHttpOptions) {
    this.fetchImpl = options.fetch ?? globalThis.fetch.bind(globalThis);
    this.auth = options.auth ?? ANONYMOUS_AUTH;
    this.defaultTimeoutMs = options.defaultTimeoutMs ?? DEFAULT_TIMEOUT_MS;
  }

  get baseUrl(): string {
    return this.options.baseUrl();
  }

  get openFileSlice(): OpenFileSliceSource | undefined {
    return this.options.openFileSlice;
  }

  url(path: string, query?: Query): string {
    return buildUrl(this.options.baseUrl(), path, query);
  }

  /** An answer's JSON body; undefined when it has none or isn't JSON. */
  async readBody(response: Response): Promise<unknown> {
    return readJson(response);
  }

  /** A server file's URL for a player that can't send headers: the session rides in the address. */
  fileUrl(path: string): string {
    return buildUrl(this.options.baseUrl(), path, { token: this.auth.currentAccess() });
  }

  /** A server file as an image source, the session in its header. */
  fileSource(path: string): { uri: string; headers: Record<string, string> } {
    const access = this.auth.currentAccess();
    return { uri: this.url(path), headers: access ? { Authorization: `Bearer ${access}` } : {} };
  }

  /** The raw answer for any status but 401; throws ApiError(0) when the server can't be reached. */
  async send(path: string, options: RequestOptions = {}): Promise<Response> {
    const { uploadFile } = this.options;
    const url = this.url(path, options.query);
    if (options.file !== undefined && !uploadFile) throw new Error("This API has no uploadFile to send a file with");
    const headers: Record<string, string> = { ...options.headers };
    if (options.ifNoneMatch !== undefined && !hasHeader(headers, "if-none-match")) {
      headers["If-None-Match"] = options.ifNoneMatch;
    }
    const access = await this.auth.accessToken();
    if (access !== null) headers.Authorization = `Bearer ${access}`;
    let body: BodyInit | undefined = options.body;
    if (options.json !== undefined) {
      body = JSON.stringify(options.json);
      headers["Content-Type"] = "application/json";
    } else if (body !== undefined || options.file !== undefined) {
      headers["Content-Type"] = options.contentType ?? "application/octet-stream";
    }
    const method = options.method ?? (body === undefined && options.file === undefined ? "GET" : "POST");
    const timeout = options.timeoutMs ?? this.defaultTimeoutMs;
    const limit = timeout > 0 ? timeoutSignal(timeout, options.signal) : undefined;
    const signal = limit?.signal ?? options.signal;
    let response: Response;
    try {
      response =
        options.file !== undefined && uploadFile
          ? await uploadFile(options.file, url, {
              headers,
              signal,
              onProgress: options.onProgress,
              skipChunked: options.skipChunked,
            })
          : await this.fetchImpl(url, { method, headers, body, signal });
    } catch (cause) {
      if (options.signal?.aborted) throw cause;
      const kind = isTimeoutAbort(signal) ? "timeout" : failureKindOf(cause);
      if (kind === "home_offline") {
        throw new ApiError(503, "Home computer is offline", { code: "home_offline" }, { failureKind: "home_offline", cause });
      }
      if (kind === "timeout") {
        throw new ApiError(0, "Connection timed out", undefined, { failureKind: "timeout", cause });
      }
      throw new ApiError(0, "Can't reach OpenSecond", undefined, { failureKind: "transport", cause });
    } finally {
      limit?.done(); // the timeout covers reaching the server and its headers
    }
    if (response.status === 401) {
      const unauthorized = await this.readBody(response);
      this.auth.noteResponse(401, unauthorized);
      throw new ApiError(401, reasonOf(unauthorized) ?? "Not signed in", unauthorized);
    }
    this.auth.noteResponse(response.status, undefined);
    return response;
  }

  /** A JSON answer; throws ApiError on an error status or an `{ ok: false }` body. */
  async json<T>(path: string, options: RequestOptions = {}): Promise<T> {
    const response = await this.send(path, options);
    const body = await this.readBody(response);
    if (!response.ok) throw new ApiError(response.status, reasonOf(body) ?? `HTTP ${response.status}`, body);
    if (typeof body === "object" && body !== null && (body as { ok?: unknown }).ok === false) {
      throw new ApiError(response.status, reasonOf(body) ?? "Refused", body);
    }
    return body as T;
  }

  /** Sends a GET request with optional ETag revalidation, returning `status: 304` on Not Modified. */
  async getWithEtag<T>(path: string, query?: Query, options: Omit<RequestOptions, "query" | "method"> = {}): Promise<EtagJsonResult<T>> {
    const response = await this.send(path, { ...options, query, method: "GET" });
    const etag = response.headers.get("ETag");
    if (response.status === 304) {
      return { status: 304, etag };
    }
    const body = await this.readBody(response);
    if (!response.ok) throw new ApiError(response.status, reasonOf(body) ?? `HTTP ${response.status}`, body);
    if (typeof body === "object" && body !== null && (body as { ok?: unknown }).ok === false) {
      throw new ApiError(response.status, reasonOf(body) ?? "Refused", body);
    }
    return { status: response.status, etag, data: body as T };
  }

  get<T>(path: string, query?: Query, options: Omit<RequestOptions, "query"> = {}): Promise<T> {
    return this.json<T>(path, { ...options, query });
  }

  post<T>(path: string, json: unknown = {}, options: Omit<RequestOptions, "json"> = {}): Promise<T> {
    return this.json<T>(path, { ...options, json });
  }

  put<T>(path: string, json: unknown, options: Omit<RequestOptions, "json" | "method"> = {}): Promise<T> {
    return this.json<T>(path, { ...options, json, method: "PUT" });
  }

  patch<T>(path: string, json: unknown, options: Omit<RequestOptions, "json" | "method"> = {}): Promise<T> {
    return this.json<T>(path, { ...options, json, method: "PATCH" });
  }

  delete<T>(path: string, options: Omit<RequestOptions, "method"> = {}): Promise<T> {
    return this.json<T>(path, { ...options, method: "DELETE" });
  }
}

/** Factory helper creating a configured `OpenSecondHttp` client. */
export function createOpenSecondHttp(options: OpenSecondHttpOptions): OpenSecondHttp {
  return new OpenSecondHttp(options);
}

function hasHeader(headers: Record<string, string>, name: string): boolean {
  const lower = name.toLowerCase();
  return Object.keys(headers).some((key) => key.toLowerCase() === lower);
}
