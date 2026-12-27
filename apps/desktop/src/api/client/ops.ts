import { createOpsClient } from "@opensecond/client-api/endpoints/ops";
import { toOpenSecondHttp } from "./httpAdapter.ts";
import type { ApiTransport } from "./transport.ts";

export function createOpsEndpoints(t: ApiTransport) {
  const ops = createOpsClient(toOpenSecondHttp(t));
  return {
    opsConfig: ops.config,
    setOpsConfig: ops.setConfig,
    opsReportPreview: ops.preview,
    listOpsReports: ops.listReports,
    reportMessageToOps: ops.createReport,
    updateOpsReportStatus: ops.updateStatus,
  };
}

export type OpsEndpoints = ReturnType<typeof createOpsEndpoints>;
