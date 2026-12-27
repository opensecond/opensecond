import type { Agent, AgentInfoResponse, ChatPage, GroupInfoResponse } from "@opensecond/api-types";
import { ENTITY_KINDS, type MirrorRoomRecord, type MirrorThreadRecord } from "./mappers";
import type { MirrorDb } from "./mirrorDb";
import {
  DEFAULT_METADATA_FRESH_TTL_MS,
  extractInlineImagePaths,
  isMetadataFresh,
  isRoomCacheFresh,
  resolveNetworkPrefetchBudget,
  selectPrefetchRoomIds,
} from "./prefetchPolicy";

export { extractInlineImagePaths, isRoomCacheFresh, selectPrefetchRoomIds };

/** Default WebP thumbnail width for background idle prefetch (matches canonical single-photo chat width: 480px). */
export const DEFAULT_PREFETCH_THUMB_WIDTH = 480;

export interface IdlePrefetchApi {
  agents: {
    list(signal?: AbortSignal): Promise<Agent[]>;
    info(id: string, signal?: AbortSignal): Promise<AgentInfoResponse>;
  };
  scopes: {
    groupInfo(room: number, signal?: AbortSignal): Promise<GroupInfoResponse>;
  };
  chat: {
    history(room: number, page: { after: number }, signal?: AbortSignal): Promise<ChatPage>;
  };
}

export interface PrefetchImageLoader {
  load(path: string, options?: { thumbWidth?: number; thumbFormat?: "webp" | "jpeg" | null; signal?: AbortSignal }): Promise<string>;
}

export interface IdlePrefetchOptions {
  mirror: MirrorDb;
  api: IdlePrefetchApi;
  imageLoader?: PrefetchImageLoader;
  isIdle?: () => boolean;
  isCellular?: () => boolean;
  isSlowConnection?: () => boolean;
  getRttMs?: () => number | null;
  hasActiveTurn?: () => boolean;
  hasPendingSend?: () => boolean;
  metadataFreshTtlMs?: number;
  concurrency?: number;
  idleDelayMs?: number;
  topRoomsCount?: number;
  maxPrefetchRooms?: number;
  targetMessagesPerRoom?: number;
  thumbWidth?: number;
  prefetchCooldownMs?: number;
  onDataUpdated?: (serverId: string, updatedRoomIds?: readonly number[]) => void;
  now?: () => number;
  timers?: Pick<typeof globalThis, "setTimeout" | "clearTimeout">;
}

async function runBounded<T>(
  items: readonly T[],
  concurrency: number,
  signal: AbortSignal,
  shouldStop: () => boolean,
  worker: (item: T) => Promise<void>,
): Promise<boolean> {
  let cursor = 0;
  let abortedForContention = false;
  const count = Math.max(1, Math.min(concurrency, items.length));
  await Promise.all(
    Array.from({ length: count }, async () => {
      while (!signal.aborted && cursor < items.length) {
        if (shouldStop()) {
          abortedForContention = true;
          return;
        }
        const idx = cursor;
        cursor += 1;
        await worker(items[idx]!);
      }
    }),
  );
  return abortedForContention;
}

/**
 * Network-aware, non-contending background idle prefetcher hydrating Agent Info records, Group Info
 * rosters, Tier-1 active channels/DMs (with optional WebP thumbnails), and Tier-2 recent rooms and
 * task threads into SQLite using async bulk writes.
 *
 * Throttles/skips thumbnails and caps to top Tier-1 rooms on slow cellular / poor RTT, pauses
 * immediately during active turns or pending sends, and avoids redundant N+1 metadata fetches while fresh.
 */
export function createIdlePrefetcher(options: IdlePrefetchOptions) {
  const {
    mirror,
    api,
    imageLoader,
    isIdle = () => true,
    isCellular = () => false,
    isSlowConnection = () => false,
    getRttMs = () => null,
    hasActiveTurn = () => false,
    hasPendingSend = () => false,
    metadataFreshTtlMs = DEFAULT_METADATA_FRESH_TTL_MS,
    concurrency = 2,
    idleDelayMs = 400,
    topRoomsCount = 5,
    maxPrefetchRooms = 48,
    targetMessagesPerRoom = 50,
    thumbWidth = DEFAULT_PREFETCH_THUMB_WIDTH,
    prefetchCooldownMs = 60_000,
    onDataUpdated,
    now = () => Date.now(),
    timers = globalThis,
  } = options;

  const lastCompletedAt = new Map<string, number>();
  const lastAgentsListAt = new Map<string, number>();
  let pendingTimer: ReturnType<typeof setTimeout> | undefined;
  let activeController: AbortController | null = null;
  let activeRun: Promise<void> | null = null;

  function isContending(): boolean {
    return hasActiveTurn() || hasPendingSend();
  }

  function cancel(): void {
    if (pendingTimer !== undefined) {
      timers.clearTimeout(pendingTimer);
      pendingTimer = undefined;
    }
    if (activeController) {
      activeController.abort();
      activeController = null;
    }
  }

  async function runNow(serverId: string, activeRoomId?: number, externalSignal?: AbortSignal): Promise<void> {
    if (activeRun) return activeRun;
    if (isContending()) return;

    const controller = new AbortController();
    activeController = controller;
    const abortFromExternal = () => controller.abort(externalSignal?.reason);
    externalSignal?.addEventListener("abort", abortFromExternal, { once: true });

    const task = (async () => {
      const signal = controller.signal;
      let changed = false;
      let contended = false;

      const checkContention = (): boolean => {
        if (signal.aborted) return true;
        if (isContending()) {
          contended = true;
          controller.abort();
          return true;
        }
        return false;
      };

      const budget = resolveNetworkPrefetchBudget({
        isCellular: isCellular(),
        isSlowConnection: isSlowConnection(),
        rttMs: getRttMs(),
        defaultTopRooms: topRoomsCount,
        defaultMaxRooms: maxPrefetchRooms,
        defaultConcurrency: concurrency,
      });

      // 1. Agent Info metadata (skipped on slow/cellular when cached or while full info / Wave 2 summary is fresh).
      const cachedAgents = mirror.listAgents(serverId);
      const cachedAgentInfoById = new Map(
        mirror.listEntitiesByKind<AgentInfoResponse>(serverId, ENTITY_KINDS.AGENT_INFO).map((e) => [e.entityKey, e]),
      );
      const cachedAgentSummaryById = new Map(mirror.listEntitiesByKind(serverId, ENTITY_KINDS.AGENT_SUMMARY).map((e) => [e.entityKey, e]));
      const shouldFetchAgentMetadata = budget.prefetchMetadataNPlusOne || cachedAgents.length === 0;
      const nowMs = now();
      const lastListMs = lastAgentsListAt.get(serverId);
      const agentsListFresh =
        cachedAgents.length > 0 &&
        ((lastListMs !== undefined && isMetadataFresh(new Date(lastListMs).toISOString(), nowMs, metadataFreshTtlMs)) ||
          cachedAgents.every(
            (a) =>
              isMetadataFresh(a.updatedAt, nowMs, metadataFreshTtlMs) ||
              isMetadataFresh(cachedAgentSummaryById.get(a.id)?.updatedAt, nowMs, metadataFreshTtlMs),
          ));

      if (shouldFetchAgentMetadata && !checkContention()) {
        let agents: Agent[] = [];
        if (!agentsListFresh) {
          try {
            agents = await api.agents.list(signal);
            if (!signal.aborted) {
              lastAgentsListAt.set(serverId, now());
              if (agents.length > 0) {
                mirror.upsertAgents(serverId, agents);
                changed = true;
              }
            }
          } catch {
            // Older server or transient error: fall back to already-mirrored agents.
          }
        }
        const agentIds = [...new Set([...agents.map((a) => a.id), ...cachedAgents.map((a) => a.id)])].filter((agentId) => {
          const cachedInfo = cachedAgentInfoById.get(agentId);
          const cachedSummary = cachedAgentSummaryById.get(agentId);
          const checkNow = now();
          return (
            !isMetadataFresh(cachedInfo?.updatedAt, checkNow, metadataFreshTtlMs) &&
            !isMetadataFresh(cachedSummary?.updatedAt, checkNow, metadataFreshTtlMs)
          );
        });
        if (agentIds.length > 0) {
          contended =
            (await runBounded(agentIds, budget.concurrency, signal, checkContention, async (agentId) => {
              try {
                const info: AgentInfoResponse = await api.agents.info(agentId, signal);
                if (!signal.aborted) {
                  mirror.upsertAgents(serverId, [info]);
                  mirror.upsertEntity(serverId, {
                    kind: ENTITY_KINDS.AGENT_INFO,
                    entityKey: agentId,
                    roomId: info.dmRoomId ?? null,
                    payload: info,
                  });
                  changed = true;
                }
              } catch {
                // Individual agent info missing/404: continue prefetching others.
              }
            })) || contended;
        }
      }

      if (checkContention()) return;

      // 2. Group Info rosters (deduplicated and skipped when full info or Wave 2 summary is fresh, or on slow/cellular links).
      const allRooms = mirror.listRooms(serverId).filter((r) => !r.archived);
      const cachedGroupInfoByRoom = new Map(
        mirror.listEntitiesByKind<GroupInfoResponse>(serverId, ENTITY_KINDS.GROUP_INFO).map((e) => [e.entityKey, e]),
      );
      const cachedGroupSummaryByRoom = new Map(
        mirror.listEntitiesByKind(serverId, ENTITY_KINDS.GROUP_SUMMARY).map((e) => [e.entityKey, e]),
      );
      if (budget.prefetchMetadataNPlusOne) {
        const seenGroupIds = new Set<number>();
        const staleGroupRooms = allRooms.filter((r) => {
          if (r.kind !== "ongoing" || seenGroupIds.has(r.id)) return false;
          seenGroupIds.add(r.id);
          const roomKey = String(r.id);
          const cachedInfo = cachedGroupInfoByRoom.get(roomKey);
          const cachedSummary = cachedGroupSummaryByRoom.get(roomKey);
          const checkNow = now();
          return (
            !isMetadataFresh(cachedInfo?.updatedAt, checkNow, metadataFreshTtlMs) &&
            !isMetadataFresh(cachedSummary?.updatedAt, checkNow, metadataFreshTtlMs)
          );
        });
        if (staleGroupRooms.length > 0) {
          contended =
            (await runBounded(staleGroupRooms, budget.concurrency, signal, checkContention, async (room) => {
              try {
                const groupInfo: GroupInfoResponse = await api.scopes.groupInfo(room.id, signal);
                if (!signal.aborted) {
                  mirror.upsertRooms(serverId, [
                    {
                      ...room.data,
                      id: groupInfo.room,
                      name: groupInfo.name,
                      kind: groupInfo.kind,
                      visibility: groupInfo.visibility,
                      space: groupInfo.spaceId,
                      active: !groupInfo.archived,
                      starred: groupInfo.starred,
                      groupBrief: groupInfo.groupBrief ?? null,
                      groupBriefVersion: groupInfo.groupBriefVersion ?? 0,
                      groupBriefUpdatedBy: groupInfo.groupBriefUpdatedBy ?? null,
                      leadAgentId: groupInfo.leadAgentId ?? null,
                    },
                  ]);
                  mirror.replaceRoomMembers(serverId, groupInfo.room, groupInfo.members);
                  mirror.upsertEntity(serverId, {
                    kind: ENTITY_KINDS.GROUP_INFO,
                    entityKey: String(groupInfo.room),
                    roomId: groupInfo.room,
                    payload: groupInfo,
                  });
                  changed = true;
                }
              } catch {
                // Older server or inaccessible group: skip cleanly.
              }
            })) || contended;
        }
      }

      if (checkContention()) return;

      // 3. Tier-1 channels/DMs (messages + optional WebP thumbnails) and Tier-2 recent rooms & task threads.
      const allThreads = mirror.listThreads(serverId);
      const roomById = new Map<number, MirrorRoomRecord>();
      for (const r of allRooms) roomById.set(r.id, r);
      const threadByRoomId = new Map<number, MirrorThreadRecord>();
      for (const t of allThreads) {
        const rid = t.roomId ?? t.id;
        if (rid > 0) threadByRoomId.set(rid, t);
      }
      const { roomIds: prefetchRoomIds, thumbnailRoomIds } = selectPrefetchRoomIds({
        rooms: allRooms,
        threads: allThreads,
        activeRoomId,
        topRoomsCount: budget.topRoomsCount,
        maxPrefetchRooms: budget.maxPrefetchRooms,
      });

      const updatedRoomIds = new Set<number>();
      const imagePaths = new Set<string>();
      contended =
        (await runBounded(prefetchRoomIds, budget.concurrency, signal, checkContention, async (roomId) => {
          const room = roomById.get(roomId) ?? mirror.getRoom(serverId, roomId);
          const thread = threadByRoomId.get(roomId) ?? null;
          const cached = mirror.listMessages(serverId, roomId, targetMessagesPerRoom);
          let msgs = cached;
          if (!isRoomCacheFresh(room, thread, cached)) {
            try {
              const after =
                cached.length >= targetMessagesPerRoom || (cached.length > 0 && room?.hasEarlier === false)
                  ? (room?.newestLoadedMsgId ?? cached.at(-1)?.id ?? 0)
                  : 0;
              const page: ChatPage = await api.chat.history(roomId, { after }, signal);
              if (!signal.aborted && page.chat.length > 0) {
                await mirror.upsertMessagesAsync(serverId, roomId, page.chat, {
                  hasEarlier: after === 0 ? page.chat.length >= 60 : undefined,
                });
                msgs = mirror.listMessages(serverId, roomId, targetMessagesPerRoom);
                updatedRoomIds.add(roomId);
                changed = true;
              } else if (!signal.aborted && after === 0 && page.chat.length === 0 && room !== null) {
                mirror.updateRoomPagination(serverId, roomId, { hasEarlier: false });
              }
            } catch {
              // Skip room on error so remaining rooms and task threads still prefetch.
            }
          }
          if (budget.prefetchThumbnails && thumbnailRoomIds.has(roomId)) {
            for (const path of extractInlineImagePaths(msgs)) {
              if (imagePaths.size >= budget.maxThumbnailCount) break;
              imagePaths.add(path);
            }
          }
        })) || contended;

      if (checkContention()) return;

      if (budget.prefetchThumbnails && imageLoader && imagePaths.size > 0) {
        contended =
          (await runBounded([...imagePaths], budget.concurrency, signal, checkContention, async (path) => {
            try {
              await imageLoader.load(path, { thumbWidth, thumbFormat: "webp", signal });
            } catch {
              // Thumbnail prefetch is best-effort.
            }
          })) || contended;
      }

      if (!signal.aborted && !contended) {
        lastCompletedAt.set(serverId, now());
        if (changed) {
          onDataUpdated?.(serverId, [...updatedRoomIds]);
        }
      }
    })().finally(() => {
      externalSignal?.removeEventListener("abort", abortFromExternal);
      if (activeController === controller) activeController = null;
      activeRun = null;
    });

    activeRun = task;
    return task;
  }

  function schedule(serverId: string, activeRoomId?: number): void {
    const last = lastCompletedAt.get(serverId);
    if (last !== undefined && now() - last < prefetchCooldownMs) {
      return;
    }
    if (pendingTimer !== undefined) {
      timers.clearTimeout(pendingTimer);
    }
    pendingTimer = timers.setTimeout(() => {
      pendingTimer = undefined;
      if (!isIdle() || isContending()) return;
      runNow(serverId, activeRoomId).catch(() => undefined);
    }, idleDelayMs);
  }

  function resetCooldown(serverId?: string): void {
    if (serverId === undefined) {
      lastCompletedAt.clear();
      lastAgentsListAt.clear();
    } else {
      lastCompletedAt.delete(serverId);
      lastAgentsListAt.delete(serverId);
    }
  }

  return {
    schedule,
    runNow,
    cancel,
    resetCooldown,
  };
}

export type IdlePrefetcher = ReturnType<typeof createIdlePrefetcher>;
