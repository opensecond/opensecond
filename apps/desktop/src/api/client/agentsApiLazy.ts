// License: PolyForm-Noncommercial-1.0.0

import { toOpenSecondHttp } from "./httpAdapter.ts";
import type { DesktopAgentsApi } from "./agentsApiRuntime.ts";
import type { ApiTransport } from "./transport.ts";

const apiByTransport = new WeakMap<ApiTransport, Promise<DesktopAgentsApi>>();

/** Lazily loads `@opensecond/ext-agents/api` once per transport so Agents endpoints stay out of Entry JS. */
export function loadAgentsDomainApi(t: ApiTransport): Promise<DesktopAgentsApi> {
  let pending = apiByTransport.get(t);
  if (!pending) {
    pending = import("./agentsApiRuntime.ts").then(({ createDesktopAgentsApi }) => createDesktopAgentsApi(toOpenSecondHttp(t)));
    apiByTransport.set(t, pending);
  }
  return pending;
}
