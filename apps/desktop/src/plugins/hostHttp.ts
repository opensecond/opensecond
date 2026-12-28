import type {
  BriefingsConfigUpdateRequest,
  BriefingsDigestGenerateRequest,
  DarkConfigUpdateRequest,
  FocusConfigUpdate,
  FocusFrameActionRequest,
  FocusStepMutationRequest,
  HealthConfigUpdateRequest,
  JisrConfigUpdateRequest,
  MemoryConfigUpdateRequest,
  MemoryConflictResolveRequest,
  MemoryCueActionRequest,
  MemoryGraphLinkRequest,
  MemoryRecallSearchRequest,
  MemoryRetentionReviewRequest,
  PerceiveAnalyzeRequest,
  PerceiveConfigUpdateRequest,
  PerceiveFeedbackRequest,
  WakeConfigUpdate,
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
  const query = options?.query;
  const unavailable = () => Promise.reject(new Error(`Desktop host HTTP transport unavailable for ${method} /${relPath}`));

  // Focus
  if (method === "GET" && relPath === "plugins/focus/state") {
    if (typeof client.getFocusState !== "function") return unavailable();
    const room = readNumericRoomQuery(options);
    return (signal ? client.getFocusState(room, signal) : client.getFocusState(room)) as Promise<T>;
  }
  if (method === "GET" && relPath === "plugins/focus/summary") {
    if (typeof client.getFocusSummary !== "function") return unavailable();
    return (signal ? client.getFocusSummary(signal) : client.getFocusSummary()) as Promise<T>;
  }
  if (method === "PUT" && relPath === "plugins/focus/config") {
    if (typeof client.setFocusConfig !== "function") return unavailable();
    return client.setFocusConfig(body as FocusConfigUpdate) as Promise<T>;
  }
  if (method === "POST" && relPath === "plugins/focus/frames") {
    if (typeof client.mutateFocusFrame !== "function") return unavailable();
    return client.mutateFocusFrame(body as FocusFrameActionRequest) as Promise<T>;
  }
  if (method === "POST" && relPath === "plugins/focus/steps") {
    if (typeof client.mutateFocusStep !== "function") return unavailable();
    return client.mutateFocusStep(body as FocusStepMutationRequest) as Promise<T>;
  }

  // Health
  if (method === "GET" && relPath === "plugins/health/summary") {
    if (typeof client.getHealthPluginSummary !== "function") return unavailable();
    return (signal ? client.getHealthPluginSummary(signal) : client.getHealthPluginSummary()) as Promise<T>;
  }
  if (method === "POST" && relPath === "plugins/health/config") {
    if (typeof client.updateHealthPluginConfig !== "function") return unavailable();
    return client.updateHealthPluginConfig(body as HealthConfigUpdateRequest) as Promise<T>;
  }

  // Briefings
  if (method === "GET" && relPath === "plugins/briefings/summary") {
    if (typeof client.getBriefingsSummary !== "function") return unavailable();
    return (signal ? client.getBriefingsSummary(signal) : client.getBriefingsSummary()) as Promise<T>;
  }
  if (method === "POST" && relPath === "plugins/briefings/config") {
    if (typeof client.updateBriefingsConfig !== "function") return unavailable();
    return client.updateBriefingsConfig(body as BriefingsConfigUpdateRequest) as Promise<T>;
  }
  if (method === "POST" && relPath === "plugins/briefings/digests") {
    if (typeof client.generateBriefingsDigest !== "function") return unavailable();
    return client.generateBriefingsDigest(body as BriefingsDigestGenerateRequest) as Promise<T>;
  }

  // Memory
  if (method === "GET" && relPath === "plugins/memory/summary") {
    if (typeof client.getMemorySummary !== "function") return unavailable();
    return (signal ? client.getMemorySummary(signal) : client.getMemorySummary()) as Promise<T>;
  }
  if (method === "GET" && relPath === "plugins/memory/profile") {
    if (typeof client.getMemoryProfile !== "function") return unavailable();
    if (query && signal) return client.getMemoryProfile(query, signal) as Promise<T>;
    if (query) return client.getMemoryProfile(query) as Promise<T>;
    if (signal) return client.getMemoryProfile(undefined, signal) as Promise<T>;
    return client.getMemoryProfile() as Promise<T>;
  }
  if (method === "POST" && relPath === "plugins/memory/config") {
    if (typeof client.updateMemoryConfig !== "function") return unavailable();
    return client.updateMemoryConfig(body as MemoryConfigUpdateRequest) as Promise<T>;
  }
  if (method === "POST" && relPath === "plugins/memory/search") {
    if (typeof client.searchMemoryRecall !== "function") return unavailable();
    return (
      signal
        ? client.searchMemoryRecall(body as MemoryRecallSearchRequest, signal)
        : client.searchMemoryRecall(body as MemoryRecallSearchRequest)
    ) as Promise<T>;
  }
  if (method === "POST" && relPath === "plugins/memory/cues") {
    if (typeof client.mutateMemoryCue !== "function") return unavailable();
    return client.mutateMemoryCue(body as MemoryCueActionRequest) as Promise<T>;
  }
  if (method === "GET" && relPath === "plugins/memory/observations") {
    if (typeof client.getMemoryObservations !== "function") return unavailable();
    if (query && signal) return client.getMemoryObservations(query, signal) as Promise<T>;
    if (query) return client.getMemoryObservations(query) as Promise<T>;
    if (signal) return client.getMemoryObservations(undefined, signal) as Promise<T>;
    return client.getMemoryObservations() as Promise<T>;
  }
  if (method === "GET" && relPath === "plugins/memory/grounding") {
    if (typeof client.getMemoryGrounding !== "function") return unavailable();
    if (query && signal) return client.getMemoryGrounding(query, signal) as Promise<T>;
    if (query) return client.getMemoryGrounding(query) as Promise<T>;
    if (signal) return client.getMemoryGrounding(undefined, signal) as Promise<T>;
    return client.getMemoryGrounding() as Promise<T>;
  }
  if (method === "GET" && relPath === "plugins/memory/revisions") {
    if (typeof client.getMemoryRevisions !== "function") return unavailable();
    if (query && signal) return client.getMemoryRevisions(query, signal) as Promise<T>;
    if (query) return client.getMemoryRevisions(query) as Promise<T>;
    if (signal) return client.getMemoryRevisions(undefined, signal) as Promise<T>;
    return client.getMemoryRevisions() as Promise<T>;
  }
  if (method === "POST" && relPath === "plugins/memory/conflicts/resolve") {
    if (typeof client.resolveMemoryConflict !== "function") return unavailable();
    return client.resolveMemoryConflict(body as MemoryConflictResolveRequest) as Promise<T>;
  }
  if (method === "GET" && relPath === "plugins/memory/graph") {
    if (typeof client.getMemoryGraph !== "function") return unavailable();
    if (query && signal) return client.getMemoryGraph(query, signal) as Promise<T>;
    if (query) return client.getMemoryGraph(query) as Promise<T>;
    if (signal) return client.getMemoryGraph(undefined, signal) as Promise<T>;
    return client.getMemoryGraph() as Promise<T>;
  }
  if (method === "POST" && relPath === "plugins/memory/graph/links") {
    if (typeof client.upsertMemoryGraphLink !== "function") return unavailable();
    return client.upsertMemoryGraphLink(body as MemoryGraphLinkRequest) as Promise<T>;
  }
  if (method === "GET" && relPath === "plugins/memory/retention") {
    if (typeof client.getMemoryRetention !== "function") return unavailable();
    if (query && signal) return client.getMemoryRetention(query, signal) as Promise<T>;
    if (query) return client.getMemoryRetention(query) as Promise<T>;
    if (signal) return client.getMemoryRetention(undefined, signal) as Promise<T>;
    return client.getMemoryRetention() as Promise<T>;
  }
  if (method === "POST") {
    const retentionReviewMatch = /^plugins\/memory\/retention\/([^/]+)\/review$/.exec(relPath);
    if (retentionReviewMatch?.[1]) {
      if (typeof client.reviewMemoryRetention !== "function") return unavailable();
      let itemId = retentionReviewMatch[1];
      try {
        itemId = decodeURIComponent(itemId);
      } catch {
        // Keep raw segment if percent-decoding fails.
      }
      return client.reviewMemoryRetention(itemId, body as MemoryRetentionReviewRequest) as Promise<T>;
    }
  }

  // Perceive
  if (method === "GET" && relPath === "plugins/perceive/summary") {
    if (typeof client.getPerceivePluginSummary !== "function") return unavailable();
    return (signal ? client.getPerceivePluginSummary(signal) : client.getPerceivePluginSummary()) as Promise<T>;
  }
  if (method === "POST" && relPath === "plugins/perceive/config") {
    if (typeof client.updatePerceivePluginConfig !== "function") return unavailable();
    return client.updatePerceivePluginConfig(body as PerceiveConfigUpdateRequest) as Promise<T>;
  }
  if (method === "GET" && relPath === "plugins/perceive/probe") {
    if (typeof client.probePerceivePlugin !== "function") return unavailable();
    return (signal ? client.probePerceivePlugin(signal) : client.probePerceivePlugin()) as Promise<T>;
  }
  if (method === "POST" && relPath === "plugins/perceive/calibration/reload") {
    if (typeof client.reloadPerceiveCalibration !== "function") return unavailable();
    return client.reloadPerceiveCalibration(body ?? {}) as Promise<T>;
  }
  if (method === "GET" && relPath === "plugins/perceive/decisions") {
    if (typeof client.getPerceiveDecisions !== "function") return unavailable();
    if (query && signal) return client.getPerceiveDecisions(query, signal) as Promise<T>;
    if (query) return client.getPerceiveDecisions(query) as Promise<T>;
    if (signal) return client.getPerceiveDecisions(undefined, signal) as Promise<T>;
    return client.getPerceiveDecisions() as Promise<T>;
  }
  if (method === "POST" && relPath === "plugins/perceive/analyze") {
    if (typeof client.analyzePerceive !== "function") return unavailable();
    return client.analyzePerceive(body as PerceiveAnalyzeRequest) as Promise<T>;
  }
  if (method === "POST" && relPath === "plugins/perceive/feedback") {
    if (typeof client.submitPerceiveFeedback !== "function") return unavailable();
    return client.submitPerceiveFeedback(body as PerceiveFeedbackRequest) as Promise<T>;
  }
  if (method === "GET" && relPath === "plugins/perceive/grammar") {
    if (typeof client.getPerceiveGrammar !== "function") return unavailable();
    return (signal ? client.getPerceiveGrammar(signal) : client.getPerceiveGrammar()) as Promise<T>;
  }

  // Wake
  if (method === "GET" && relPath === "plugins/wake/summary") {
    if (typeof client.getWakeSummary !== "function") return unavailable();
    if (query && signal) return client.getWakeSummary(query, signal) as Promise<T>;
    if (query) return client.getWakeSummary(query) as Promise<T>;
    if (signal) return client.getWakeSummary(undefined, signal) as Promise<T>;
    return client.getWakeSummary() as Promise<T>;
  }
  if (method === "GET" && relPath === "plugins/wake/receipts") {
    if (typeof client.getWakeReceipts !== "function") return unavailable();
    if (query && signal) return client.getWakeReceipts(query, signal) as Promise<T>;
    if (query) return client.getWakeReceipts(query) as Promise<T>;
    if (signal) return client.getWakeReceipts(undefined, signal) as Promise<T>;
    return client.getWakeReceipts() as Promise<T>;
  }
  if (method === "GET" && relPath === "plugins/wake/fit") {
    if (typeof client.getWakeFit !== "function") return unavailable();
    if (query && signal) return client.getWakeFit(query, signal) as Promise<T>;
    if (query) return client.getWakeFit(query) as Promise<T>;
    if (signal) return client.getWakeFit(undefined, signal) as Promise<T>;
    return client.getWakeFit() as Promise<T>;
  }
  if (method === "POST" && relPath === "plugins/wake/fit/apply") {
    if (typeof client.applyWakeFit !== "function") return unavailable();
    return client.applyWakeFit(body ?? {}) as Promise<T>;
  }
  if (method === "POST" && relPath === "plugins/wake/config") {
    if (typeof client.updateWakeConfig !== "function") return unavailable();
    return client.updateWakeConfig(body as WakeConfigUpdate) as Promise<T>;
  }

  // Jisr
  if (method === "GET" && relPath === "plugins/jisr/status") {
    if (typeof client.getJisrPluginStatus !== "function") return unavailable();
    return (signal ? client.getJisrPluginStatus(signal) : client.getJisrPluginStatus()) as Promise<T>;
  }
  if (method === "POST" && relPath === "plugins/jisr/config") {
    if (typeof client.updateJisrPluginConfig !== "function") return unavailable();
    return client.updateJisrPluginConfig(body as JisrConfigUpdateRequest) as Promise<T>;
  }

  // Dark
  if (method === "GET" && relPath === "plugins/dark/summary") {
    if (typeof client.getDarkPluginSummary !== "function") return unavailable();
    return (signal ? client.getDarkPluginSummary(signal) : client.getDarkPluginSummary()) as Promise<T>;
  }
  if (method === "POST" && relPath === "plugins/dark/config") {
    if (typeof client.updateDarkPluginConfig !== "function") return unavailable();
    return client.updateDarkPluginConfig(body as DarkConfigUpdateRequest) as Promise<T>;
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
