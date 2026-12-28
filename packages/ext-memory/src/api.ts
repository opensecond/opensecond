import type {
  MemoryConceptLinkView,
  MemoryConfigUpdateRequest,
  MemoryConfigView,
  MemoryConflictResolveRequest,
  MemoryCueActionRequest,
  MemoryGraphLinkRequest,
  MemoryGraphQuery,
  MemoryGraphResponse,
  MemoryGroundingQuery,
  MemoryGroundingResponse,
  MemoryObservationsQuery,
  MemoryObservationsResponse,
  MemoryProfileQuery,
  MemoryProfileResponse,
  MemoryRecallSearchRequest,
  MemoryRecallSearchResponse,
  MemoryRetentionQuery,
  MemoryRetentionResponse,
  MemoryRetentionReviewRequest,
  MemoryRetentionReviewResponse,
  MemoryRevisionReceiptView,
  MemoryRevisionsQuery,
  MemoryRevisionsResponse,
  MemorySummaryResponse,
} from "@opensecond/api-types";
import type { HostHttpClient, HostHttpOptions, HostQueryValue } from "@opensecond/client-kernel";

function buildGetOptions(
  query: Readonly<Record<string, HostQueryValue>> | undefined,
  signal: AbortSignal | undefined,
): HostHttpOptions | undefined {
  let cleanQuery: Record<string, HostQueryValue> | undefined;
  if (query) {
    for (const [key, value] of Object.entries(query)) {
      if (value !== undefined) {
        if (!cleanQuery) {
          cleanQuery = {};
        }
        cleanQuery[key] = value;
      }
    }
  }
  if (!cleanQuery && !signal) {
    return undefined;
  }
  return {
    ...(cleanQuery ? { query: cleanQuery } : {}),
    ...(signal ? { signal } : {}),
  };
}

/** Creates a typed, zero-I/O Memory API client backed by the host-injected HTTP port. */
export function createMemoryClient(http: HostHttpClient) {
  return {
    getSummary(signal?: AbortSignal): Promise<MemorySummaryResponse> {
      return signal
        ? http.get<MemorySummaryResponse>("/api/plugins/memory/summary", { signal })
        : http.get<MemorySummaryResponse>("/api/plugins/memory/summary");
    },
    getProfile(params?: MemoryProfileQuery, signal?: AbortSignal): Promise<MemoryProfileResponse> {
      const options = buildGetOptions(params ? { ...params } : undefined, signal);
      return options
        ? http.get<MemoryProfileResponse>("/api/plugins/memory/profile", options)
        : http.get<MemoryProfileResponse>("/api/plugins/memory/profile");
    },
    updateConfig(request: MemoryConfigUpdateRequest): Promise<MemoryConfigView> {
      return http.post<MemoryConfigView>("/api/plugins/memory/config", request);
    },
    searchRecall(request: MemoryRecallSearchRequest, signal?: AbortSignal): Promise<MemoryRecallSearchResponse> {
      return signal
        ? http.post<MemoryRecallSearchResponse>("/api/plugins/memory/search", request, { signal })
        : http.post<MemoryRecallSearchResponse>("/api/plugins/memory/search", request);
    },
    mutateCue(request: MemoryCueActionRequest): Promise<MemorySummaryResponse> {
      return http.post<MemorySummaryResponse>("/api/plugins/memory/cues", request);
    },
    getObservations(query?: MemoryObservationsQuery, signal?: AbortSignal): Promise<MemoryObservationsResponse> {
      const options = buildGetOptions(query ? { ...query } : undefined, signal);
      return options
        ? http.get<MemoryObservationsResponse>("/api/plugins/memory/observations", options)
        : http.get<MemoryObservationsResponse>("/api/plugins/memory/observations");
    },
    getGrounding(query?: MemoryGroundingQuery, signal?: AbortSignal): Promise<MemoryGroundingResponse> {
      const options = buildGetOptions(query ? { ...query } : undefined, signal);
      return options
        ? http.get<MemoryGroundingResponse>("/api/plugins/memory/grounding", options)
        : http.get<MemoryGroundingResponse>("/api/plugins/memory/grounding");
    },
    getRevisions(query?: MemoryRevisionsQuery, signal?: AbortSignal): Promise<MemoryRevisionsResponse> {
      const options = buildGetOptions(query ? { ...query } : undefined, signal);
      return options
        ? http.get<MemoryRevisionsResponse>("/api/plugins/memory/revisions", options)
        : http.get<MemoryRevisionsResponse>("/api/plugins/memory/revisions");
    },
    resolveConflict(request: MemoryConflictResolveRequest): Promise<MemoryRevisionReceiptView> {
      return http.post<MemoryRevisionReceiptView>("/api/plugins/memory/conflicts/resolve", request);
    },
    getGraph(query?: MemoryGraphQuery, signal?: AbortSignal): Promise<MemoryGraphResponse> {
      const options = buildGetOptions(query ? { ...query } : undefined, signal);
      return options
        ? http.get<MemoryGraphResponse>("/api/plugins/memory/graph", options)
        : http.get<MemoryGraphResponse>("/api/plugins/memory/graph");
    },
    upsertGraphLink(request: MemoryGraphLinkRequest): Promise<MemoryConceptLinkView> {
      return http.post<MemoryConceptLinkView>("/api/plugins/memory/graph/links", request);
    },
    getRetention(query?: MemoryRetentionQuery, signal?: AbortSignal): Promise<MemoryRetentionResponse> {
      const options = buildGetOptions(query ? { ...query } : undefined, signal);
      return options
        ? http.get<MemoryRetentionResponse>("/api/plugins/memory/retention", options)
        : http.get<MemoryRetentionResponse>("/api/plugins/memory/retention");
    },
    reviewRetention(itemId: string, request: MemoryRetentionReviewRequest): Promise<MemoryRetentionReviewResponse> {
      return http.post<MemoryRetentionReviewResponse>(`/api/plugins/memory/retention/${encodeURIComponent(itemId)}/review`, request);
    },
  };
}

/** Typed Memory API client returned by [`createMemoryClient`]. */
export type MemoryClient = ReturnType<typeof createMemoryClient>;
