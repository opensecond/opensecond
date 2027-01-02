import { createThreadsClient, isUnsupportedThreadRoute } from "@opensecond/client-api/endpoints/threads";
import { adaptClientHttpToTasksHttp, updateThreadWork } from "@opensecond/ext-tasks/api";
import type { OpenSecondHttp } from "../http";
import type { UpdateThreadWorkRequest } from "../types";

export { isUnsupportedThreadRoute };

/** Canonical `/api/threads/*` endpoints converging rooms, work facets, and runner sessions. */
export function threadEndpoints(http: OpenSecondHttp) {
  const client = createThreadsClient(http);
  const tasksHttp = adaptClientHttpToTasksHttp(http);
  return {
    list: client.list,
    create: client.create,
    get: client.get,
    update: client.update,
    sendMessage: client.sendMessage,
    sendNow: client.sendNow,
    updateWork: (id: string | number, patch: UpdateThreadWorkRequest) => updateThreadWork(tasksHttp, id, patch),
    assign: client.assign,
    delegations: client.listDelegations,
    cancelDelegation: client.cancelDelegation,
  };
}
