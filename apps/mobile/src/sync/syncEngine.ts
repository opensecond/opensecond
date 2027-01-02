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
  type SyncEngineApi,
  type SyncEngineDeps as CoreSyncEngineDeps,
  type SyncEngineDraftTarget,
  type SyncQueryBridge,
} from "@opensecond/client-sync/syncEngine";
import { createTasksMirrorStore } from "@opensecond/ext-tasks/mirror";
import type { Agent, AgentInfoResponse, AgentInfoUpdateRequest, OpenSecondHttp, OpenSecondState } from "@/api";
import { getNativeCryptoBackend } from "@/connect/nativeCrypto";
import { mobilePerf } from "@/state/clientPerf";
import { queryKeys } from "@/state/query";
import { CREATE_TASK_OUTBOX_KIND, type CreateTaskMutationPayload } from "./outbox";
import { drainPushPreHydration, type DrainPushPreHydrationResult, type PreHydrationStorageAdapter } from "./pushPreHydration";

const SPACES_QUERY_KEY = ["spaces"] as const;

export type { CachedRoomChat, LegacySnapshotAdapter, MirrorStoreState, SyncEngine, SyncEngineDraftTarget, SyncQueryBridge };

export type MobileSyncEngineApi = Omit<SyncEngineApi, "agents"> & {
  http?: OpenSecondHttp;
  agents?: SyncEngineApi["agents"];
};

export type SyncEngineDeps = Omit<CoreSyncEngineDeps<DrainPushPreHydrationResult>, "queryBridge" | "drainPushPreHydration" | "api"> & {
  api: MobileSyncEngineApi;
  queryClient: QueryClient;
  queryBridge?: SyncQueryBridge;
  pushPreHydrationStorage?: PreHydrationStorageAdapter;
  perf?: ClientPerfBuffer;
};

function createFallbackAgentsSyncApi(http?: OpenSecondHttp): SyncEngineApi["agents"] {
  if (!http) {
    return {
      list: async () => [],
      info: async () => {
        throw new Error("Agent info transport unavailable");
      },
      updateInfo: async () => {
        throw new Error("Agent info transport unavailable");
      },
    };
  }
  return {
    list: async (signal?: AbortSignal) => {
      const page = await http.get<{ agents?: Agent[] }>("/api/agents", undefined, { signal });
      return page.agents ?? [];
    },
    info: (id: string, signal?: AbortSignal) =>
      http.get<AgentInfoResponse>(`/api/agents/${encodeURIComponent(id)}/info`, undefined, { signal }),
    updateInfo: (id: string, request: AgentInfoUpdateRequest) =>
      http.patch<AgentInfoResponse>(`/api/agents/${encodeURIComponent(id)}/info`, request),
  };
}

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
  };
}

/** Adapts task creation (`POST /api/settings` `taskCreate`) to the pluggable `OutboxHandler` contract for `"create_task"` mutations. */
export function createCreateTaskOutboxHandler(sendTask: (title: string) => Promise<unknown>): OutboxHandler {
  return async (_serverId, item) => {
    const payload = JSON.parse(item.payloadJson) as CreateTaskMutationPayload;
    const title = typeof payload?.title === "string" ? payload.title.trim() : "";
    if (!title) return;
    await sendTask(title);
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
  const { ops: legacyOps, agents: providedAgents, ...apiWithoutOps } = api;
  const resolvedAgents = providedAgents ?? createFallbackAgentsSyncApi(api.http);
  const coreApi: SyncEngineApi = {
    ...(legacyOps && resolvedOutboxHandlers?.report_ops ? apiWithoutOps : { ...apiWithoutOps, ...(legacyOps ? { ops: legacyOps } : {}) }),
    agents: resolvedAgents,
  };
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

  const tasksMirror = createTasksMirrorStore(deps.mirror);
  const disposeCreateTaskHandler =
    !resolvedOutboxHandlers?.[CREATE_TASK_OUTBOX_KIND] && api.settings
      ? engine.registerOutboxHandler(
          CREATE_TASK_OUTBOX_KIND,
          createCreateTaskOutboxHandler((title) => api.settings!.apply({ taskCreate: title })),
        )
      : undefined;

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
    if (now.threads !== before.threads) {
      const prevById = new Map(before.threads.map((t) => [t.id, t]));
      const nextById = new Map(now.threads.map((t) => [t.id, t]));
      const changedIds = new Set<number>();
      for (const [id, nextThread] of nextById) {
        const prevThread = prevById.get(id);
        if (!prevThread || prevThread.updatedAt !== nextThread.updatedAt || prevThread.detailFetchedAt !== nextThread.detailFetchedAt) {
          changedIds.add(id);
        }
      }
      for (const id of prevById.keys()) {
        if (!nextById.has(id)) changedIds.add(id);
      }
      if (changedIds.size > 0) {
        queryClient.invalidateQueries({ queryKey: queryKeys.allIssuesBoards }).catch(() => undefined);
        for (const threadId of changedIds) {
          queryClient.invalidateQueries({ queryKey: queryKeys.workItemDetail(threadId) }).catch(() => undefined);
        }
      }
    }
  });

  return {
    ...engine,
    handleSseEntityEvent(serverId, event) {
      engine.handleSseEntityEvent(serverId, event);
      if (event.kind === "thread_updated") {
        if (event.deleted) {
          tasksMirror.deleteWorkItem(serverId, event.threadId);
        }
        queryClient.invalidateQueries({ queryKey: queryKeys.allIssuesBoards }).catch(() => undefined);
        queryClient.invalidateQueries({ queryKey: queryKeys.workItemDetail(event.threadId) }).catch(() => undefined);
      }
    },
    ingestThreadDetail(serverId, detail, etag) {
      engine.ingestThreadDetail(serverId, detail, etag);
      if (detail.workItemDetail) {
        tasksMirror.saveWorkItemDetail(serverId, detail.workItemDetail, etag);
      }
    },
    dispose() {
      disposeCreateTaskHandler?.();
      unsubscribePerf();
      engine.dispose();
    },
  };
}
