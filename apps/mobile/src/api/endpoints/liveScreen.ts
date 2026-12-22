import type { OpenSecondHttp } from "../http";
import type {
  CloseScreenSessionResponse,
  CreateScreenSessionRequest,
  CreateScreenSessionResponse,
  ScreenControlActionRequest,
  ScreenControlActionResponse,
  ScreenSessionsPage,
  ScreenSignalRequest,
  ScreenSignalResponse,
} from "../types";

export function liveScreenEndpoints(http: OpenSecondHttp) {
  return {
    list(signal?: AbortSignal): Promise<ScreenSessionsPage> {
      return http.get<ScreenSessionsPage>("/api/screen/sessions", undefined, { signal });
    },
    create(request: CreateScreenSessionRequest): Promise<CreateScreenSessionResponse> {
      return http.post<CreateScreenSessionResponse>("/api/screen/sessions", request);
    },
    signal(id: string, request: ScreenSignalRequest): Promise<ScreenSignalResponse> {
      return http.post<ScreenSignalResponse>(`/api/screen/sessions/${encodeURIComponent(id)}/signal`, request);
    },
    takeover(id: string, request: ScreenControlActionRequest): Promise<ScreenControlActionResponse> {
      return http.post<ScreenControlActionResponse>(`/api/screen/sessions/${encodeURIComponent(id)}/takeover`, request);
    },
    handback(id: string, request: ScreenControlActionRequest): Promise<ScreenControlActionResponse> {
      return http.post<ScreenControlActionResponse>(`/api/screen/sessions/${encodeURIComponent(id)}/handback`, request);
    },
    close(id: string): Promise<CloseScreenSessionResponse> {
      return http.delete<CloseScreenSessionResponse>(`/api/screen/sessions/${encodeURIComponent(id)}`);
    },
  };
}
