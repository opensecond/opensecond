import type { ClientPerfBuffer } from "@opensecond/client-kernel/perf";
import type { QueryClient } from "@tanstack/react-query";
import type { OpsReportOutboxPayload } from "@opensecond/client-sync/outbox";
import {
  createSyncEngine as createCoreSyncEngine,
  type CachedRoomChat,
  type LegacySnapshotAdapter,
  type MirrorStoreState,
  type OutboxHandler,
  type SyncEngine,
  type SyncEngineDeps as CoreSyncEngineDeps,
  type SyncEngineDraftTarget,
  type SyncQueryBridge,
} from "@opensecond/client-sync/syncEngine";
import type { OpenSecondState } from "@/api";
import { getNativeCryptoBackend } from "@/connect/nativeCrypto";
import { mobilePerf } from "@/state/clientPerf";
import { queryKeys } from "@/state/query";
import { drainPushPreHydration, type DrainPushPreHydrationResult, type PreHydrationStorageAdapter } from "./pushPreHydration";

const SPACES_QUERY_KEY = ["spaces"] as const;

export type { CachedRoomChat, LegacySnapshotAdapter, MirrorStoreState, SyncEngine, SyncEngineDraftTarget, SyncQueryBridge };

export type SyncEngineDeps = Omit<CoreSyncEngineDeps<DrainPushPreHydrationResult>, "queryBridge" | "drainPushPreHydration"> & {
  queryClient: QueryClient;
  queryBridge?: SyncQueryBridge;
  pushPreHydrationStorage?: PreHydrationStorageAdapter;
  perf?: ClientPerfBuffer;
};

/** Adapts React Query's `QueryClient` to the framework-neutral `SyncQueryBridge` interface. */
export function createReactQuerySyncBridge(queryClient: QueryClient): SyncQueryBridge {
  return {
    getRoomState: (roomId) => queryClient.getQueryData<OpenSecondState>(queryKeys.state(roomId)),
    setRoomState: (roomId, updater) => {
      queryClient.setQueryData<OpenSecondState>(queryKeys.state(roomId), updater);
    },
    updateAllRoomStates: (updater) => {
      queryClient.setQueriesData<OpenSecondState>({ queryKey: queryKeys.allStates }, updater);
    },
    removeRoomState: (roomId) => {
      queryClient.removeQueries({ queryKey: queryKeys.state(roomId) });
    },
    invalidateRoomState: (roomId) => {
      queryClient.invalidateQueries({ queryKey: queryKeys.state(roomId) }).catch(() => undefined);
    },
    setSpaces: (page) => {
      queryClient.setQueryData(SPACES_QUERY_KEY, page);
    },
    setAgents: (agents) => {
      queryClient.setQueryData(queryKeys.agents, agents);
    },
    setAgentInfo: (agentId, info) => {
      queryClient.setQueryData(queryKeys.agentInfo(agentId), info);
    },
    setGroupInfo: (roomId, info) => {
      queryClient.setQueryData(queryKeys.groupInfo(roomId), info);
    },
    invalidateWorkItem: (threadId) => {
      queryClient.invalidateQueries({ queryKey: queryKeys.allIssuesBoards }).catch(() => undefined);
      queryClient.invalidateQueries({ queryKey: queryKeys.workItemDetail(threadId) }).catch(() => undefined);
    },
  };
}

/** Adapts the ops reports API to the pluggable `OutboxHandler` contract for `"report_ops"` mutations. */
export function createOpsReportOutboxHandler(ops: NonNullable<CoreSyncEngineDeps["api"]["ops"]>): OutboxHandler {
  return async (_serverId, item) => {
    const payload = JSON.parse(item.payloadJson) as OpsReportOutboxPayload;
    const res = await ops.createReport({
      messageId: payload.messageId,
      ...(payload.note ? { note: payload.note } : {}),
      includeContext: payload.includeContext,
      digestVersion: payload.digestVersion,
      previewDigest: payload.previewDigest,
      ...(payload.excerptDigest ? { excerptDigest: payload.excerptDigest } : {}),
      clientReportId: payload.clientReportId,
      clientReportedAt: payload.clientReportedAt,
      ...(payload.previousReportId != null ? { previousReportId: payload.previousReportId } : {}),
      ...(payload.telemetry ? { telemetry: payload.telemetry } : {}),
    });
    return { opsReportResponse: res };
  };
}

/** Thin Mobile adapter binding `@opensecond/client-sync`'s `createSyncEngine` to React Query, native Zstd, and push pre-hydration. */
export function createSyncEngine(deps: SyncEngineDeps): SyncEngine {
  const { queryClient, queryBridge, pushPreHydrationStorage, decompressZstd, perf = mobilePerf, outboxHandlers, api, ...rest } = deps;
  const resolvedOutboxHandlers: Record<string, OutboxHandler> | undefined =
    outboxHandlers?.report_ops || !api.ops
      ? outboxHandlers
        ? { ...outboxHandlers }
        : undefined
      : {
          ...outboxHandlers,
          report_ops: createOpsReportOutboxHandler(api.ops),
        };
  // Strip deprecated `api.ops` when `"report_ops"` is routed through `outboxHandlers`.
  const { ops: legacyOps, ...apiWithoutOps } = api;
  const coreApi = legacyOps && resolvedOutboxHandlers?.report_ops ? apiWithoutOps : api;
  const engine = createCoreSyncEngine<DrainPushPreHydrationResult>({
    ...rest,
    api: coreApi,
    ...(resolvedOutboxHandlers ? { outboxHandlers: resolvedOutboxHandlers } : {}),
    queryBridge: queryBridge ?? createReactQuerySyncBridge(queryClient),
    decompressZstd: decompressZstd ?? ((data) => getNativeCryptoBackend().decompressZstd(data)),
    drainPushPreHydration: pushPreHydrationStorage
      ? (serverId) =>
          drainPushPreHydration({
            storage: pushPreHydrationStorage,
            mirror: deps.mirror,
            serverId,
            defaultServerId: serverId,
          })
      : undefined,
  });

  let hadHomeConnection = engine.mirrorStore.getState().homeFollowing;
  const unsubscribePerf = engine.mirrorStore.subscribe((now, before) => {
    if (now.serverId !== before.serverId) {
      hadHomeConnection = now.homeFollowing;
      return;
    }
    if (!before.homeFollowing && now.homeFollowing) {
      if (hadHomeConnection) {
        perf.incrementCounter("sse_reconnect");
      }
      hadHomeConnection = true;
    }
  });

  return {
    ...engine,
    dispose() {
      unsubscribePerf();
      engine.dispose();
    },
  };
}
