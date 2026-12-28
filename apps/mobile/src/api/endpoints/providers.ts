import { createProvidersClient } from "@opensecond/client-api/endpoints/providers";
import type { OpenSecondHttp } from "../http";
import type { ComputePoliciesPage } from "../types";
import { isMissingRoute } from "./spaces";

export function providerEndpoints(http: OpenSecondHttp) {
  const client = createProvidersClient(http);
  return {
    /** GET /api/providers: the drivers the server knows, every instance on every device, and the devices that didn't answer. */
    list: client.list,
    /** PATCH /api/providers/{device}/{id}: changes its label, accent or switch; answers the instance as it stands after. */
    patch: client.patch,
    /** POST /api/providers: a new instance on a device; answers it as the runner made it. */
    create: client.create,
    /** PUT /api/providers/{device}/{id}: its identity, configuration, secrets, environment and modes. */
    write: client.write,
    /** DELETE /api/providers/{device}/{id}: takes it off its device. */
    remove: client.delete,
    /** GET /api/acp-registry: searches host-compatible ACP Registry agents on a device. */
    registry: client.searchRegistry,
    /** POST /api/providers/{device}/registry: requests an `install_agent` Proof approval or completes installation once approved. */
    installRegistry: client.installRegistry,
    /** POST /api/providers/{device}/{id}/update: requests an `install_agent` Proof approval or updates an installed registry agent. */
    updateRegistry: client.updateRegistry,
    /** GET /api/compute/policies: configured cross-provider compute policies; empty on older servers. */
    async computePolicies(signal?: AbortSignal): Promise<ComputePoliciesPage> {
      try {
        return await client.listComputePolicies(signal);
      } catch (error) {
        if (isMissingRoute(error)) return { policies: [] };
        throw error;
      }
    },
    /** GET /api/providers/preferences: owner-synced favorites, model order, hidden models, and defaults. */
    preferences: client.getPreferences,
    /** PUT /api/providers/preferences: saves owner-synced provider preferences. */
    savePreferences: client.savePreferences,
    /** GET /api/pools: configured unified failover pools with live member states. */
    pools: client.listPools,
    /** GET /api/pools/{id}: one failover pool with live member states. */
    pool: client.getPool,
    /** POST /api/pools: creates a unified failover pool. */
    createPool: client.createPool,
    /** PUT /api/pools/{id}: updates a failover pool. */
    updatePool: client.updatePool,
    /** DELETE /api/pools/{id}: removes a failover pool. */
    deletePool: client.deletePool,
    /** GET /api/pools/failover-history: structured failover history timeline. */
    failoverHistory: client.getFailoverHistory,
  };
}
