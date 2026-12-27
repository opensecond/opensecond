import { parseSse } from "../sse.ts";
import { needsSignIn, type AuthHandler } from "../sessionKeeper.ts";
import { ApiError } from "./errors.ts";
import { normOpts, T60, type ApiClientBase, type ApiClientConfig, type QueryParams, type RequestOpts } from "./types.ts";

/** Internal HTTP + SSE transport shared by all endpoint factories behind `OpenSecondApiClient`. */
export class ApiTransport {
  private readonly baseUrl: string;
  private accessToken: string | null;
  private readonly auth: AuthHandler | null;
  private readonly fetchFn: typeof fetch;
  /** The account sign-in token for Ember Lite, held in memory only and sent with each turn. */
  private liteToken: string | null = null;

  constructor(config: ApiClientConfig) {
    this.baseUrl = config.baseUrl.replace(/\/+$/, "");
    this.accessToken = config.accessToken ?? null;
    this.auth = config.auth ?? null;
    this.fetchFn = config.fetchImpl ?? globalThis.fetch.bind(globalThis);
  }

  setLiteToken(token: string | null): void {
    this.liteToken = token;
  }

  getLiteToken(): string | null {
    return this.liteToken;
  }

  getBaseUrl(): string {
    return this.baseUrl;
  }

  getAccessToken(): string | null {
    return this.auth ? this.auth.accessToken() : this.accessToken;
  }

  isSignedOut(): boolean {
    return Boolean(this.auth?.isSignedOut());
  }

  fetchRaw(url: string, init: RequestInit): Promise<Response> {
    return this.fetchFn(url, init);
  }

  resolveUrl(path: string, query?: QueryParams): string {
    if (/^https?:\/\//i.test(path)) {
      return path;
    }
    const cleanPath = path.startsWith("/") ? path : `/${path}`;
    const u = new URL(`${this.baseUrl}${cleanPath}`);
    if (query) {
      for (const [k, v] of Object.entries(query)) {
        if (v !== undefined && v !== null) {
          u.searchParams.set(k, String(v));
        }
      }
    }
    return u.toString();
  }

  headers(extra?: Record<string, string>, token = this.getAccessToken()): Record<string, string> {
    const out: Record<string, string> = { ...(extra ?? {}) };
    if (token) {
      out.Authorization = `Bearer ${token}`;
    }
    return out;
  }

  /**
   * After a 401: renews the session when the server asked for a sign-in (`signIn: true`) and there is a session to
   * renew. True when the request should go again with the new token.
   */
  async renewAfter(res: Response, sentToken: string | null): Promise<boolean> {
    if (res.status !== 401 || !this.auth) return false;
    const body: unknown = await res
      .clone()
      .json()
      .catch(() => undefined);
    if (!needsSignIn(body)) return false;
    return this.auth.renew(sentToken);
  }

  async request(path: string, init: RequestInit & { query?: QueryParams; timeoutMs?: number } = {}): Promise<Response> {
    const { query, timeoutMs = 25_000, signal: externalSignal, headers: extraHeaders, ...rest } = init;
    const send = async (): Promise<{ res: Response; token: string | null }> => {
      const controller = new AbortController();
      let timedOut = false;
      const timeoutErr = new Error("Request timed out");
      timeoutErr.name = "TimeoutAbortError";
      const onExternalAbort = () => controller.abort(externalSignal?.reason);
      externalSignal?.addEventListener("abort", onExternalAbort, { once: true });
      const timer =
        timeoutMs > 0
          ? setTimeout(() => {
              timedOut = true;
              controller.abort(timeoutErr);
            }, timeoutMs)
          : undefined;
      const token = this.getAccessToken();
      try {
        const res = await this.fetchFn(this.resolveUrl(path, query), {
          ...rest,
          headers: this.headers(extraHeaders as Record<string, string> | undefined, token),
          signal: controller.signal,
        });
        return { res, token };
      } catch (err) {
        if (timedOut && !externalSignal?.aborted) {
          throw timeoutErr;
        }
        throw err;
      } finally {
        if (timer !== undefined) clearTimeout(timer);
        externalSignal?.removeEventListener("abort", onExternalAbort);
      }
    };
    const first = await send();
    // The sign-in routes answer 401 for themselves; anything else gets one retry on a renewed session.
    if (path.startsWith("/api/auth/") || externalSignal?.aborted || !(await this.renewAfter(first.res, first.token))) {
      return first.res;
    }
    return (await send()).res;
  }

  async readError(res: Response): Promise<ApiError> {
    let detail = `HTTP ${res.status}`;
    let parsed: unknown;
    let code: string | undefined;
    try {
      parsed = await res.json();
      if (parsed && typeof parsed === "object") {
        if ("error" in parsed && typeof (parsed as { error?: unknown }).error === "string") {
          const msg = (parsed as { error: string }).error;
          if (msg) detail = msg;
        }
        if ("code" in parsed && typeof (parsed as { code?: unknown }).code === "string") {
          const rawCode = (parsed as { code: string }).code;
          if (rawCode) code = rawCode;
        }
      }
    } catch {
      // Keep status line when body is not JSON
    }
    return new ApiError(res.status, detail, parsed, code);
  }

  async jsonRequest<T>(path: string, init: RequestInit & { query?: QueryParams; timeoutMs?: number } = {}): Promise<T> {
    const hasJsonBody = typeof init.body === "string";
    const urlPath = path.startsWith("/") ? path : `/api/${path}`;
    const res = await this.request(urlPath, {
      ...init,
      headers: {
        Accept: "application/json",
        ...(hasJsonBody ? { "Content-Type": "application/json" } : {}),
        ...(init.headers as Record<string, string> | undefined),
      },
    });
    if (!res.ok) {
      throw await this.readError(res);
    }
    if (res.status === 204) {
      return undefined as T;
    }
    return (await res.json()) as T;
  }

  send<T>(method: string, path: string, body?: unknown, options?: RequestOpts): Promise<T> {
    const o = normOpts(options);
    return this.jsonRequest<T>(path, {
      method,
      query: o?.query,
      signal: o?.signal,
      timeoutMs: o?.timeoutMs,
      ...(o?.headers ? { headers: o.headers } : {}),
      ...(body !== undefined ? { body: JSON.stringify(body) } : {}),
    });
  }

  get<T>(path: string, query?: QueryParams, options?: RequestOpts): Promise<T> {
    const o = normOpts(options);
    return this.jsonRequest<T>(path, {
      method: "GET",
      query,
      signal: o?.signal,
      timeoutMs: o?.timeoutMs,
      ...(o?.headers ? { headers: o.headers } : {}),
    });
  }

  post<T>(path: string, body?: unknown, options?: RequestOpts): Promise<T> {
    return this.send<T>("POST", path, body, options);
  }

  put<T>(path: string, body?: unknown, options?: RequestOpts): Promise<T> {
    return this.send<T>("PUT", path, body, options);
  }

  patch<T>(path: string, body?: unknown, options?: RequestOpts): Promise<T> {
    return this.send<T>("PATCH", path, body, options);
  }

  del<T>(path: string, query?: QueryParams, options?: RequestOpts): Promise<T> {
    const o = normOpts(options);
    return this.jsonRequest<T>(path, {
      method: "DELETE",
      query,
      signal: o?.signal,
      timeoutMs: o?.timeoutMs,
      ...(o?.headers ? { headers: o.headers } : {}),
    });
  }

  async fetchBytes(path: string, signal?: AbortSignal): Promise<ArrayBuffer> {
    const res = await this.request(path, { method: "GET", signal, ...T60 });
    if (!res.ok) throw await this.readError(res);
    return res.arrayBuffer();
  }

  async fetchText(path: string, signal?: AbortSignal): Promise<string> {
    const res = await this.request(path, { method: "GET", signal, ...T60 });
    if (!res.ok) throw await this.readError(res);
    return res.text();
  }

  async followTerminalSse<T>(
    path: string,
    options: {
      signal: AbortSignal;
      idleMs?: number;
      retryMs?: number;
      maxRetryMs?: number;
      onEvent: (event: T) => void;
      onConnection?: (connected: boolean) => void;
      onError?: (err: unknown) => void;
    },
    spec: {
      eventName: string;
      decode: (data: string) => T | undefined;
      seqOf: (event: T) => number;
      isTerminal: (event: T) => boolean;
    },
  ): Promise<void> {
    const { signal, idleMs = 45_000, retryMs = 1_500, maxRetryMs = 30_000 } = options;
    let failures = 0;
    let lastSeq = -1;
    let retriedRenewal = false;

    while (!signal.aborted) {
      let connected = false;
      let renewed = false;
      const idleController = new AbortController();
      const abortIdle = () => idleController.abort();
      signal.addEventListener("abort", abortIdle, { once: true });
      let idleTimer: ReturnType<typeof setTimeout> | undefined;
      const resetIdle = () => {
        if (idleTimer !== undefined) clearTimeout(idleTimer);
        idleTimer = setTimeout(abortIdle, idleMs);
      };

      try {
        resetIdle();
        const token = this.getAccessToken();
        const res = await this.fetchFn(this.resolveUrl(path), {
          headers: this.headers({ Accept: "text/event-stream" }, token),
          signal: idleController.signal,
        });
        if (!res.ok || !res.body) {
          if (idleTimer !== undefined) clearTimeout(idleTimer);
          renewed = await this.renewAfter(res, token);
          const apiErr = await this.readError(res);
          if (!renewed && (res.status === 401 || res.status === 403 || res.status === 404 || res.status === 405)) {
            options.onError?.(apiErr);
            return;
          }
          throw apiErr;
        }
        const contentType = res.headers.get("content-type") ?? "";
        if (!contentType.includes("text/event-stream")) {
          options.onError?.(new ApiError(res.status, "Expected text/event-stream response"));
          return;
        }

        for await (const msg of parseSse(res.body, { onChunk: resetIdle, signal: idleController.signal })) {
          if (!connected) {
            connected = true;
            failures = 0;
            retriedRenewal = false;
            options.onConnection?.(true);
          }
          if (msg.event !== spec.eventName && msg.event !== "message") continue;
          const decoded = spec.decode(msg.data);
          if (!decoded) continue;
          const seq = spec.seqOf(decoded);
          if (seq <= lastSeq) continue;
          lastSeq = seq;
          options.onEvent(decoded);
          if (spec.isTerminal(decoded)) {
            options.onConnection?.(false);
            return;
          }
        }
      } catch (err) {
        if (!signal.aborted && !renewed && failures >= 3) {
          options.onError?.(err);
        }
      } finally {
        if (idleTimer !== undefined) clearTimeout(idleTimer);
        signal.removeEventListener("abort", abortIdle);
        idleController.abort();
      }

      if (connected) options.onConnection?.(false);
      if (signal.aborted || this.auth?.isSignedOut()) return;
      if (renewed && !retriedRenewal) {
        retriedRenewal = true;
        continue;
      }
      retriedRenewal = false;
      const wait = Math.min(maxRetryMs, retryMs * 2 ** Math.min(failures, 5));
      failures += 1;
      await new Promise<void>((resolve) => {
        const timer = setTimeout(resolve, wait);
        signal.addEventListener(
          "abort",
          () => {
            clearTimeout(timer);
            resolve();
          },
          { once: true },
        );
      });
    }
  }
}

export function createBaseMethods(t: ApiTransport): ApiClientBase {
  return {
    transport: t,
    setLiteToken: (token: string | null) => t.setLiteToken(token),
    getBaseUrl: () => t.getBaseUrl(),
    getAccessToken: () => t.getAccessToken(),
    resolveUrl: (path: string, query?: QueryParams) => t.resolveUrl(path, query),
  };
}
