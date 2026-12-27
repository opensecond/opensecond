import { createIssuesClient } from "@opensecond/client-api/endpoints/issues";
import type { OpenSecondHttp } from "../http";

/** Space `# issues` tracker endpoints: idempotent channel creation, duplicate check, tracking, and resolution. */
export function issueEndpoints(http: OpenSecondHttp) {
  return createIssuesClient(http);
}
