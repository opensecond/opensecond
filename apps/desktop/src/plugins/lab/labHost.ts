// License: PolyForm-Noncommercial-1.0.0

import { createLabClient, type LabApiClient } from "@opensecond/ext-lab/api";
import type { OpenSecondApiClient } from "@/api/client.ts";
import { getDesktopHostHttpForClient } from "@/plugins/hostHttp.ts";

/** Adapts Desktop's `OpenSecondApiClient` (or partial test mocks) onto `@opensecond/ext-lab`'s `LabApiClient`. */
export function createDesktopLabApi(client: OpenSecondApiClient | null): LabApiClient | null {
  if (!client) return null;
  const fallback = () => createLabClient(getDesktopHostHttpForClient(client));
  return {
    getTrace: (query, signal) =>
      typeof client.getLabTrace === "function" ? client.getLabTrace(query, signal) : fallback().getTrace(query, signal),
    listLabels: (signal) => fallback().listLabels(signal),
    labelReceipt: (request) =>
      typeof client.labelLabReceipt === "function" ? client.labelLabReceipt(request) : fallback().labelReceipt(request),
    getScoreboard: (days, signal) =>
      typeof client.getLabScoreboard === "function" ? client.getLabScoreboard(days, signal) : fallback().getScoreboard(days, signal),
    replay: (request) => (typeof client.replayLab === "function" ? client.replayLab(request) : fallback().replay(request)),
  };
}
