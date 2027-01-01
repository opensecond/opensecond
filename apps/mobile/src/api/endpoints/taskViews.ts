import { adaptClientHttpToTasksHttp, createTasksEndpoints } from "@opensecond/ext-tasks/api";
import type { OpenSecondHttp } from "../http";

/** Filters, smart views and saved views over the Tasks list. */
export function taskViewEndpoints(http: OpenSecondHttp) {
  const client = createTasksEndpoints(adaptClientHttpToTasksHttp(http));
  return {
    /** POST /api/tasks/query: the tasks a filter keeps, sorted, how many in all, and each value's count. */
    query: client.query,
    /**
     * POST /api/tasks/parse: typed words read as a filter to offer, never applied on its own. `quick`: known words only, at
     * once; without it the assistant's model reads them, which can take ten seconds or so.
     */
    parse: client.parse,
    /** GET /api/task-views: the built-in views, then the saved ones by place, with their counts. */
    list: client.listViews,
    /** POST /api/task-views: saves a filter under a name; the view as saved. */
    save: client.createView,
    /** PATCH /api/task-views/{id}: renames, pins or unpins, or moves a saved view. 404 for a built-in one. */
    change: client.updateView,
    /** DELETE /api/task-views/{id}: drops a saved view. */
    drop: client.deleteView,
  };
}
