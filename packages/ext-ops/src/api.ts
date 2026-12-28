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
import type { HostHttpClient, HostHttpOptions, HostQueryValue } from "@opensecond/client-kernel";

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

/** Optional query filters for listing Ops incident reports (`GET /api/plugins/ops/reports`). */
export interface OpsReportsQuery {
  readonly limit?: number;
  readonly messageId?: number;
}

/** Optional per-request transport overrides accepted by mutating Ops endpoints. */
export type OpsRequestOptions = Pick<HostHttpOptions, "signal" | "timeoutMs">;

function buildOpsReportsQuery(query?: OpsReportsQuery): Readonly<Record<string, HostQueryValue>> | undefined {
  if (!query) return undefined;
  const params: Record<string, HostQueryValue> = {};
  if (query.limit !== undefined) params.limit = query.limit;
  if (query.messageId !== undefined) params.messageId = query.messageId;
  return Object.keys(params).length > 0 ? params : undefined;
}

/** Creates a typed, zero-I/O Ops extension API client backed by the host-injected HTTP port. */
export function createOpsExtensionClient(http: HostHttpClient) {
  return {
    getConfig(signal?: AbortSignal): Promise<OpsConfigResponse> {
      return signal ? http.get<OpsConfigResponse>(OPS_CONFIG_PATH, { signal }) : http.get<OpsConfigResponse>(OPS_CONFIG_PATH);
    },
    setConfig(request: OpsConfigUpdateRequest, options?: OpsRequestOptions): Promise<OpsConfigResponse> {
      return options
        ? http.put<OpsConfigResponse>(OPS_CONFIG_PATH, request, options)
        : http.put<OpsConfigResponse>(OPS_CONFIG_PATH, request);
    },
    listReports(query?: OpsReportsQuery, signal?: AbortSignal): Promise<OpsReportListResponse> {
      const params = buildOpsReportsQuery(query);
      if (params && signal) {
        return http.get<OpsReportListResponse>(OPS_REPORTS_PATH, { query: params, signal });
      }
      if (params) {
        return http.get<OpsReportListResponse>(OPS_REPORTS_PATH, { query: params });
      }
      if (signal) {
        return http.get<OpsReportListResponse>(OPS_REPORTS_PATH, { signal });
      }
      return http.get<OpsReportListResponse>(OPS_REPORTS_PATH);
    },
    previewReport(messageId: number, signal?: AbortSignal): Promise<OpsReportPreviewResponse> {
      const path = opsPreviewPath(messageId);
      return signal ? http.get<OpsReportPreviewResponse>(path, { signal }) : http.get<OpsReportPreviewResponse>(path);
    },
    createReport(request: CreateOpsReportRequest, options?: OpsRequestOptions): Promise<CreateOpsReportResponse> {
      return options
        ? http.post<CreateOpsReportResponse>(OPS_REPORTS_PATH, request, options)
        : http.post<CreateOpsReportResponse>(OPS_REPORTS_PATH, request);
    },
    updateReportStatus(
      reportId: number,
      request: UpdateOpsReportStatusRequest,
      options?: OpsRequestOptions,
    ): Promise<UpdateOpsReportStatusResponse> {
      const path = opsReportPath(reportId);
      return options
        ? http.patch<UpdateOpsReportStatusResponse>(path, request, options)
        : http.patch<UpdateOpsReportStatusResponse>(path, request);
    },
  };
}

/** Typed Ops extension API client returned by [`createOpsExtensionClient`]. */
export type OpsExtensionClient = ReturnType<typeof createOpsExtensionClient>;
