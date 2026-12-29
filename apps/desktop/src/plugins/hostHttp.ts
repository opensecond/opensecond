import type { HostHttpClient, HostHttpOptions } from "@opensecond/client-kernel/host";
import type { OpenSecondApiClient } from "@/api/client.ts";
import type { ApiTransport } from "@/api/client/transport.ts";
import type { QueryParams } from "@/api/client/types.ts";

/** Accepted HTTP backing sources for Desktop's `HostHttpClient` adapter. */
export type DesktopHttpSource = ApiTransport | OpenSecondApiClient;

/** Normalizes canonical `/api/...` paths onto Desktop `ApiTransport`'s relative path convention. */
export function normalizeDesktopApiPath(path: string): string {
  if (path.startsWith("/api/")) return path.slice(5);
  if (path.startsWith("/")) return path.slice(1);
  return path;
}

function isApiTransport(source: DesktopHttpSource): source is ApiTransport {
  const candidate = source as Partial<ApiTransport>;
  return (
    typeof candidate.get === "function" &&
    typeof candidate.post === "function" &&
    typeof candidate.put === "function" &&
    typeof candidate.patch === "function" &&
    typeof candidate.del === "function"
  );
}

function toQueryParams(query: HostHttpOptions["query"]): QueryParams | undefined {
  return query ? { ...query } : undefined;
}

function toTransportOpts(options: HostHttpOptions | undefined) {
  if (!options) return undefined;
  return {
    ...(options.query ? { query: toQueryParams(options.query) } : {}),
    ...(options.signal ? { signal: options.signal } : {}),
    ...(options.timeoutMs !== undefined ? { timeoutMs: options.timeoutMs } : {}),
  };
}

function readNumericRoomQuery(options: HostHttpOptions | undefined): number {
  const raw = options?.query?.room;
  if (typeof raw === "number" && Number.isFinite(raw)) return raw;
  if (typeof raw === "string") {
    const parsed = Number(raw);
    if (Number.isFinite(parsed)) return parsed;
  }
  return 1;
}

type ClientMethod = (...args: readonly unknown[]) => Promise<unknown>;

function getClientMethod(client: OpenSecondApiClient, name: string): ClientMethod | undefined {
  const record = client as unknown as Readonly<Record<string, unknown>>;
  const fn = record[name];
  return typeof fn === "function" ? (fn.bind(client) as ClientMethod) : undefined;
}

const GET_SIGNAL: Readonly<Record<string, string>> = {
  "focus/summary": "getFocusSummary",
  "health/summary": "getHealthPluginSummary",
  "briefings/summary": "getBriefingsSummary",
  "memory/summary": "getMemorySummary",
  "perceive/summary": "getPerceivePluginSummary",
  "perceive/probe": "probePerceivePlugin",
  "perceive/grammar": "getPerceiveGrammar",
  "jisr/status": "getJisrPluginStatus",
  "dark/summary": "getDarkPluginSummary",
};

const GET_QUERY_SIGNAL: Readonly<Record<string, string>> = {
  "memory/profile": "getMemoryProfile",
  "memory/observations": "getMemoryObservations",
  "memory/grounding": "getMemoryGrounding",
  "memory/revisions": "getMemoryRevisions",
  "memory/graph": "getMemoryGraph",
  "memory/retention": "getMemoryRetention",
  "perceive/decisions": "getPerceiveDecisions",
  "wake/summary": "getWakeSummary",
  "wake/receipts": "getWakeReceipts",
  "wake/fit": "getWakeFit",
};

const POST_BODY: Readonly<Record<string, string>> = {
  "focus/frames": "mutateFocusFrame",
  "focus/steps": "mutateFocusStep",
  "health/config": "updateHealthPluginConfig",
  "briefings/config": "updateBriefingsConfig",
  "briefings/digests": "generateBriefingsDigest",
  "memory/config": "updateMemoryConfig",
  "memory/cues": "mutateMemoryCue",
  "memory/conflicts/resolve": "resolveMemoryConflict",
  "memory/graph/links": "upsertMemoryGraphLink",
  "perceive/config": "updatePerceivePluginConfig",
  "perceive/analyze": "analyzePerceive",
  "perceive/feedback": "submitPerceiveFeedback",
  "wake/config": "updateWakeConfig",
  "jisr/config": "updateJisrPluginConfig",
  "dark/config": "updateDarkPluginConfig",
};

const POST_BODY_DEFAULT: Readonly<Record<string, string>> = {
  "perceive/calibration/reload": "reloadPerceiveCalibration",
  "wake/fit/apply": "applyWakeFit",
};

const RETENTION_REVIEW_RE = /^memory\/retention\/([^/]+)\/review$/;

function fallbackClientRequest<T>(
  client: OpenSecondApiClient,
  method: "GET" | "POST" | "PUT" | "PATCH" | "DELETE",
  relPath: string,
  body: unknown,
  options: HostHttpOptions | undefined,
): Promise<T> {
  const unavailable = () => Promise.reject(new Error(`Desktop host HTTP transport unavailable for ${method} /${relPath}`));
  const signal = options?.signal;
  const query = options?.query;

  if (!relPath.startsWith("plugins/")) {
    if (method === "GET" && relPath === "calendar") {
      const fn = getClientMethod(client, "getCalendar");
      if (!fn) return unavailable();
      const from = typeof query?.from === "string" ? query.from : "";
      const to = typeof query?.to === "string" ? query.to : "";
      return (signal ? fn(from, to, signal) : fn(from, to)) as Promise<T>;
    }
    if (method === "GET" && relPath === "scheduled") {
      const fn = getClientMethod(client, "listScheduled");
      if (!fn) return unavailable();
      return (signal ? fn(signal) : fn()) as Promise<T>;
    }
    if (method === "POST" && relPath === "talk") {
      const fn = getClientMethod(client, "postTalk");
      return fn ? (fn(body) as Promise<T>) : unavailable();
    }
    if (method === "POST" && relPath === "notes") {
      const fn = getClientMethod(client, "saveNote");
      return fn ? (fn(body) as Promise<T>) : unavailable();
    }
    return unavailable();
  }
  const sub = relPath.slice(8);

  if (method === "GET") {
    if (sub === "focus/state") {
      const fn = getClientMethod(client, "getFocusState");
      if (!fn) return unavailable();
      const room = readNumericRoomQuery(options);
      return (signal ? fn(room, signal) : fn(room)) as Promise<T>;
    }
    const signalMethod = GET_SIGNAL[sub];
    if (signalMethod) {
      const fn = getClientMethod(client, signalMethod);
      return fn ? ((signal ? fn(signal) : fn()) as Promise<T>) : unavailable();
    }
    const queryMethod = GET_QUERY_SIGNAL[sub];
    if (queryMethod) {
      const fn = getClientMethod(client, queryMethod);
      if (!fn) return unavailable();
      if (query && signal) return fn(query, signal) as Promise<T>;
      if (query) return fn(query) as Promise<T>;
      if (signal) return fn(undefined, signal) as Promise<T>;
      return fn() as Promise<T>;
    }
    return unavailable();
  }

  if (method === "PUT" && sub === "focus/config") {
    const fn = getClientMethod(client, "setFocusConfig");
    return fn ? (fn(body) as Promise<T>) : unavailable();
  }

  if (method === "POST") {
    if (sub === "memory/search") {
      const fn = getClientMethod(client, "searchMemoryRecall");
      return fn ? ((signal ? fn(body, signal) : fn(body)) as Promise<T>) : unavailable();
    }
    const bodyMethod = POST_BODY[sub];
    if (bodyMethod) {
      const fn = getClientMethod(client, bodyMethod);
      return fn ? (fn(body) as Promise<T>) : unavailable();
    }
    const defaultBodyMethod = POST_BODY_DEFAULT[sub];
    if (defaultBodyMethod) {
      const fn = getClientMethod(client, defaultBodyMethod);
      return fn ? (fn(body ?? {}) as Promise<T>) : unavailable();
    }
    const match = RETENTION_REVIEW_RE.exec(sub);
    if (match?.[1]) {
      const fn = getClientMethod(client, "reviewMemoryRetention");
      if (!fn) return unavailable();
      let itemId = match[1];
      try {
        itemId = decodeURIComponent(itemId);
      } catch {
        // Keep raw segment if percent-decoding fails.
      }
      return fn(itemId, body) as Promise<T>;
    }
  }

  return unavailable();
}

/** Creates a `HostHttpClient` delegating canonical `/api/...` calls to Desktop's `ApiTransport` (or partial mock clients in tests). */
export function createDesktopHostHttp(getSource: () => DesktopHttpSource | null | undefined): HostHttpClient {
  const dispatch = <T>(
    method: "GET" | "POST" | "PUT" | "PATCH" | "DELETE",
    path: string,
    body: unknown,
    options: HostHttpOptions | undefined,
  ): Promise<T> => {
    const source = getSource();
    if (!source) {
      return Promise.reject(new Error(`Desktop API client is not connected (${method} ${path})`));
    }
    const relPath = normalizeDesktopApiPath(path);
    const transport = isApiTransport(source) ? source : source.transport;
    if (transport) {
      const opts = toTransportOpts(options);
      const query = toQueryParams(options?.query);
      switch (method) {
        case "GET":
          return transport.get<T>(relPath, query, opts);
        case "POST":
          return transport.post<T>(relPath, body, opts);
        case "PUT":
          return transport.put<T>(relPath, body, opts);
        case "PATCH":
          return transport.patch<T>(relPath, body, opts);
        case "DELETE":
          return transport.del<T>(relPath, query, opts);
      }
    }
    return fallbackClientRequest<T>(source as OpenSecondApiClient, method, relPath, body, options);
  };

  return {
    get: <T>(path: string, options?: HostHttpOptions) => dispatch<T>("GET", path, undefined, options),
    post: <T>(path: string, body?: unknown, options?: HostHttpOptions) => dispatch<T>("POST", path, body, options),
    put: <T>(path: string, body?: unknown, options?: HostHttpOptions) => dispatch<T>("PUT", path, body, options),
    patch: <T>(path: string, body?: unknown, options?: HostHttpOptions) => dispatch<T>("PATCH", path, body, options),
    delete: <T>(path: string, options?: HostHttpOptions) => dispatch<T>("DELETE", path, undefined, options),
  };
}

const hostHttpByClient = new WeakMap<object, HostHttpClient>();

/** Returns a referentially stable `HostHttpClient` memoized per `OpenSecondApiClient` instance. */
export function getDesktopHostHttpForClient(client: OpenSecondApiClient): HostHttpClient {
  const existing = hostHttpByClient.get(client);
  if (existing) return existing;
  const wrapped = createDesktopHostHttp(() => client);
  hostHttpByClient.set(client, wrapped);
  return wrapped;
}
