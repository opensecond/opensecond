// License: PolyForm-Noncommercial-1.0.0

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
} from "@opensecond/api-types";
import { ApiError, reasonOf } from "../errors";
import type { Query } from "../fetch";
import type { OpenSecondHttp } from "../http";

/** Structural HTTP surface required by connections, catalog, connector routing, inbound clients, and Chrome discovery helpers. */
export type ConnectionsHttp = Pick<OpenSecondHttp, "get" | "post" | "patch" | "put" | "delete" | "send" | "readBody">;

/** Route for listing connections (`GET /api/connections`). */
export const CONNECTIONS_PATH = "/api/connections";

/** Route for starting an OAuth connection flow (`POST /api/connections/oauth/start`). */
export const CONNECTIONS_OAUTH_START_PATH = "/api/connections/oauth/start";

/** Route for probing an MCP server (`POST /api/connections/mcp/probe`). */
export const CONNECTIONS_MCP_PROBE_PATH = "/api/connections/mcp/probe";

/** Route for adding an MCP server connection (`POST /api/connections/mcp`). */
export const CONNECTIONS_MCP_PATH = "/api/connections/mcp";

/** Route for connecting an IMAP mailbox (`POST /api/connections/imap`). */
export const CONNECTIONS_IMAP_PATH = "/api/connections/imap";

/** Route for querying the connections catalog (`GET /api/connections/catalog`). */
export const CONNECTIONS_CATALOG_PATH = "/api/connections/catalog";

/** Route for reading connection suggestions (`GET /api/connections/suggestions`). */
export const CONNECTIONS_SUGGESTIONS_PATH = "/api/connections/suggestions";

/** Route for listing or creating connector requests (`GET` / `POST /api/connections/requests`). */
export const CONNECTIONS_REQUESTS_PATH = "/api/connections/requests";

/** Route for listing or creating inbound clients (`GET` / `POST /api/connections/inbound`). */
export const CONNECTIONS_INBOUND_PATH = "/api/connections/inbound";

/** Route for reading or updating inbound memory config (`GET` / `PUT /api/connections/inbound/memory`). */
export const CONNECTIONS_INBOUND_MEMORY_PATH = "/api/connections/inbound/memory";

/** Route for listing discovered Chrome profiles (`GET /api/chrome/discovered`). */
export const CHROME_DISCOVERED_PATH = "/api/chrome/discovered";

/** Timeout used for MCP probe, MCP add, and IMAP connect requests. */
export const CONNECTIONS_REQUEST_TIMEOUT_MS = 30_000;

/** Path helper for `GET` / `PATCH` / `DELETE /api/connections/{id}`. */
export function connectionPath(id: string): string {
  return `${CONNECTIONS_PATH}/${encodeURIComponent(id)}`;
}

/** Path helper for `GET /api/connections/{id}/activity`. */
export function connectionActivityPath(id: string): string {
  return `${connectionPath(id)}/activity`;
}

/** Path helper for `GET /api/connections/{id}/dependencies`. */
export function connectionDependenciesPath(id: string): string {
  return `${connectionPath(id)}/dependencies`;
}

/** Path helper for `POST /api/connections/{id}/reauth`. */
export function connectionReauthPath(id: string): string {
  return `${connectionPath(id)}/reauth`;
}

/** Path helper for `GET /api/connections/flows/{flowId}`. */
export function connectionFlowPath(flowId: string): string {
  return `${CONNECTIONS_PATH}/flows/${encodeURIComponent(flowId)}`;
}

/** Path helper for `DELETE /api/connections/requests/{id}`. */
export function connectorRequestPath(id: number): string {
  return `${CONNECTIONS_REQUESTS_PATH}/${encodeURIComponent(String(id))}`;
}

/** Path helper for `GET` / `PUT` / `PATCH /api/connections/connectors/{connector}/routing`. */
export function connectorRoutingPath(connector: string): string {
  return `${CONNECTIONS_PATH}/connectors/${encodeURIComponent(connector)}/routing`;
}

/** Path helper for `DELETE /api/connections/inbound/{id}`. */
export function inboundClientPath(id: number): string {
  return `${CONNECTIONS_INBOUND_PATH}/${encodeURIComponent(String(id))}`;
}

function buildConnectionsQuery(query?: ConnectionsQuery): Query | undefined {
  if (!query) return undefined;
  const params: Query = {};
  if (query.space !== undefined) params.space = query.space;
  if (query.kind !== undefined) params.kind = query.kind;
  return Object.keys(params).length > 0 ? params : undefined;
}

function buildCatalogQuery(query?: CatalogQuery): Query | undefined {
  if (!query) return undefined;
  const params: Query = {};
  if (query.category !== undefined) params.category = query.category;
  if (query.q !== undefined) params.q = query.q;
  if (query.space !== undefined) params.space = query.space;
  return Object.keys(params).length > 0 ? params : undefined;
}

/** Creates a typed client facade bound to `http` covering all JSON REST connections endpoints. */
export function createConnectionsClient(http: ConnectionsHttp) {
  return {
    /** GET /api/connections: lists configured connections, optionally filtered by space or kind. */
    list: (query?: ConnectionsQuery, signal?: AbortSignal): Promise<ConnectionsPage> =>
      http.get<ConnectionsPage>(CONNECTIONS_PATH, buildConnectionsQuery(query), signal ? { signal } : undefined),
    /** GET /api/connections/{id}: reads one connection record. */
    get: (id: string, signal?: AbortSignal): Promise<ConnectionView> =>
      http.get<ConnectionView>(connectionPath(id), undefined, signal ? { signal } : undefined),
    /** PATCH /api/connections/{id}: updates a connection's mutable fields. */
    patch: (id: string, patch: ConnectionPatch): Promise<ConnectionView> => http.patch<ConnectionView>(connectionPath(id), patch),
    /** DELETE /api/connections/{id}: removes a connection. */
    delete: async (id: string): Promise<void> => {
      await http.delete<unknown>(connectionPath(id));
    },
    /** GET /api/connections/{id}/activity: lists paginated activity entries for a connection. */
    activity: (id: string, query?: ConnectionActivityQuery, signal?: AbortSignal): Promise<ConnectionActivityPage> =>
      http.get<ConnectionActivityPage>(
        connectionActivityPath(id),
        query?.before !== undefined ? { before: query.before } : undefined,
        signal ? { signal } : undefined,
      ),
    /** GET /api/connections/{id}/dependencies: lists resources depending on a connection. */
    dependencies: (id: string, signal?: AbortSignal): Promise<ConnectionDependenciesPage> =>
      http.get<ConnectionDependenciesPage>(connectionDependenciesPath(id), undefined, signal ? { signal } : undefined),
    /** POST /api/connections/{id}/reauth: starts a re-authentication flow for a connection. */
    reauth: (id: string): Promise<ConnectionFlow> => http.post<ConnectionFlow>(connectionReauthPath(id), {}),
    /** POST /api/connections/oauth/start: starts a new OAuth connection flow. */
    startOAuth: (start: ConnectionStart): Promise<ConnectionFlow> => http.post<ConnectionFlow>(CONNECTIONS_OAUTH_START_PATH, start),
    /** GET /api/connections/flows/{flowId}: reads the state of an OAuth or MCP sign-in flow. */
    getFlow: (flowId: string, signal?: AbortSignal): Promise<ConnectionFlow> =>
      http.get<ConnectionFlow>(connectionFlowPath(flowId), undefined, signal ? { signal } : undefined),
    /** POST /api/connections/mcp/probe: probes a remote MCP server before adding it. */
    probeMcp: (request: McpProbeRequest, signal?: AbortSignal): Promise<McpProbe> =>
      http.post<McpProbe>(
        CONNECTIONS_MCP_PROBE_PATH,
        request,
        signal ? { signal, timeoutMs: CONNECTIONS_REQUEST_TIMEOUT_MS } : { timeoutMs: CONNECTIONS_REQUEST_TIMEOUT_MS },
      ),
    /** POST /api/connections/mcp: adds an MCP server, preserving HTTP 202 sign-in flows vs ready connections. */
    addMcp: async (request: McpAddRequest): Promise<McpAddResult> => {
      const response = await http.send(CONNECTIONS_MCP_PATH, {
        method: "POST",
        headers: { Accept: "application/json" },
        json: request,
        timeoutMs: CONNECTIONS_REQUEST_TIMEOUT_MS,
      });
      const body = await http.readBody(response);
      if (!response.ok) {
        throw new ApiError(response.status, reasonOf(body) ?? `HTTP ${response.status}`, body);
      }
      if (response.status === 202) {
        return { kind: "sign_in", flow: body as ConnectionFlow };
      }
      return { kind: "ready", connection: body as ConnectionView };
    },
    /** POST /api/connections/imap: connects an IMAP mailbox account. */
    connectImap: (request: ImapConnectRequest): Promise<ConnectionView> =>
      http.post<ConnectionView>(CONNECTIONS_IMAP_PATH, request, { timeoutMs: CONNECTIONS_REQUEST_TIMEOUT_MS }),
    /** GET /api/connections/catalog: lists available connection catalog entries. */
    catalog: (query?: CatalogQuery, signal?: AbortSignal): Promise<CatalogPage> =>
      http.get<CatalogPage>(CONNECTIONS_CATALOG_PATH, buildCatalogQuery(query), signal ? { signal } : undefined),
    /** GET /api/connections/suggestions: lists suggested connections, optionally scoped to a space. */
    suggestions: (query?: SuggestionsQuery, signal?: AbortSignal): Promise<SuggestionsPage> =>
      http.get<SuggestionsPage>(
        CONNECTIONS_SUGGESTIONS_PATH,
        query?.space !== undefined ? { space: query.space } : undefined,
        signal ? { signal } : undefined,
      ),
    /** GET /api/connections/requests: lists pending connector requests. */
    listRequests: (signal?: AbortSignal): Promise<ConnectorRequestsPage> =>
      http.get<ConnectorRequestsPage>(CONNECTIONS_REQUESTS_PATH, undefined, signal ? { signal } : undefined),
    /** POST /api/connections/requests: creates a new connector request. */
    createRequest: (request: ConnectorRequestWrite): Promise<ConnectorRequestView> =>
      http.post<ConnectorRequestView>(CONNECTIONS_REQUESTS_PATH, request),
    /** DELETE /api/connections/requests/{id}: removes a connector request. */
    deleteRequest: async (id: number): Promise<void> => {
      await http.delete<unknown>(connectorRequestPath(id));
    },
    /** GET /api/connections/connectors/{connector}/routing: reads routing rules for a connector. */
    getRouting: (connector: string, signal?: AbortSignal): Promise<ConnectorRoutingView> =>
      http.get<ConnectorRoutingView>(connectorRoutingPath(connector), undefined, signal ? { signal } : undefined),
    /** PUT /api/connections/connectors/{connector}/routing: replaces routing rules for a connector. */
    putRouting: (connector: string, body: ConnectorRoutingWrite): Promise<ConnectorRoutingView> =>
      http.put<ConnectorRoutingView>(connectorRoutingPath(connector), body),
    /** PATCH /api/connections/connectors/{connector}/routing: partially updates routing rules for a connector. */
    patchRouting: (connector: string, body: ConnectorRoutingPatch): Promise<ConnectorRoutingView> =>
      http.patch<ConnectorRoutingView>(connectorRoutingPath(connector), body),
    /** GET /api/connections/inbound: lists inbound client credentials. */
    listInbound: (signal?: AbortSignal): Promise<InboundClientsPage> =>
      http.get<InboundClientsPage>(CONNECTIONS_INBOUND_PATH, undefined, signal ? { signal } : undefined),
    /** POST /api/connections/inbound: creates an inbound client credential. */
    createInbound: (request: InboundClientCreate): Promise<InboundClientCreated> =>
      http.post<InboundClientCreated>(CONNECTIONS_INBOUND_PATH, request),
    /** DELETE /api/connections/inbound/{id}: revokes an inbound client credential. */
    revokeInbound: async (id: number): Promise<void> => {
      await http.delete<unknown>(inboundClientPath(id));
    },
    /** GET /api/connections/inbound/memory: reads inbound client memory configuration. */
    getInboundMemory: (signal?: AbortSignal): Promise<InboundMemoryConfig> =>
      http.get<InboundMemoryConfig>(CONNECTIONS_INBOUND_MEMORY_PATH, undefined, signal ? { signal } : undefined),
    /** PUT /api/connections/inbound/memory: updates inbound client memory configuration. */
    updateInboundMemory: (config: InboundMemoryConfig): Promise<InboundMemoryConfig> =>
      http.put<InboundMemoryConfig>(CONNECTIONS_INBOUND_MEMORY_PATH, config),
    /** GET /api/chrome/discovered: lists locally discovered Chrome profiles. */
    listDiscoveredChromeProfiles: (signal?: AbortSignal): Promise<DiscoveredChromeProfilesPage> =>
      http.get<DiscoveredChromeProfilesPage>(CHROME_DISCOVERED_PATH, undefined, signal ? { signal } : undefined),
  };
}

export type ConnectionsClient = ReturnType<typeof createConnectionsClient>;
