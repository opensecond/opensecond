import type { OpenSecondHttp } from "../http";
import type {
  AcpRegistryPage,
  AcpRegistryQuery,
  ComputePoliciesPage,
  FailoverHistoryPage,
  FailoverHistoryQuery,
  PoolView,
  PoolWrite,
  PoolsPage,
  ProviderCreate,
  ProviderInstance,
  ProviderPatch,
  ProviderPreferences,
  ProvidersPage,
  ProviderWrite,
  RegistryInstallReply,
  RegistryInstallRequest,
  RegistryUpdateRequest,
} from "../types";
import { isMissingRoute } from "./spaces";

/** `/api/providers/{device}/{id}`, both names escaped. */
const one = (device: string, id: string) => `/api/providers/${encodeURIComponent(device)}/${encodeURIComponent(id)}`;
const onePool = (id: string) => `/api/pools/${encodeURIComponent(id)}`;

const registryInstallMs = 120_000;

export function providerEndpoints(http: OpenSecondHttp) {
  return {
    /** GET /api/providers: the drivers the server knows, every instance on every device, and the devices that didn't answer. */
    list(signal?: AbortSignal): Promise<ProvidersPage> {
      return http.get<ProvidersPage>("/api/providers", undefined, { signal });
    },
    /** PATCH /api/providers/{device}/{id}: changes its label, accent or switch; answers the instance as it stands after. */
    patch(device: string, id: string, patch: ProviderPatch): Promise<ProviderInstance> {
      return http.patch<ProviderInstance>(one(device, id), patch);
    },
    /** POST /api/providers: a new instance on a device; answers it as the runner made it. */
    create(create: ProviderCreate): Promise<ProviderInstance> {
      return http.post<ProviderInstance>("/api/providers", create);
    },
    /** PUT /api/providers/{device}/{id}: its identity, configuration, secrets, environment and modes. */
    write(device: string, id: string, write: ProviderWrite): Promise<ProviderInstance> {
      return http.put<ProviderInstance>(one(device, id), write);
    },
    /** DELETE /api/providers/{device}/{id}: takes it off its device. */
    async remove(device: string, id: string): Promise<void> {
      await http.delete<unknown>(one(device, id));
    },
    /** GET /api/acp-registry: searches host-compatible ACP Registry agents on a device. */
    registry(query: AcpRegistryQuery = {}, signal?: AbortSignal): Promise<AcpRegistryPage> {
      return http.get<AcpRegistryPage>(
        "/api/acp-registry",
        {
          q: query.q?.trim() || undefined,
          device: query.device || undefined,
          limit: query.limit,
          refresh: query.refresh ? true : undefined,
        },
        { signal, timeoutMs: 30_000 },
      );
    },
    /** POST /api/providers/{device}/registry: requests an `install_agent` Proof approval or completes installation once approved. */
    installRegistry(device: string, body: RegistryInstallRequest): Promise<RegistryInstallReply> {
      return http.post<RegistryInstallReply>(`/api/providers/${encodeURIComponent(device)}/registry`, body, {
        timeoutMs: registryInstallMs,
      });
    },
    /** POST /api/providers/{device}/{id}/update: requests an `install_agent` Proof approval or updates an installed registry agent. */
    updateRegistry(device: string, id: string, body: RegistryUpdateRequest): Promise<RegistryInstallReply> {
      return http.post<RegistryInstallReply>(`${one(device, id)}/update`, body, {
        timeoutMs: registryInstallMs,
      });
    },
    /** GET /api/compute/policies: configured cross-provider compute policies; empty on older servers. */
    async computePolicies(signal?: AbortSignal): Promise<ComputePoliciesPage> {
      try {
        return await http.get<ComputePoliciesPage>("/api/compute/policies", undefined, { signal });
      } catch (error) {
        if (isMissingRoute(error)) return { policies: [] };
        throw error;
      }
    },
    /** GET /api/providers/preferences: owner-synced favorites, model order, hidden models, and defaults. */
    preferences(signal?: AbortSignal): Promise<ProviderPreferences> {
      return http.get<ProviderPreferences>("/api/providers/preferences", undefined, { signal });
    },
    /** PUT /api/providers/preferences: saves owner-synced provider preferences. */
    savePreferences(prefs: ProviderPreferences): Promise<ProviderPreferences> {
      return http.put<ProviderPreferences>("/api/providers/preferences", prefs);
    },
    /** GET /api/pools: configured unified failover pools with live member states. */
    pools(signal?: AbortSignal): Promise<PoolsPage> {
      return http.get<PoolsPage>("/api/pools", undefined, { signal });
    },
    /** GET /api/pools/{id}: one failover pool with live member states. */
    pool(id: string, signal?: AbortSignal): Promise<PoolView> {
      return http.get<PoolView>(onePool(id), undefined, { signal });
    },
    /** POST /api/pools: creates a unified failover pool. */
    createPool(body: PoolWrite): Promise<PoolView> {
      return http.post<PoolView>("/api/pools", body);
    },
    /** PUT /api/pools/{id}: updates a failover pool. */
    updatePool(id: string, body: PoolWrite): Promise<PoolView> {
      return http.put<PoolView>(onePool(id), body);
    },
    /** DELETE /api/pools/{id}: removes a failover pool. */
    async deletePool(id: string): Promise<void> {
      await http.delete<unknown>(onePool(id));
    },
    /** GET /api/pools/failover-history: structured failover history timeline. */
    failoverHistory(query: FailoverHistoryQuery = {}, signal?: AbortSignal): Promise<FailoverHistoryPage> {
      return http.get<FailoverHistoryPage>(
        "/api/pools/failover-history",
        {
          pool: query.pool?.trim() || undefined,
          instance: query.instance?.trim() || undefined,
          device: query.device?.trim() || undefined,
          room: query.room,
          limit: query.limit,
          before: query.before,
        },
        { signal },
      );
    },
  };
}
