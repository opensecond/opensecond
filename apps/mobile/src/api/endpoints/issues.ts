import { adaptClientHttpToTasksHttp, createIssuesEndpoints } from "@opensecond/ext-tasks/api";
import type { OpenSecondHttp } from "../http";

/** Space `# issues` tracker endpoints: idempotent channel creation, duplicate check, tracking, and resolution. */
export function issueEndpoints(http: OpenSecondHttp) {
  return createIssuesEndpoints(adaptClientHttpToTasksHttp(http));
}
