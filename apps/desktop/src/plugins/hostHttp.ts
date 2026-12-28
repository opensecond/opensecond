import type {
  FocusConfigUpdate,
  FocusFrameActionRequest,
  FocusStepMutationRequest,
  HealthConfigUpdateRequest,
} from "@opensecond/api-types";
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
  if (!query) return undefined;
  return { ...query };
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

function fallbackClientRequest<T>(
  client: OpenSecondApiClient,
  method: "GET" | "POST" | "PUT" | "PATCH" | "DELETE",
  relPath: string,
  body: unknown,
  options: HostHttpOptions | undefined,
): Promise<T> {
  const signal = options?.signal;
  if (method === "GET" && relPath === "plugins/focus/state") {
    const room = readNumericRoomQuery(options);
    return (signal ? client.getFocusState(room, signal) : client.getFocusState(room)) as Promise<T>;
  }
  if (method === "GET" && relPath === "plugins/focus/summary") {
    return (signal ? client.getFocusSummary(signal) : client.getFocusSummary()) as Promise<T>;
  }
  if (method === "PUT" && relPath === "plugins/focus/config") {
    return client.setFocusConfig(body as FocusConfigUpdate) as Promise<T>;
  }
  if (method === "POST" && relPath === "plugins/focus/frames") {
    return client.mutateFocusFrame(body as FocusFrameActionRequest) as Promise<T>;
  }
  if (method === "POST" && relPath === "plugins/focus/steps") {
    return client.mutateFocusStep(body as FocusStepMutationRequest) as Promise<T>;
  }
  if (method === "GET" && relPath === "plugins/health/summary") {
    return (signal ? client.getHealthPluginSummary(signal) : client.getHealthPluginSummary()) as Promise<T>;
  }
  if (method === "POST" && relPath === "plugins/health/config") {
    return client.updateHealthPluginConfig(body as HealthConfigUpdateRequest) as Promise<T>;
  }
  return Promise.reject(new Error(`Desktop host HTTP transport unavailable for ${method} /${relPath}`));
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
