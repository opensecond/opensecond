import type {
  HealthConfigUpdateRequest,
  HealthConfigView,
  HealthPluginSummaryResponse,
  HealthSaved,
  HealthUpload,
} from "@opensecond/api-types";
import type { HostHttpClient } from "@opensecond/client-kernel";

/** Creates a typed, zero-I/O Health API client backed by the host-injected HTTP port. */
export function createHealthClient(http: HostHttpClient) {
  return {
    getSummary(signal?: AbortSignal): Promise<HealthPluginSummaryResponse> {
      return signal
        ? http.get<HealthPluginSummaryResponse>("/api/plugins/health/summary", { signal })
        : http.get<HealthPluginSummaryResponse>("/api/plugins/health/summary");
    },
    updateConfig(request: HealthConfigUpdateRequest): Promise<HealthConfigView> {
      return http.post<HealthConfigView>("/api/plugins/health/config", request);
    },
    uploadDaily(upload: HealthUpload): Promise<HealthSaved> {
      return http.post<HealthSaved>("/api/health", upload);
    },
  };
}

/** Typed Health API client returned by [`createHealthClient`]. */
export type HealthClient = ReturnType<typeof createHealthClient>;
