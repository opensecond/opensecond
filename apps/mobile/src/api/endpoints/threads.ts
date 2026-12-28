import { createThreadsClient, isUnsupportedThreadRoute } from "@opensecond/client-api/endpoints/threads";
import type { OpenSecondHttp } from "../http";

export { isUnsupportedThreadRoute };

/** Canonical `/api/threads/*` endpoints converging rooms, work facets, and runner sessions. */
export function threadEndpoints(http: OpenSecondHttp) {
  const client = createThreadsClient(http);
  return {
    list: client.list,
    create: client.create,
    get: client.get,
    update: client.update,
    sendMessage: client.sendMessage,
    sendNow: client.sendNow,
    updateWork: client.updateWork,
    assign: client.assign,
    delegations: client.listDelegations,
    cancelDelegation: client.cancelDelegation,
  };
}
