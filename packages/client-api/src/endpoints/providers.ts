// License: PolyForm-Noncommercial-1.0.0

import type {
  AcpRegistryPage,
  AcpRegistryQuery,
  AgentProvider,
  ComputePoliciesPage,
  ComputePolicyView,
  ComputePolicyWrite,
  ComputePreviewRequest,
  ComputePreviewResponse,
  FailoverHistoryPage,
  FailoverHistoryQuery,
  PoolView,
  PoolWrite,
  PoolsPage,
  ProviderCreate,
  ProviderInstance,
  ProviderPatch,
  ProviderPreferences,
  ProviderRequest,
  ProviderTest,
  ProviderWrite,
  ProvidersPage,
  RegistryInstallReply,
  RegistryInstallRequest,
  RegistryUpdateRequest,
} from "@opensecond/api-types";
import type { Query } from "../fetch";
import type { OpenSecondHttp } from "../http";

/** Structural HTTP surface required by the providers, ACP Registry, failover pools, and compute policy client helpers. */
export type ProvidersHttp = Pick<OpenSecondHttp, "get" | "post" | "put" | "patch" | "delete">;

/** Route for listing or creating provider instances (`GET` / `POST /api/providers`). */
export const PROVIDERS_PATH = "/api/providers";

/** Route for reading, saving, or forgetting the saved agent provider (`GET` / `PUT` / `DELETE /api/agent/provider`). */
export const AGENT_PROVIDER_PATH = "/api/agent/provider";

/** Route for testing an agent provider configuration without saving (`POST /api/agent/provider/test`). */
export const AGENT_PROVIDER_TEST_PATH = "/api/agent/provider/test";

/** Timeout used for agent provider save and test checks (twice the server's 15 s check window). */
export const AGENT_PROVIDER_CHECK_TIMEOUT_MS = 30_000;

/** Route for searching host-compatible ACP Registry agents (`GET /api/acp-registry`). */
export const ACP_REGISTRY_PATH = "/api/acp-registry";

/** Route for reading or saving owner-synced provider preferences (`GET` / `PUT /api/providers/preferences`). */
export const PROVIDER_PREFERENCES_PATH = "/api/providers/preferences";

/** Route for listing or creating unified failover pools (`GET` / `POST /api/pools`). */
export const POOLS_PATH = "/api/pools";

/** Route for reading the structured failover history timeline (`GET /api/pools/failover-history`). */
export const POOL_FAILOVER_HISTORY_PATH = "/api/pools/failover-history";

/** Route for listing or creating compute fallback policies (`GET` / `POST /api/compute/policies`). */
export const COMPUTE_POLICIES_PATH = "/api/compute/policies";

/** Route for previewing compute target routing and swarm gating (`POST /api/compute/preview`). */
export const COMPUTE_PREVIEW_PATH = "/api/compute/preview";

/** Timeout used for ACP Registry catalog queries. */
export const PROVIDERS_REGISTRY_QUERY_TIMEOUT_MS = 30_000;

/** Timeout used for ACP Registry install and update mutations. */
export const PROVIDERS_REGISTRY_INSTALL_TIMEOUT_MS = 120_000;

/** Path helper for `PATCH` / `PUT` / `DELETE /api/providers/{device}/{id}`. */
export function providerPath(device: string, id: string): string {
  return `${PROVIDERS_PATH}/${encodeURIComponent(device)}/${encodeURIComponent(id)}`;
}

/** Path helper for `POST /api/providers/{device}/registry`. */
export function providerRegistryInstallPath(device: string): string {
  return `${PROVIDERS_PATH}/${encodeURIComponent(device)}/registry`;
}

/** Path helper for `POST /api/providers/{device}/{id}/update`. */
export function providerRegistryUpdatePath(device: string, id: string): string {
  return `${providerPath(device, id)}/update`;
}

/** Path helper for `GET` / `PUT` / `DELETE /api/pools/{id}`. */
export function poolPath(id: string): string {
  return `${POOLS_PATH}/${encodeURIComponent(id)}`;
}

/** Path helper for `PUT` / `DELETE /api/compute/policies/{id}`. */
export function computePolicyPath(id: string): string {
  return `${COMPUTE_POLICIES_PATH}/${encodeURIComponent(id)}`;
}

function buildAcpRegistryQuery(query: AcpRegistryQuery): Query | undefined {
  const params: Query = {};
  const q = query.q?.trim();
  const device = query.device?.trim();
  if (q) params.q = q;
  if (device) params.device = device;
  if (query.limit !== undefined) params.limit = query.limit;
  if (query.refresh) params.refresh = true;
  return Object.keys(params).length > 0 ? params : undefined;
}

function buildFailoverHistoryQuery(query: FailoverHistoryQuery): Query | undefined {
  const params: Query = {};
  const pool = query.pool?.trim();
  const instance = query.instance?.trim();
  const device = query.device?.trim();
  if (pool) params.pool = pool;
  if (instance) params.instance = instance;
  if (device) params.device = device;
  if (query.room !== undefined) params.room = query.room;
  if (query.limit !== undefined) params.limit = query.limit;
  if (query.before !== undefined) params.before = query.before;
  return Object.keys(params).length > 0 ? params : undefined;
}

/** Creates a typed client facade bound to `http` covering providers, ACP Registry, pools, failover history, and compute policies. */
export function createProvidersClient(http: ProvidersHttp) {
  return {
    /** GET /api/providers: every provider instance on every device, with health and known drivers. */
    list: (signal?: AbortSignal): Promise<ProvidersPage> =>
      http.get<ProvidersPage>(PROVIDERS_PATH, undefined, signal ? { signal } : undefined),
    /** POST /api/providers: creates a new provider instance on a device. */
    create: (create: ProviderCreate): Promise<ProviderInstance> => http.post<ProviderInstance>(PROVIDERS_PATH, create),
    /** PATCH /api/providers/{device}/{id}: updates an instance's label, accent, or enabled flag. */
    patch: (device: string, id: string, patch: ProviderPatch): Promise<ProviderInstance> =>
      http.patch<ProviderInstance>(providerPath(device, id), patch),
    /** PUT /api/providers/{device}/{id}: rewrites an instance's settings (omitted keys keep current values). */
    write: (device: string, id: string, write: ProviderWrite): Promise<ProviderInstance> =>
      http.put<ProviderInstance>(providerPath(device, id), write),
    /** DELETE /api/providers/{device}/{id}: removes a provider instance from its device. */
    delete: async (device: string, id: string): Promise<void> => {
      await http.delete<unknown>(providerPath(device, id));
    },
    /** GET /api/acp-registry: searches host-compatible ACP Registry agents on a device. */
    searchRegistry: (query: AcpRegistryQuery = {}, signal?: AbortSignal): Promise<AcpRegistryPage> =>
      http.get<AcpRegistryPage>(
        ACP_REGISTRY_PATH,
        buildAcpRegistryQuery(query),
        signal ? { signal, timeoutMs: PROVIDERS_REGISTRY_QUERY_TIMEOUT_MS } : { timeoutMs: PROVIDERS_REGISTRY_QUERY_TIMEOUT_MS },
      ),
    /** POST /api/providers/{device}/registry: installs an ACP Registry agent on `device`. */
    installRegistry: (device: string, body: RegistryInstallRequest): Promise<RegistryInstallReply> =>
      http.post<RegistryInstallReply>(providerRegistryInstallPath(device), body, { timeoutMs: PROVIDERS_REGISTRY_INSTALL_TIMEOUT_MS }),
    /** POST /api/providers/{device}/{id}/update: updates an installed ACP Registry agent on `device`. */
    updateRegistry: (device: string, id: string, body: RegistryUpdateRequest): Promise<RegistryInstallReply> =>
      http.post<RegistryInstallReply>(providerRegistryUpdatePath(device, id), body, { timeoutMs: PROVIDERS_REGISTRY_INSTALL_TIMEOUT_MS }),
    /** GET /api/providers/preferences: reads owner-synced provider preferences. */
    getPreferences: (signal?: AbortSignal): Promise<ProviderPreferences> =>
      http.get<ProviderPreferences>(PROVIDER_PREFERENCES_PATH, undefined, signal ? { signal } : undefined),
    /** PUT /api/providers/preferences: saves owner-synced provider preferences. */
    savePreferences: (prefs: ProviderPreferences): Promise<ProviderPreferences> =>
      http.put<ProviderPreferences>(PROVIDER_PREFERENCES_PATH, prefs),
    /** GET /api/pools: lists unified failover pools with live member states. */
    listPools: (signal?: AbortSignal): Promise<PoolsPage> => http.get<PoolsPage>(POOLS_PATH, undefined, signal ? { signal } : undefined),
    /** GET /api/pools/{id}: reads one failover pool with live member states. */
    getPool: (id: string, signal?: AbortSignal): Promise<PoolView> =>
      http.get<PoolView>(poolPath(id), undefined, signal ? { signal } : undefined),
    /** POST /api/pools: creates a unified failover pool. */
    createPool: (body: PoolWrite): Promise<PoolView> => http.post<PoolView>(POOLS_PATH, body),
    /** PUT /api/pools/{id}: updates a failover pool. */
    updatePool: (id: string, body: PoolWrite): Promise<PoolView> => http.put<PoolView>(poolPath(id), body),
    /** DELETE /api/pools/{id}: removes a failover pool. */
    deletePool: async (id: string): Promise<void> => {
      await http.delete<unknown>(poolPath(id));
    },
    /** GET /api/pools/failover-history: reads the structured failover history timeline. */
    getFailoverHistory: (query: FailoverHistoryQuery = {}, signal?: AbortSignal): Promise<FailoverHistoryPage> =>
      http.get<FailoverHistoryPage>(POOL_FAILOVER_HISTORY_PATH, buildFailoverHistoryQuery(query), signal ? { signal } : undefined),
    /** GET /api/compute/policies: lists configured compute fallback policies. */
    listComputePolicies: (signal?: AbortSignal): Promise<ComputePoliciesPage> =>
      http.get<ComputePoliciesPage>(COMPUTE_POLICIES_PATH, undefined, signal ? { signal } : undefined),
    /** POST /api/compute/policies: creates a compute fallback policy. */
    createComputePolicy: (policy: ComputePolicyWrite): Promise<ComputePolicyView> =>
      http.post<ComputePolicyView>(COMPUTE_POLICIES_PATH, policy),
    /** PUT /api/compute/policies/{id}: upserts a compute fallback policy. */
    upsertComputePolicy: (id: string, policy: ComputePolicyWrite): Promise<ComputePolicyView> =>
      http.put<ComputePolicyView>(computePolicyPath(id), policy),
    /** DELETE /api/compute/policies/{id}: removes an unused compute fallback policy. */
    deleteComputePolicy: async (id: string): Promise<void> => {
      await http.delete<unknown>(computePolicyPath(id));
    },
    /** POST /api/compute/preview: dry-runs compute target routing and swarm gating. */
    previewCompute: (request: ComputePreviewRequest, signal?: AbortSignal): Promise<ComputePreviewResponse> =>
      http.post<ComputePreviewResponse>(COMPUTE_PREVIEW_PATH, request, signal ? { signal } : undefined),
    /** GET /api/agent/provider: reads the saved agent provider configuration without the API key. */
    getAgentProvider: (signal?: AbortSignal): Promise<AgentProvider> =>
      http.get<AgentProvider>(AGENT_PROVIDER_PATH, undefined, signal ? { signal } : undefined),
    /** PUT /api/agent/provider: verifies and saves the agent provider configuration. */
    saveAgentProvider: (request: ProviderRequest): Promise<AgentProvider> =>
      http.put<AgentProvider>(AGENT_PROVIDER_PATH, request, { timeoutMs: AGENT_PROVIDER_CHECK_TIMEOUT_MS }),
    /** DELETE /api/agent/provider: forgets the saved agent provider and keys. */
    forgetAgentProvider: (): Promise<AgentProvider> => http.delete<AgentProvider>(AGENT_PROVIDER_PATH),
    /** POST /api/agent/provider/test: checks an agent provider configuration without saving it. */
    testAgentProvider: (request: ProviderRequest, timeoutMs = AGENT_PROVIDER_CHECK_TIMEOUT_MS): Promise<ProviderTest> =>
      http.post<ProviderTest>(AGENT_PROVIDER_TEST_PATH, request, { timeoutMs }),
  };
}

export type ProvidersClient = ReturnType<typeof createProvidersClient>;
