// License: PolyForm-Noncommercial-1.0.0

import { createWorkItemsClient, type WorkItemsClient } from "@opensecond/client-api/workItems";
import { toOpenSecondHttp } from "./httpAdapter.ts";
import type { ApiTransport } from "./transport.ts";

export interface WorkItemsEndpoints {
  /** Typed client covering all work-item lifecycle endpoints (`/api/issues/board`, `/api/threads/{id}/work/*`). */
  workItems: WorkItemsClient;
}

/** Attaches the shared `@opensecond/client-api` work-item lifecycle client onto `OpenSecondApiClient`. */
export function createWorkItemsEndpoints(t: ApiTransport): WorkItemsEndpoints {
  return {
    workItems: createWorkItemsClient(toOpenSecondHttp(t)),
  };
}
