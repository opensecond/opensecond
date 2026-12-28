import type {
  PerceiveAnalyzeRequest,
  PerceiveAnalyzeResponse,
  PerceiveCalibrationReloadRequest,
  PerceiveCalibrationReloadResponse,
  PerceiveConfigUpdateRequest,
  PerceiveConfigView,
  PerceiveDecisionsQuery,
  PerceiveDecisionsResponse,
  PerceiveFeedbackRequest,
  PerceiveFeedbackResponse,
  PerceiveGrammarResponse,
  PerceiveProbeResponse,
  PerceiveSummaryResponse,
} from "@opensecond/api-types";
import type { HostHttpClient, HostHttpOptions, HostQueryValue } from "@opensecond/client-kernel";

function toDecisionsHttpOptions(query?: PerceiveDecisionsQuery, signal?: AbortSignal): HostHttpOptions | undefined {
  const params: Record<string, HostQueryValue> = {};
  if (query?.roomId !== undefined) {
    params.roomId = query.roomId;
  }
  if (query?.limit !== undefined) {
    params.limit = query.limit;
  }
  const hasParams = Object.keys(params).length > 0;
  if (!hasParams && !signal) {
    return undefined;
  }
  return {
    ...(hasParams ? { query: params } : {}),
    ...(signal ? { signal } : {}),
  };
}

/** Creates a typed, zero-I/O Perceive API client backed by the host-injected HTTP port. */
export function createPerceiveClient(http: HostHttpClient) {
  return {
    getSummary(signal?: AbortSignal): Promise<PerceiveSummaryResponse> {
      return signal
        ? http.get<PerceiveSummaryResponse>("/api/plugins/perceive/summary", { signal })
        : http.get<PerceiveSummaryResponse>("/api/plugins/perceive/summary");
    },
    updateConfig(request: PerceiveConfigUpdateRequest): Promise<PerceiveConfigView> {
      return http.post<PerceiveConfigView>("/api/plugins/perceive/config", request);
    },
    probe(signal?: AbortSignal): Promise<PerceiveProbeResponse> {
      return signal
        ? http.get<PerceiveProbeResponse>("/api/plugins/perceive/probe", { signal })
        : http.get<PerceiveProbeResponse>("/api/plugins/perceive/probe");
    },
    reloadCalibration(request: PerceiveCalibrationReloadRequest = {}): Promise<PerceiveCalibrationReloadResponse> {
      return http.post<PerceiveCalibrationReloadResponse>("/api/plugins/perceive/calibration/reload", request);
    },
    getDecisions(query?: PerceiveDecisionsQuery, signal?: AbortSignal): Promise<PerceiveDecisionsResponse> {
      const options = toDecisionsHttpOptions(query, signal);
      return options
        ? http.get<PerceiveDecisionsResponse>("/api/plugins/perceive/decisions", options)
        : http.get<PerceiveDecisionsResponse>("/api/plugins/perceive/decisions");
    },
    analyze(request: PerceiveAnalyzeRequest): Promise<PerceiveAnalyzeResponse> {
      return http.post<PerceiveAnalyzeResponse>("/api/plugins/perceive/analyze", request);
    },
    submitFeedback(request: PerceiveFeedbackRequest): Promise<PerceiveFeedbackResponse> {
      return http.post<PerceiveFeedbackResponse>("/api/plugins/perceive/feedback", request);
    },
    getGrammar(signal?: AbortSignal): Promise<PerceiveGrammarResponse> {
      return signal
        ? http.get<PerceiveGrammarResponse>("/api/plugins/perceive/grammar", { signal })
        : http.get<PerceiveGrammarResponse>("/api/plugins/perceive/grammar");
    },
  };
}

/** Typed Perceive API client returned by [`createPerceiveClient`]. */
export type PerceiveClient = ReturnType<typeof createPerceiveClient>;
