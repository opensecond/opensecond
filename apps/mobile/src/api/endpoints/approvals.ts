import { createApprovalsClient } from "@opensecond/client-api/endpoints/approvals";
import type { OpenSecondHttp } from "../http";

export function approvalEndpoints(http: OpenSecondHttp) {
  const { list, get, decide, withdraw } = createApprovalsClient(http);
  return { list, get, decide, withdraw };
}
