// License: PolyForm-Noncommercial-1.0.0

import type { WorkItemsClient } from "@opensecond/ext-tasks/api";
import { loadTasksDomainApi } from "./tasksApiLazy.ts";
import type { ApiTransport } from "./transport.ts";

export interface WorkItemsEndpoints {
  /** Typed client covering all work-item lifecycle endpoints (`/api/issues/board`, `/api/threads/{id}/work/*`). */
  workItems: WorkItemsClient;
}

/** Attaches the lazily loaded `@opensecond/ext-tasks` work-item lifecycle client onto `OpenSecondApiClient`. */
export function createWorkItemsEndpoints(t: ApiTransport): WorkItemsEndpoints {
  const call =
    <K extends keyof WorkItemsClient>(key: K) =>
    async (...args: Parameters<WorkItemsClient[K]>): Promise<Awaited<ReturnType<WorkItemsClient[K]>>> => {
      const api = await loadTasksDomainApi(t);
      return (api.workItems[key] as (...a: unknown[]) => unknown)(...args) as Awaited<ReturnType<WorkItemsClient[K]>>;
    };

  return {
    workItems: {
      getBoard: call("getBoard"),
      getThread: call("getThread"),
      transitionStage: call("transitionStage"),
      accept: call("accept"),
      addCheck: call("addCheck"),
      updateCheck: call("updateCheck"),
      deleteCheck: call("deleteCheck"),
      upsertAssignment: call("upsertAssignment"),
      removeAssignment: call("removeAssignment"),
      addRelation: call("addRelation"),
      removeRelation: call("removeRelation"),
      revertBeforeShip: call("revertBeforeShip"),
      linkPr: call("linkPr"),
      recordBuildProvenance: call("recordBuildProvenance"),
    },
  };
}
