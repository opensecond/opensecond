import type {
  WakeConfigUpdate,
  WakeConfigView,
  WakeFitApplyRequest,
  WakeFitApplyResponse,
  WakeFitResponse,
  WakeReceiptsResponse,
  WakeSummaryResponse,
  WakeWindowQuery,
} from "@opensecond/api-types";
import type { HostHttpClient, HostHttpOptions, HostQueryValue } from "@opensecond/client-kernel";

function toWakeHttpOptions(query?: WakeWindowQuery, signal?: AbortSignal): HostHttpOptions | undefined {
  const params: Record<string, HostQueryValue> = {};
  if (query?.days !== undefined) {
    params.days = query.days;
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

/** Creates a typed, zero-I/O Wake API client backed by the host-injected HTTP port. */
export function createWakeClient(http: HostHttpClient) {
  return {
    getSummary(query?: WakeWindowQuery, signal?: AbortSignal): Promise<WakeSummaryResponse> {
      const options = toWakeHttpOptions(query, signal);
      return options
        ? http.get<WakeSummaryResponse>("/api/plugins/wake/summary", options)
        : http.get<WakeSummaryResponse>("/api/plugins/wake/summary");
    },
    getReceipts(query?: WakeWindowQuery, signal?: AbortSignal): Promise<WakeReceiptsResponse> {
      const options = toWakeHttpOptions(query, signal);
      return options
        ? http.get<WakeReceiptsResponse>("/api/plugins/wake/receipts", options)
        : http.get<WakeReceiptsResponse>("/api/plugins/wake/receipts");
    },
    getFit(query?: WakeWindowQuery, signal?: AbortSignal): Promise<WakeFitResponse> {
      const options = toWakeHttpOptions(query, signal);
      return options ? http.get<WakeFitResponse>("/api/plugins/wake/fit", options) : http.get<WakeFitResponse>("/api/plugins/wake/fit");
    },
    applyFit(request: WakeFitApplyRequest = {}): Promise<WakeFitApplyResponse> {
      return http.post<WakeFitApplyResponse>("/api/plugins/wake/fit/apply", request);
    },
    updateConfig(request: WakeConfigUpdate): Promise<WakeConfigView> {
      return http.post<WakeConfigView>("/api/plugins/wake/config", request);
    },
  };
}

/** Typed Wake API client returned by [`createWakeClient`]. */
export type WakeClient = ReturnType<typeof createWakeClient>;
