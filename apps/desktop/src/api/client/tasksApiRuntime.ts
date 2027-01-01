// License: PolyForm-Noncommercial-1.0.0

import {
  adaptClientHttpToTasksHttp,
  createGoalsAndProjectsEndpoints,
  createIssuesEndpoints,
  createTasksEndpoints,
  createWorkItemsEndpoints,
} from "@opensecond/ext-tasks/api";
import type { SharedEndpointHttp } from "./httpAdapter.ts";

/** Builds the subset of `@opensecond/ext-tasks/api` clients used by Desktop, enabling static tree-shaking. */
export function createDesktopTasksApi(http: SharedEndpointHttp) {
  const tasksHttp = adaptClientHttpToTasksHttp(http);
  const tasks = createTasksEndpoints(tasksHttp);
  return {
    tasks,
    issues: createIssuesEndpoints(tasksHttp),
    workItems: createWorkItemsEndpoints(tasksHttp),
    goals: createGoalsAndProjectsEndpoints(tasksHttp),
    settleProposal: tasks.settleProposal,
    updateThreadWork: tasks.updateThreadWork,
  };
}

export type DesktopTasksApi = ReturnType<typeof createDesktopTasksApi>;
