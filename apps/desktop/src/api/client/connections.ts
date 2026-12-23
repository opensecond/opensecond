import { decodeConnectionEvent, parseSse } from "../sse.ts";
import type {
  CatalogPage,
  CatalogQuery,
  ConnectionActivityPage,
  ConnectionActivityQuery,
  ConnectionDependenciesPage,
  ConnectionFlow,
  ConnectionPatch,
  ConnectionStart,
  ConnectionView,
  ConnectionsPage,
  ConnectionsQuery,
  ConnectorRequestView,
  ConnectorRequestWrite,
  ConnectorRequestsPage,
  ConnectorRoutingPatch,
  ConnectorRoutingView,
  ConnectorRoutingWrite,
  DiscoveredChromeProfilesPage,
  ImapConnectRequest,
  InboundClientCreate,
  InboundClientCreated,
  InboundClientsPage,
  InboundMemoryConfig,
  McpAddRequest,
  McpAddResult,
  McpProbe,
  McpProbeRequest,
  SuggestionsPage,
  SuggestionsQuery,
} from "../types.ts";
import type { ApiTransport } from "./transport.ts";
import { T30, enc, type FollowConnectionEventsOptions } from "./types.ts";

export function createConnectionsEndpoints(t: ApiTransport) {
  return {
    listConnections(query?: ConnectionsQuery, signal?: AbortSignal): Promise<ConnectionsPage> {
      return t.get<ConnectionsPage>("connections", query ? { space: query.space, kind: query.kind } : undefined, signal);
    },

    getConnection(id: string, signal?: AbortSignal): Promise<ConnectionView> {
      return t.get<ConnectionView>(`connections/${enc(id)}`, undefined, signal);
    },

    patchConnection(id: string, patch: ConnectionPatch): Promise<ConnectionView> {
      return t.patch<ConnectionView>(`connections/${enc(id)}`, patch);
    },

    deleteConnection(id: string): Promise<void> {
      return t.del<void>(`connections/${enc(id)}`);
    },

    getConnectionActivity(id: string, query?: ConnectionActivityQuery, signal?: AbortSignal): Promise<ConnectionActivityPage> {
      return t.get<ConnectionActivityPage>(
        `connections/${enc(id)}/activity`,
        query?.before !== undefined ? { before: query.before } : undefined,
        signal,
      );
    },

    getConnectionDependencies(id: string, signal?: AbortSignal): Promise<ConnectionDependenciesPage> {
      return t.get<ConnectionDependenciesPage>(`connections/${enc(id)}/dependencies`, undefined, signal);
    },

    reauthConnection(id: string): Promise<ConnectionFlow> {
      return t.post<ConnectionFlow>(`connections/${enc(id)}/reauth`);
    },

    startOAuthConnection(start: ConnectionStart): Promise<ConnectionFlow> {
      return t.post<ConnectionFlow>("connections/oauth/start", start);
    },

    getConnectionFlow(flowId: string, signal?: AbortSignal): Promise<ConnectionFlow> {
      return t.get<ConnectionFlow>(`connections/flows/${enc(flowId)}`, undefined, signal);
    },

    probeMcpServer(request: McpProbeRequest, signal?: AbortSignal): Promise<McpProbe> {
      return t.post<McpProbe>("connections/mcp/probe", request, { signal, ...T30 });
    },

    async addMcpConnection(request: McpAddRequest): Promise<McpAddResult> {
      const res = await t.request("/api/connections/mcp", {
        method: "POST",
        headers: {
          Accept: "application/json",
          "Content-Type": "application/json",
        },
        body: JSON.stringify(request),
        ...T30,
      });
      if (!res.ok) {
        throw await t.readError(res);
      }
      if (res.status === 202) {
        return { kind: "sign_in", flow: (await res.json()) as ConnectionFlow };
      }
      return { kind: "ready", connection: (await res.json()) as ConnectionView };
    },

    connectImap(request: ImapConnectRequest): Promise<ConnectionView> {
      return t.post<ConnectionView>("connections/imap", request, T30);
    },

    getConnectionsCatalog(query?: CatalogQuery, signal?: AbortSignal): Promise<CatalogPage> {
      return t.get<CatalogPage>(
        "connections/catalog",
        query ? { category: query.category, q: query.q, space: query.space } : undefined,
        signal,
      );
    },

    getConnectionsSuggestions(query?: SuggestionsQuery, signal?: AbortSignal): Promise<SuggestionsPage> {
      return t.get<SuggestionsPage>("connections/suggestions", query?.space !== undefined ? { space: query.space } : undefined, signal);
    },

    listConnectorRequests(signal?: AbortSignal): Promise<ConnectorRequestsPage> {
      return t.get<ConnectorRequestsPage>("connections/requests", undefined, signal);
    },

    createConnectorRequest(request: ConnectorRequestWrite): Promise<ConnectorRequestView> {
      return t.post<ConnectorRequestView>("connections/requests", request);
    },

    deleteConnectorRequest(id: number): Promise<void> {
      return t.del<void>(`connections/requests/${enc(id)}`);
    },

    getConnectorRouting(connector: string, signal?: AbortSignal): Promise<ConnectorRoutingView> {
      return t.get<ConnectorRoutingView>(`connections/connectors/${enc(connector)}/routing`, undefined, signal);
    },

    putConnectorRouting(connector: string, body: ConnectorRoutingWrite): Promise<ConnectorRoutingView> {
      return t.put<ConnectorRoutingView>(`connections/connectors/${enc(connector)}/routing`, body);
    },

    patchConnectorRouting(connector: string, body: ConnectorRoutingPatch): Promise<ConnectorRoutingView> {
      return t.patch<ConnectorRoutingView>(`connections/connectors/${enc(connector)}/routing`, body);
    },

    listInboundClients(signal?: AbortSignal): Promise<InboundClientsPage> {
      return t.get<InboundClientsPage>("connections/inbound", undefined, signal);
    },

    createInboundClient(request: InboundClientCreate): Promise<InboundClientCreated> {
      return t.post<InboundClientCreated>("connections/inbound", request);
    },

    revokeInboundClient(id: number): Promise<void> {
      return t.del<void>(`connections/inbound/${enc(id)}`);
    },

    getInboundMemoryConfig(signal?: AbortSignal): Promise<InboundMemoryConfig> {
      return t.get<InboundMemoryConfig>("connections/inbound/memory", undefined, signal);
    },

    updateInboundMemoryConfig(config: InboundMemoryConfig): Promise<InboundMemoryConfig> {
      return t.put<InboundMemoryConfig>("connections/inbound/memory", config);
    },

    listDiscoveredChromeProfiles(signal?: AbortSignal): Promise<DiscoveredChromeProfilesPage> {
      return t.get<DiscoveredChromeProfilesPage>("chrome/discovered", undefined, signal);
    },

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
