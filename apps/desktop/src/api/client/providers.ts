import type {
  AcpRegistryPage,
  AgentBrainView,
  AgentBrainWrite,
  ComputePoliciesPage,
  ComputePolicyView,
  ComputePolicyWrite,
  ComputePreviewRequest,
  ComputePreviewResponse,
  FailoverHistoryPage,
  FailoverHistoryQuery,
  PickerChange,
  PickerPage,
  PoolView,
  PoolWrite,
  PoolsPage,
  ProviderCreate,
  ProviderInstance,
  ProviderPatch,
  ProviderPreferences,
  ProviderWrite,
  ProvidersPage,
  RegistryInstallReply,
  RegistryInstallRequest,
  RegistryUpdateRequest,
  SpaceComputeView,
  SpaceComputeWrite,
  SpacePatch,
  SpaceView,
  SpaceWrite,
  SpacesPage,
} from "../types.ts";
import type { ApiTransport } from "./transport.ts";
import { T120, enc, providerPath } from "./types.ts";

export function createProvidersEndpoints(t: ApiTransport) {
  return {
    /** Every provider instance on every device, with its health, and the drivers the server knows. */
    getProviders(signal?: AbortSignal): Promise<ProvidersPage> {
      return t.get<ProvidersPage>("providers", undefined, { signal });
    },

    /** Changes an instance's label, accent (`""` clears it) or whether it may be picked; returns the instance as stored. */
    patchProvider(device: string, id: string, patch: ProviderPatch): Promise<ProviderInstance> {
      return t.patch<ProviderInstance>(providerPath(device, id), patch);
    },

    /** Adds an instance on a device; returns it as stored. */
    createProvider(create: ProviderCreate): Promise<ProviderInstance> {
      return t.post<ProviderInstance>("providers", create);
    },

    /** Rewrites an instance's settings: a key left out keeps its value. */
    putProvider(device: string, id: string, write: ProviderWrite): Promise<ProviderInstance> {
      return t.put<ProviderInstance>(providerPath(device, id), write);
    },

    deleteProvider(device: string, id: string): Promise<void> {
      return t.del<void>(providerPath(device, id));
    },

    /** Searches the host-compatible ACP Registry catalog for `device`. */
    getAcpRegistry(
      params?: { q?: string; device?: string; limit?: number; refresh?: boolean },
      signal?: AbortSignal,
    ): Promise<AcpRegistryPage> {
      return t.get<AcpRegistryPage>("acp-registry", params, signal && { signal });
    },

    /** Installs an ACP Registry agent on `device` (202 approval_required or 201 installed). */
    installRegistryProvider(device: string, body: RegistryInstallRequest): Promise<RegistryInstallReply> {
      return t.post<RegistryInstallReply>(providerPath(device, "registry"), body, T120);
    },

    /** Updates an installed ACP Registry agent on `device` (202 approval_required or 200 installed). */
    updateRegistryProvider(device: string, id: string, body: RegistryUpdateRequest): Promise<RegistryInstallReply> {
      return t.post<RegistryInstallReply>(`${providerPath(device, id)}/update`, body, T120);
    },

    /** The composer's model picker for a room: instances, their models, favourites and the selection. */
    getPicker(room: number, signal?: AbortSignal): Promise<PickerPage> {
      return t.get<PickerPage>(`rooms/${room}/picker`, undefined, { signal });
    },

    /** Changes a room's selection or favourites; returns the page as the server checked it. */
    putPicker(room: number, change: PickerChange): Promise<PickerPage> {
      return t.put<PickerPage>(`rooms/${room}/picker`, change);
    },

    getPools(signal?: AbortSignal): Promise<PoolsPage> {
      return t.get<PoolsPage>("pools", undefined, { signal });
    },

    getPool(id: string, signal?: AbortSignal): Promise<PoolView> {
      return t.get<PoolView>(`pools/${enc(id)}`, undefined, { signal });
    },

    createPool(body: PoolWrite): Promise<PoolView> {
      return t.post<PoolView>("pools", body);
    },

    updatePool(id: string, body: PoolWrite): Promise<PoolView> {
      return t.put<PoolView>(`pools/${enc(id)}`, body);
    },

    deletePool(id: string): Promise<void> {
      return t.del<void>(`pools/${enc(id)}`);
    },

    getFailoverHistory(query: FailoverHistoryQuery = {}, signal?: AbortSignal): Promise<FailoverHistoryPage> {
      return t.get<FailoverHistoryPage>(
        "pools/failover-history",
        {
          pool: query.pool || undefined,
          instance: query.instance || undefined,
          device: query.device || undefined,
          room: query.room,
          limit: query.limit,
          before: query.before,
        },
        { signal },
      );
    },

    getProviderPreferences(signal?: AbortSignal): Promise<ProviderPreferences> {
      return t.get<ProviderPreferences>("providers/preferences", undefined, { signal });
    },

    saveProviderPreferences(prefs: ProviderPreferences): Promise<ProviderPreferences> {
      return t.put<ProviderPreferences>("providers/preferences", prefs);
    },

    listSpaces(signal?: AbortSignal): Promise<SpacesPage> {
      return t.get<SpacesPage>("spaces", undefined, signal);
    },

    createSpace(request: SpaceWrite): Promise<SpaceView> {
      return t.post<SpaceView>("spaces", request);
    },

    patchSpace(id: number, patch: SpacePatch): Promise<SpaceView> {
      return t.patch<SpaceView>(`spaces/${enc(id)}`, patch);
    },

    deleteSpace(id: number): Promise<void> {
      return t.del<void>(`spaces/${enc(id)}`);
    },

    listComputePolicies(signal?: AbortSignal): Promise<ComputePoliciesPage> {
      return t.get<ComputePoliciesPage>("compute/policies", undefined, signal);
    },

    createComputePolicy(policy: ComputePolicyWrite): Promise<ComputePolicyView> {
      return t.post<ComputePolicyView>("compute/policies", policy);
    },

    upsertComputePolicy(id: string, policy: ComputePolicyWrite): Promise<ComputePolicyView> {
      return t.put<ComputePolicyView>(`compute/policies/${enc(id)}`, policy);
    },

    deleteComputePolicy(id: string): Promise<void> {
      return t.del<void>(`compute/policies/${enc(id)}`);
    },

    previewCompute(request: ComputePreviewRequest, signal?: AbortSignal): Promise<ComputePreviewResponse> {
      return t.post<ComputePreviewResponse>("compute/preview", request, signal);
    },

    getSpaceCompute(spaceId: number, signal?: AbortSignal): Promise<SpaceComputeView> {
      return t.get<SpaceComputeView>(`spaces/${enc(spaceId)}/compute`, undefined, signal);
    },

    putSpaceCompute(spaceId: number, body: SpaceComputeWrite): Promise<SpaceComputeView> {
      return t.put<SpaceComputeView>(`spaces/${enc(spaceId)}/compute`, body);
    },

    getAgentBrain(agentId: string, signal?: AbortSignal): Promise<AgentBrainView> {
      return t.get<AgentBrainView>(`agents/${enc(agentId)}/brain`, undefined, signal);
    },

    putAgentBrain(agentId: string, body: AgentBrainWrite): Promise<AgentBrainView> {
      return t.put<AgentBrainView>(`agents/${enc(agentId)}/brain`, body);
    },
  };
}

export type ProvidersEndpoints = ReturnType<typeof createProvidersEndpoints>;
