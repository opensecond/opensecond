import type {
  BriefingsConfigUpdateRequest,
  BriefingsConfigView,
  BriefingsDigestGenerateRequest,
  BriefingsDigestResponse,
  BriefingsSummaryResponse,
} from "@opensecond/api-types";
import type { HostHttpClient } from "@opensecond/client-kernel";

/** Creates a typed, zero-I/O Briefings API client backed by the host-injected HTTP port. */
export function createBriefingsClient(http: HostHttpClient) {
  return {
    getSummary(signal?: AbortSignal): Promise<BriefingsSummaryResponse> {
      return signal
        ? http.get<BriefingsSummaryResponse>("/api/plugins/briefings/summary", { signal })
        : http.get<BriefingsSummaryResponse>("/api/plugins/briefings/summary");
    },
    updateConfig(request: BriefingsConfigUpdateRequest): Promise<BriefingsConfigView> {
      return http.post<BriefingsConfigView>("/api/plugins/briefings/config", request);
    },
    generateDigest(request: BriefingsDigestGenerateRequest): Promise<BriefingsDigestResponse> {
      return http.post<BriefingsDigestResponse>("/api/plugins/briefings/digests", request);
    },
  };
}

/** Typed Briefings API client returned by [`createBriefingsClient`]. */
export type BriefingsClient = ReturnType<typeof createBriefingsClient>;
