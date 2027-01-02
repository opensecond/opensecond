// License: PolyForm-Noncommercial-1.0.0

import { adaptClientHttpToAgentsHttp, createAgentsClient, type AgentsClient } from "@opensecond/ext-agents/api";
import type { SharedEndpointHttp } from "./httpAdapter.ts";

/** Builds the `@opensecond/ext-agents/api` client lazily so Agents HTTP helpers stay out of Entry JS. */
export function createDesktopAgentsApi(http: SharedEndpointHttp): AgentsClient {
  return createAgentsClient(adaptClientHttpToAgentsHttp(http));
}

export type DesktopAgentsApi = AgentsClient;
