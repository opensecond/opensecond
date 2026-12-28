import { createConnectionsClient } from "@opensecond/client-api/endpoints/connections";
import { decodeConnectionEvent, parseSse } from "../sse.ts";
import { toOpenSecondHttp } from "./httpAdapter.ts";
import type { ApiTransport } from "./transport.ts";
import type { FollowConnectionEventsOptions } from "./types.ts";

export function createConnectionsEndpoints(t: ApiTransport) {
  const shared = createConnectionsClient(toOpenSecondHttp(t));
  return {
    listConnections: shared.list,
    getConnection: shared.get,
    patchConnection: shared.patch,
    deleteConnection: shared.delete,
    getConnectionActivity: shared.activity,
    getConnectionDependencies: shared.dependencies,
    reauthConnection: shared.reauth,
    startOAuthConnection: shared.startOAuth,
    getConnectionFlow: shared.getFlow,
    probeMcpServer: shared.probeMcp,
    addMcpConnection: shared.addMcp,
    connectImap: shared.connectImap,
    getConnectionsCatalog: shared.catalog,
    getConnectionsSuggestions: shared.suggestions,
    listConnectorRequests: shared.listRequests,
    createConnectorRequest: shared.createRequest,
    deleteConnectorRequest: shared.deleteRequest,
    getConnectorRouting: shared.getRouting,
    putConnectorRouting: shared.putRouting,
    patchConnectorRouting: shared.patchRouting,
    listInboundClients: shared.listInbound,
    createInboundClient: shared.createInbound,
    revokeInboundClient: shared.revokeInbound,
    getInboundMemoryConfig: shared.getInboundMemory,
    updateInboundMemoryConfig: shared.updateInboundMemory,
    listDiscoveredChromeProfiles: shared.listDiscoveredChromeProfiles,

    async followConnectionEvents(options: FollowConnectionEventsOptions): Promise<void> {
      const { signal, idleMs = 45_000, retryMs = 1_500, maxRetryMs = 30_000 } = options;
      let failures = 0;

      while (!signal.aborted) {
        let connected = false;
        const idleController = new AbortController();
        const abortIdle = () => idleController.abort();
        signal.addEventListener("abort", abortIdle, { once: true });
        let idleTimer: ReturnType<typeof setTimeout> | undefined;
        const resetIdle = () => {
          if (idleTimer !== undefined) clearTimeout(idleTimer);
          idleTimer = setTimeout(abortIdle, idleMs);
        };

        try {
          resetIdle();
          const token = t.getAccessToken();
          const res = await t.fetchRaw(t.resolveUrl("/api/connections/events"), {
            headers: t.headers({ Accept: "text/event-stream" }, token),
            signal: idleController.signal,
          });
          if (res.status === 404 || res.status === 405) return;
          const contentType = res.headers.get("content-type") ?? "";
          if (!res.ok || !res.body || !contentType.includes("text/event-stream")) {
            if (res.ok && !contentType.includes("text/event-stream")) return;
            throw await t.readError(res);
          }

          for await (const msg of parseSse(res.body, { onChunk: resetIdle, signal: idleController.signal })) {
            if (!connected) {
              connected = true;
              failures = 0;
              options.onConnection?.(true);
            }
            const decoded = decodeConnectionEvent(msg.event, msg.data);
            if (decoded) {
              options.onEvent(decoded.kind, decoded.event);
            }
          }
        } catch {
          // Retry with backoff unless aborted or unsupported.
        } finally {
          if (idleTimer !== undefined) clearTimeout(idleTimer);
          signal.removeEventListener("abort", abortIdle);
          idleController.abort();
        }

        if (connected) options.onConnection?.(false);
        if (signal.aborted || t.isSignedOut()) return;

        const wait = Math.min(maxRetryMs, retryMs * 2 ** Math.min(failures, 5));
        failures += 1;
        await new Promise<void>((resolve) => {
          const timer = setTimeout(resolve, wait);
          signal.addEventListener(
            "abort",
            () => {
              clearTimeout(timer);
              resolve();
            },
            { once: true },
          );
        });
      }
    },
  };
}

export type ConnectionsEndpoints = ReturnType<typeof createConnectionsEndpoints>;
