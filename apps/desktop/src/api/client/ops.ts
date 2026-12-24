import type {
  CreateOpsReportRequest,
  CreateOpsReportResponse,
  OpsConfigResponse,
  OpsConfigUpdateRequest,
  OpsReportListResponse,
  OpsReportPreviewResponse,
  UpdateOpsReportStatusRequest,
  UpdateOpsReportStatusResponse,
} from "../types.ts";
import type { ApiTransport } from "./transport.ts";

export function createOpsEndpoints(t: ApiTransport) {
  return {
    opsConfig(signal?: AbortSignal): Promise<OpsConfigResponse> {
      return t.get<OpsConfigResponse>("plugins/ops/config", undefined, signal);
    },

    setOpsConfig(body: OpsConfigUpdateRequest): Promise<OpsConfigResponse> {
      return t.put<OpsConfigResponse>("plugins/ops/config", body);
    },

    opsReportPreview(messageId: number, signal?: AbortSignal): Promise<OpsReportPreviewResponse> {
      return t.get<OpsReportPreviewResponse>(`plugins/ops/preview/${messageId}`, undefined, signal);
    },

    listOpsReports(query?: { limit?: number; messageId?: number }, signal?: AbortSignal): Promise<OpsReportListResponse> {
      return t.get<OpsReportListResponse>("plugins/ops/reports", query, signal);
    },

    reportMessageToOps(body: CreateOpsReportRequest): Promise<CreateOpsReportResponse> {
      return t.post<CreateOpsReportResponse>("plugins/ops/reports", body);
    },

    updateOpsReportStatus(reportId: number, body: UpdateOpsReportStatusRequest): Promise<UpdateOpsReportStatusResponse> {
      return t.patch<UpdateOpsReportStatusResponse>(`plugins/ops/reports/${reportId}`, body);
    },
  };
}

export type OpsEndpoints = ReturnType<typeof createOpsEndpoints>;
