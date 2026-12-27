// License: PolyForm-Noncommercial-1.0.0

import type {
  CreateOpsReportRequest,
  CreateOpsReportResponse,
  OpsConfigResponse,
  OpsConfigUpdateRequest,
  OpsReportListResponse,
  OpsReportPreviewResponse,
  UpdateOpsReportStatusRequest,
  UpdateOpsReportStatusResponse,
} from "@opensecond/api-types";
import type { Query } from "../fetch";
import type { OpenSecondHttp } from "../http";

/** Structural HTTP surface required by the Ops incident-reporting client helpers. */
export type OpsHttp = Pick<OpenSecondHttp, "get" | "post" | "put" | "patch">;

/** Optional query filters for listing Ops incident reports (`GET /api/plugins/ops/reports`). */
export interface OpsReportsQuery {
  limit?: number;
  messageId?: number;
}

/** Route for reading or updating the configured `#ops` destination room (`GET` / `PUT /api/plugins/ops/config`). */
export const OPS_CONFIG_PATH = "/api/plugins/ops/config";

/** Route for listing or submitting Ops incident reports (`GET` / `POST /api/plugins/ops/reports`). */
export const OPS_REPORTS_PATH = "/api/plugins/ops/reports";

/** Path helper for `GET /api/plugins/ops/preview/{message_id}`. */
export function opsPreviewPath(messageId: number): string {
  return `/api/plugins/ops/preview/${encodeURIComponent(String(messageId))}`;
}

/** Path helper for `PATCH /api/plugins/ops/reports/{report_id}`. */
export function opsReportPath(reportId: number): string {
  return `/api/plugins/ops/reports/${encodeURIComponent(String(reportId))}`;
}

function buildOpsReportsQuery(query?: OpsReportsQuery): Query | undefined {
  if (!query) return undefined;
  const params: Query = {};
  if (query.limit !== undefined) params.limit = query.limit;
  if (query.messageId !== undefined) params.messageId = query.messageId;
  return Object.keys(params).length > 0 ? params : undefined;
}

/** Creates a typed client facade bound to `http` covering all Ops incident-reporting endpoints. */
export function createOpsClient(http: OpsHttp) {
  return {
    config: (signal?: AbortSignal): Promise<OpsConfigResponse> =>
      http.get<OpsConfigResponse>(OPS_CONFIG_PATH, undefined, signal ? { signal } : undefined),
    setConfig: (body: OpsConfigUpdateRequest): Promise<OpsConfigResponse> => http.put<OpsConfigResponse>(OPS_CONFIG_PATH, body),
    preview: (messageId: number, signal?: AbortSignal): Promise<OpsReportPreviewResponse> =>
      http.get<OpsReportPreviewResponse>(opsPreviewPath(messageId), undefined, signal ? { signal } : undefined),
    listReports: (query?: OpsReportsQuery, signal?: AbortSignal): Promise<OpsReportListResponse> =>
      http.get<OpsReportListResponse>(OPS_REPORTS_PATH, buildOpsReportsQuery(query), signal ? { signal } : undefined),
    createReport: (body: CreateOpsReportRequest): Promise<CreateOpsReportResponse> =>
      http.post<CreateOpsReportResponse>(OPS_REPORTS_PATH, body),
    updateStatus: (reportId: number, body: UpdateOpsReportStatusRequest): Promise<UpdateOpsReportStatusResponse> =>
      http.patch<UpdateOpsReportStatusResponse>(opsReportPath(reportId), body),
  };
}

export type OpsClient = ReturnType<typeof createOpsClient>;
