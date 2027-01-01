import { adaptClientHttpToTasksHttp, createTasksEndpoints } from "@opensecond/ext-tasks/api";
import type { OpenSecondHttp } from "../http";

export function taskEndpoints(http: OpenSecondHttp) {
  const client = createTasksEndpoints(adaptClientHttpToTasksHttp(http));
  return {
    /**
     * Tasks from the whole list, done and archived ones too, newest first.
     * Kept on `/api/tasks` until `/api/threads` supports `owner`, `project`, `area`, `closed`, and `doneAt`.
     */
    list: client.list,
    /** Legacy compatibility fallback for servers lacking `GET /api/threads/{id}`. */
    get: client.get,
    /** Renames a task via canonical `PATCH /api/threads/{roomId|task:<id>}`, falling back to `PATCH /api/tasks/{id}` on older servers. */
    rename: client.rename,
    /** Sends a reply via canonical `POST /api/threads/{roomId|task:<id>}/messages`, falling back to `POST /api/tasks/{id}/message` on older servers. */
    message: client.message,
  };
}
