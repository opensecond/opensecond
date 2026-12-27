import { createOpsClient } from "@opensecond/client-api/endpoints/ops";
import type { OpenSecondHttp } from "../http";

export function opsEndpoints(http: OpenSecondHttp) {
  return createOpsClient(http);
}
