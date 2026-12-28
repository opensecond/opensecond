import type { DarkConfigUpdateRequest, DarkConfigView, DarkSummaryResponse } from "@opensecond/api-types";
import type { HostHttpClient } from "@opensecond/client-kernel";

/** Creates a typed, zero-I/O Dark Room API client backed by the host-injected HTTP port. */
export function createDarkClient(http: HostHttpClient) {
  return {
    getSummary(signal?: AbortSignal): Promise<DarkSummaryResponse> {
      return signal
        ? http.get<DarkSummaryResponse>("/api/plugins/dark/summary", { signal })
        : http.get<DarkSummaryResponse>("/api/plugins/dark/summary");
    },
    updateConfig(request: DarkConfigUpdateRequest): Promise<DarkConfigView> {
      return http.post<DarkConfigView>("/api/plugins/dark/config", request);
    },
  };
}

/** Typed Dark Room API client returned by [`createDarkClient`]. */
export type DarkClient = ReturnType<typeof createDarkClient>;
