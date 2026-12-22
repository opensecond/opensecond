import type { OpenSecondHttp } from "../http";
import type { CloudVmActionResponse, CloudVmSleepRequest, CloudVmWakeRequest, CloudVmsPage } from "../types";

export function cloudVmEndpoints(http: OpenSecondHttp) {
  return {
    list(signal?: AbortSignal): Promise<CloudVmsPage> {
      return http.get<CloudVmsPage>("/api/cloud/vms", undefined, { signal });
    },
    wake(id: string, request: CloudVmWakeRequest = {}): Promise<CloudVmActionResponse> {
      return http.post<CloudVmActionResponse>(`/api/cloud/vms/${encodeURIComponent(id)}/wake`, request);
    },
    sleep(id: string, request: CloudVmSleepRequest = {}): Promise<CloudVmActionResponse> {
      return http.post<CloudVmActionResponse>(`/api/cloud/vms/${encodeURIComponent(id)}/sleep`, request);
    },
  };
}
