// License: PolyForm-Noncommercial-1.0.0

import { toOpenSecondHttp } from "./httpAdapter.ts";
import type { DesktopTasksApi } from "./tasksApiRuntime.ts";
import type { ApiTransport } from "./transport.ts";

const apiByTransport = new WeakMap<ApiTransport, Promise<DesktopTasksApi>>();

/** Lazily loads `@opensecond/ext-tasks/api` once per transport so Tasks endpoints stay out of Entry JS. */
export function loadTasksDomainApi(t: ApiTransport): Promise<DesktopTasksApi> {
  let pending = apiByTransport.get(t);
  if (!pending) {
    pending = import("./tasksApiRuntime.ts").then(({ createDesktopTasksApi }) => createDesktopTasksApi(toOpenSecondHttp(t)));
    apiByTransport.set(t, pending);
  }
  return pending;
}
