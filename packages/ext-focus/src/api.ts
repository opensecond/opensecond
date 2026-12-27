import type {
  FocusConfigUpdate,
  FocusConfigView,
  FocusFrameActionRequest,
  FocusRoomStateResponse,
  FocusStepMutationRequest,
  FocusSummaryResponse,
} from "@opensecond/api-types";
import type { HostHttpClient } from "@opensecond/client-kernel/host";

/** Creates a typed HTTP client for `/api/plugins/focus/*` backed by a host-injected [`HostHttpClient`]. */
export function createFocusClient(http: HostHttpClient) {
  return {
    getState(room = 1, signal?: AbortSignal): Promise<FocusRoomStateResponse> {
      return http.get<FocusRoomStateResponse>("/api/plugins/focus/state", signal ? { query: { room }, signal } : { query: { room } });
    },

    getSummary(signal?: AbortSignal): Promise<FocusSummaryResponse> {
      return signal
        ? http.get<FocusSummaryResponse>("/api/plugins/focus/summary", { signal })
        : http.get<FocusSummaryResponse>("/api/plugins/focus/summary");
    },

    getConfig(signal?: AbortSignal): Promise<FocusConfigView> {
      return signal
        ? http.get<FocusConfigView>("/api/plugins/focus/config", { signal })
        : http.get<FocusConfigView>("/api/plugins/focus/config");
    },

    setConfig(update: FocusConfigUpdate): Promise<FocusConfigView> {
      return http.put<FocusConfigView>("/api/plugins/focus/config", update);
    },

    mutateFrame(request: FocusFrameActionRequest): Promise<FocusRoomStateResponse> {
      return http.post<FocusRoomStateResponse>("/api/plugins/focus/frames", request);
    },

    mutateStep(request: FocusStepMutationRequest): Promise<FocusRoomStateResponse> {
      return http.post<FocusRoomStateResponse>("/api/plugins/focus/steps", request);
    },
  };
}

/** Typed client interface returned by [`createFocusClient`]. */
export type FocusClient = ReturnType<typeof createFocusClient>;
