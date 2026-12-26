import { useMutation, useQueries, useQuery, useQueryClient, type QueryClient } from "@tanstack/react-query";
import type {
  ConnectionPatch,
  InboundMemoryConfig,
  OpenSecondApi,
  PrivacyIntake,
  SpaceComputeView,
  SpaceComputeWrite,
  SpacesPage,
  SpaceWrite,
  TeammateImport,
} from "@/api";
import { api, syncEngine } from "@/services";
import { METADATA_GC_TIME_MS } from "./metadataCache";
import { queryKeys } from "./query";

/** The keys of what the Spaces switcher, the Apps screen and the privacy switches read. */
export const spaceKeys = {
  spaces: ["spaces"] as const,
  compute: (spaceId: number) => ["spaceCompute", spaceId] as const,
  connections: (space: number | null) => ["connections", space] as const,
  allConnections: ["connections"] as const,
  catalog: ["connectionsCatalog"] as const,
  privacyIntake: ["privacyIntake"] as const,
  externalMemory: ["externalMemory"] as const,
};

type Spaces = OpenSecondApi["spaces"];

/** The reads, as query options, so a test can run them on its own client. */
export const spaceQueries = {
  spaces: (endpoints: Spaces) => ({
    queryKey: spaceKeys.spaces,
    queryFn: ({ signal }: { signal?: AbortSignal }) => endpoints.list(signal),
    staleTime: 60_000,
    gcTime: METADATA_GC_TIME_MS,
  }),
  compute: (endpoints: Spaces, spaceId: number) => ({
    queryKey: spaceKeys.compute(spaceId),
    queryFn: ({ signal }: { signal?: AbortSignal }) => endpoints.compute(spaceId, signal),
    staleTime: 30_000,
  }),
  connections: (endpoints: Spaces, space: number | null) => ({
    queryKey: spaceKeys.connections(space),
    queryFn: ({ signal }: { signal?: AbortSignal }) => endpoints.connections(space === null ? {} : { space }, signal),
  }),
  catalog: (endpoints: Spaces) => ({
    queryKey: spaceKeys.catalog,
    queryFn: ({ signal }: { signal?: AbortSignal }) => endpoints.catalog(signal),
    staleTime: 5 * 60_000,
  }),
  privacyIntake: (endpoints: Spaces) => ({
    queryKey: spaceKeys.privacyIntake,
    queryFn: ({ signal }: { signal?: AbortSignal }) => endpoints.privacyIntake(signal),
  }),
  externalMemory: (endpoints: Spaces) => ({
    queryKey: spaceKeys.externalMemory,
    queryFn: ({ signal }: { signal?: AbortSignal }) => endpoints.externalMemory(signal),
  }),
};

/**
 * A switch that shows its new place at once and goes back if the server says no: the value under `key` is set before
 * the request, put back on failure, and read again after either way.
 */
function optimisticSwitch<T>(client: QueryClient, key: readonly unknown[], save: (value: T) => Promise<T>) {
  return {
    mutationFn: save,
    onMutate: async (value: T) => {
      await client.cancelQueries({ queryKey: key });
      const before = client.getQueryData<T | null>(key);
      client.setQueryData(key, value);
      return { before };
    },
    onError: (_error: unknown, _value: T, context: { before: T | null | undefined } | undefined) =>
      client.setQueryData(key, context?.before ?? null),
    onSuccess: (value: T) => client.setQueryData(key, value),
    onSettled: () => client.invalidateQueries({ queryKey: key }),
  };
}

/** The writes, as mutation options on a client, for the same reason. */
export const spaceMutations = {
  privacyIntake: (client: QueryClient, endpoints: Spaces) =>
    optimisticSwitch<PrivacyIntake>(client, spaceKeys.privacyIntake, (intake) => endpoints.setPrivacyIntake(intake)),
  externalMemory: (client: QueryClient, endpoints: Spaces) =>
    optimisticSwitch<InboundMemoryConfig>(client, spaceKeys.externalMemory, (config) => endpoints.setExternalMemory(config)),
  importTeammate: (client: QueryClient, endpoints: Spaces) => ({
    mutationFn: (request: TeammateImport) => endpoints.importTeammate(request),
    onSettled: () => client.invalidateQueries({ queryKey: queryKeys.allStates }),
  }),
  createSpace: (client: QueryClient, endpoints: Spaces) => ({
    mutationFn: (write: SpaceWrite) => endpoints.create(write),
    onSuccess: (created: Awaited<ReturnType<Spaces["create"]>>) => {
      client.setQueryData<SpacesPage | null>(spaceKeys.spaces, (prev) => {
        if (!prev) return { spaces: [created] };
        if (prev.spaces.some((s) => s.id === created.id)) return prev;
        return { spaces: [...prev.spaces, created] };
      });
    },
    onSettled: () =>
      Promise.all([client.invalidateQueries({ queryKey: spaceKeys.spaces }), client.invalidateQueries({ queryKey: queryKeys.allStates })]),
  }),
};

/** Every Space, the Personal Space first; `data` is null from a server without Spaces. */
export function useSpaces(enabled = true) {
  return useQuery({
    ...spaceQueries.spaces(api.spaces),
    queryFn: async ({ signal }) => {
      const page = await api.spaces.list(signal);
      const sid = syncEngine?.getActiveServerId?.();
      if (sid && page?.spaces) syncEngine.ingestSpaces(sid, page.spaces);
      return page;
    },
    initialData: () => syncEngine?.seedSpaces?.(),
    enabled,
  });
}

/** Every app account, or those usable from one Space; null from an older server. */
export function useConnections(space: number | null, enabled = true) {
  return useQuery({ ...spaceQueries.connections(api.spaces, space), enabled });
}

/** Everything you can connect; null from an older server (Browse then shows the catalog the app carries). */
export function useCatalog(enabled = true) {
  return useQuery({ ...spaceQueries.catalog(api.spaces), enabled });
}

/** Local only: whether what comes in from your apps stays on your computer; null from an older server. */
export function usePrivacyIntake(enabled = true) {
  return useQuery({ ...spaceQueries.privacyIntake(api.spaces), enabled });
}

/** Turns Local only on or off, shown at once and put back if the server says no. */
export function useSetPrivacyIntake() {
  return useMutation(spaceMutations.privacyIntake(useQueryClient(), api.spaces));
}

/** External memory sharing: off, and no Spaces in it, until you opt in; null from an older server. */
export function useExternalMemory(enabled = true) {
  return useQuery({ ...spaceQueries.externalMemory(api.spaces), enabled });
}

/** Saves the external memory switch and the Spaces opted in, shown at once and put back on failure. */
export function useSetExternalMemory() {
  return useMutation(spaceMutations.externalMemory(useQueryClient(), api.spaces));
}

/** Reads server-authoritative compute grants for one or more Spaces. */
export function useSpaceComputes(spaceIds: readonly number[], enabled = true) {
  const uniqueIds = Array.from(new Set(spaceIds.filter((id) => Number.isFinite(id) && id > 0)));
  return useQueries({
    queries: uniqueIds.map((spaceId) => ({
      ...spaceQueries.compute(api.spaces, spaceId),
      enabled,
    })),
  });
}

export interface ShareProviderToSpaceInput {
  device: string;
  instanceId: string;
  targetSpaceId: number;
  currentSpaces: readonly number[];
  spaceCompute: SpaceComputeView | null | undefined;
}

/** Shares an existing provider instance with `targetSpaceId` via connection bindings and explicit Space grants. */
export function useShareProviderToSpace() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: async ({
      device,
      instanceId,
      targetSpaceId,
      currentSpaces,
      spaceCompute,
    }: ShareProviderToSpaceInput): Promise<SpaceComputeView | null> => {
      const nextSpaces = Array.from(new Set([...currentSpaces, targetSpaceId]));
      const patch: ConnectionPatch = { spaces: nextSpaces };
      await api.spaces.patchConnection(`provider:${device}:${instanceId}`, patch);
      if (spaceCompute?.explicitGrants) {
        const grants = spaceCompute.grants ?? [];
        const hasGrant = grants.some((g) => g.device === device && g.instanceId === instanceId);
        if (!hasGrant) {
          const write: SpaceComputeWrite = {
            grants: [...grants, { device, instanceId }],
            ...(spaceCompute.defaultChatPolicyId ? { defaultChatPolicyId: spaceCompute.defaultChatPolicyId } : {}),
            workerPolicies: spaceCompute.workerPolicies ?? {},
          };
          return api.spaces.setCompute(targetSpaceId, write);
        }
      }
      return api.spaces.compute(targetSpaceId);
    },
    onSuccess: (updatedCompute: SpaceComputeView | null, vars: ShareProviderToSpaceInput) => {
      if (updatedCompute) {
        client.setQueryData(spaceKeys.compute(vars.targetSpaceId), updatedCompute);
      }
    },
    onSettled: async (_data, _error, vars) => {
      await Promise.all([
        client.invalidateQueries({ queryKey: spaceKeys.compute(vars.targetSpaceId) }),
        client.invalidateQueries({ queryKey: spaceKeys.allConnections }),
        client.invalidateQueries({ queryKey: queryKeys.providers }),
        client.invalidateQueries({ queryKey: queryKeys.allStates }),
      ]);
    },
  });
}

/** Adds a shared teammate by its slug; the state is read again so it shows on the home list. */
export function useImportTeammate() {
  return useMutation(spaceMutations.importTeammate(useQueryClient(), api.spaces));
}

/** Creates a shared Space and updates the cached Space list immediately. */
export function useCreateSpace() {
  const client = useQueryClient();
  const base = spaceMutations.createSpace(client, api.spaces);
  return useMutation({
    ...base,
    onSuccess: (created) => {
      base.onSuccess(created);
      const sid = syncEngine?.getActiveServerId?.();
      if (sid) syncEngine.ingestSpaces(sid, [created]);
    },
  });
}
