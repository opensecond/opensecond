import type { OpenSecondHttp } from "../http";
import type {
  CreateOpsReportRequest,
  CreateOpsReportResponse,
  OpsConfigResponse,
  OpsConfigUpdateRequest,
  OpsReportListResponse,
  OpsReportPreviewResponse,
  UpdateOpsReportStatusRequest,
  UpdateOpsReportStatusResponse,
} from "../types";

export function opsEndpoints(http: OpenSecondHttp) {
  return {
    config(signal?: AbortSignal): Promise<OpsConfigResponse> {
      return http.get<OpsConfigResponse>("/api/plugins/ops/config", undefined, { signal });
    },
    setConfig(body: OpsConfigUpdateRequest): Promise<OpsConfigResponse> {
      return http.put<OpsConfigResponse>("/api/plugins/ops/config", body);
    },
    preview(messageId: number, signal?: AbortSignal): Promise<OpsReportPreviewResponse> {
      return http.get<OpsReportPreviewResponse>(`/api/plugins/ops/preview/${messageId}`, undefined, { signal });
    },
    listReports(query?: { limit?: number; messageId?: number }, signal?: AbortSignal): Promise<OpsReportListResponse> {
      return http.get<OpsReportListResponse>("/api/plugins/ops/reports", query, { signal });
    },
    createReport(body: CreateOpsReportRequest): Promise<CreateOpsReportResponse> {
      return http.post<CreateOpsReportResponse>("/api/plugins/ops/reports", body);
    },
    updateStatus(reportId: number, body: UpdateOpsReportStatusRequest): Promise<UpdateOpsReportStatusResponse> {
      return http.patch<UpdateOpsReportStatusResponse>(`/api/plugins/ops/reports/${reportId}`, body);
    },
  };
}
