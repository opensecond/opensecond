import { createSettingsClient } from "@opensecond/client-api/endpoints/settings";
import type {
  FactsPage,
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
} from "../types.ts";
import { toOpenSecondHttp } from "./httpAdapter.ts";
import type { ApiTransport } from "./transport.ts";
import { enc } from "./types.ts";

export function createMemoryEndpoints(t: ApiTransport) {
  const settings = createSettingsClient(toOpenSecondHttp(t));
  return {
    getMemorySummary(signal?: AbortSignal): Promise<MemorySummaryResponse> {
      return t.get<MemorySummaryResponse>("plugins/memory/summary", undefined, signal);
    },

    getMemoryProfile(params?: MemoryProfileQuery, signal?: AbortSignal): Promise<MemoryProfileResponse> {
      return t.get<MemoryProfileResponse>("plugins/memory/profile", params && { ...params }, signal && { signal });
    },

    updateMemoryConfig(request: MemoryConfigUpdateRequest): Promise<MemoryConfigView> {
      return t.post<MemoryConfigView>("plugins/memory/config", request);
    },

    searchMemoryRecall(request: MemoryRecallSearchRequest, signal?: AbortSignal): Promise<MemoryRecallSearchResponse> {
      return t.post<MemoryRecallSearchResponse>("plugins/memory/search", request, signal && { signal });
    },

    mutateMemoryCue(request: MemoryCueActionRequest): Promise<MemorySummaryResponse> {
      return t.post<MemorySummaryResponse>("plugins/memory/cues", request);
    },

    getMemoryObservations(query?: MemoryObservationsQuery, signal?: AbortSignal): Promise<MemoryObservationsResponse> {
      return t.get<MemoryObservationsResponse>("plugins/memory/observations", query && { ...query }, signal && { signal });
    },

    getMemoryGrounding(query?: MemoryGroundingQuery, signal?: AbortSignal): Promise<MemoryGroundingResponse> {
      return t.get<MemoryGroundingResponse>("plugins/memory/grounding", query && { ...query }, signal && { signal });
    },

    getMemoryRevisions(query?: MemoryRevisionsQuery, signal?: AbortSignal): Promise<MemoryRevisionsResponse> {
      return t.get<MemoryRevisionsResponse>("plugins/memory/revisions", query && { ...query }, signal && { signal });
    },

    resolveMemoryConflict(request: MemoryConflictResolveRequest): Promise<MemoryRevisionReceiptView> {
      return t.post<MemoryRevisionReceiptView>("plugins/memory/conflicts/resolve", request);
    },

    getMemoryGraph(query?: MemoryGraphQuery, signal?: AbortSignal): Promise<MemoryGraphResponse> {
      return t.get<MemoryGraphResponse>("plugins/memory/graph", query && { ...query }, signal && { signal });
    },

    upsertMemoryGraphLink(request: MemoryGraphLinkRequest): Promise<MemoryConceptLinkView> {
      return t.post<MemoryConceptLinkView>("plugins/memory/graph/links", request);
    },

    getMemoryRetention(query?: MemoryRetentionQuery, signal?: AbortSignal): Promise<MemoryRetentionResponse> {
      return t.get<MemoryRetentionResponse>("plugins/memory/retention", query && { ...query }, signal && { signal });
    },

    reviewMemoryRetention(itemId: string, request: MemoryRetentionReviewRequest): Promise<MemoryRetentionReviewResponse> {
      return t.post<MemoryRetentionReviewResponse>(`plugins/memory/retention/${enc(itemId)}/review`, request);
    },

    getFacts(queryOrSignal?: { spaceId?: number } | AbortSignal, maybeSignal?: AbortSignal): Promise<FactsPage> {
      const signal = queryOrSignal && "aborted" in queryOrSignal ? queryOrSignal : maybeSignal;
      const query = queryOrSignal && !("aborted" in queryOrSignal) ? queryOrSignal : undefined;
      return settings.getFacts(query, signal);
    },

    getFactForgetPreview: settings.getFactForgetPreview,

    async exportMemory(signal?: AbortSignal): Promise<ArrayBuffer> {
      return t.fetchBytes("/api/memory/export", signal);
    },
  };
}

export type MemoryEndpoints = ReturnType<typeof createMemoryEndpoints>;
