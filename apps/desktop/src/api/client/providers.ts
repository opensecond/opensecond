import { createAgentsClient } from "@opensecond/client-api/endpoints/agents";
import { createChatClient } from "@opensecond/client-api/endpoints/chat";
import { createProvidersClient } from "@opensecond/client-api/endpoints/providers";
import { createSpacesClient } from "@opensecond/client-api/endpoints/spaces";
import { toOpenSecondHttp } from "./httpAdapter.ts";
import type { ApiTransport } from "./transport.ts";

export function createProvidersEndpoints(t: ApiTransport) {
  const http = toOpenSecondHttp(t);
  const agents = createAgentsClient(http);
  const chat = createChatClient(http);
  const providers = createProvidersClient(http);
  const spaces = createSpacesClient(http);
  return {
    /** Every provider instance on every device, with its health, and the drivers the server knows. */
    getProviders: providers.list,
    /** Changes an instance's label, accent (`""` clears it) or whether it may be picked; returns the instance as stored. */
    patchProvider: providers.patch,
    /** Adds an instance on a device; returns it as stored. */
    createProvider: providers.create,
    /** Rewrites an instance's settings: a key left out keeps its value. */
    putProvider: providers.write,
    deleteProvider: providers.delete,
    /** Searches the host-compatible ACP Registry catalog for `device`. */
    getAcpRegistry: providers.searchRegistry,
    /** Installs an ACP Registry agent on `device` (202 approval_required or 201 installed). */
    installRegistryProvider: providers.installRegistry,
    /** Updates an installed ACP Registry agent on `device` (202 approval_required or 200 installed). */
    updateRegistryProvider: providers.updateRegistry,

    /** Clears a room's kept session and context window so the next turn starts afresh. */
    resetRoomSession: chat.resetRoomSession,

    getPools: providers.listPools,
    getPool: providers.getPool,
    createPool: providers.createPool,
    updatePool: providers.updatePool,
    deletePool: providers.deletePool,
    getFailoverHistory: providers.getFailoverHistory,
    getProviderPreferences: providers.getPreferences,
    saveProviderPreferences: providers.savePreferences,

    listSpaces: spaces.list,
    createSpace: spaces.create,
    patchSpace: spaces.patch,
    deleteSpace: spaces.delete,

    listComputePolicies: providers.listComputePolicies,
    createComputePolicy: providers.createComputePolicy,
    upsertComputePolicy: providers.upsertComputePolicy,
    deleteComputePolicy: providers.deleteComputePolicy,
    previewCompute: providers.previewCompute,

    getSpaceCompute: spaces.getCompute,
    putSpaceCompute: spaces.setCompute,

    getAgentBrain: agents.getBrain,
    putAgentBrain: agents.setBrain,
  };
}

export type ProvidersEndpoints = ReturnType<typeof createProvidersEndpoints>;
