import type { JisrConfigUpdateRequest, JisrConfigView, JisrStatusResponse } from "@opensecond/api-types";
import type { HostHttpClient } from "@opensecond/client-kernel";

/** Creates a typed, zero-I/O Jisr API client backed by the host-injected HTTP port. */
export function createJisrClient(http: HostHttpClient) {
  return {
    getStatus(signal?: AbortSignal): Promise<JisrStatusResponse> {
      return signal
        ? http.get<JisrStatusResponse>("/api/plugins/jisr/status", { signal })
        : http.get<JisrStatusResponse>("/api/plugins/jisr/status");
    },
    updateConfig(request: JisrConfigUpdateRequest): Promise<JisrConfigView> {
      return http.post<JisrConfigView>("/api/plugins/jisr/config", request);
    },
  };
}

/** Typed Jisr API client returned by [`createJisrClient`]. */
export type JisrClient = ReturnType<typeof createJisrClient>;
