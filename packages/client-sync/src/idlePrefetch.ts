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
  canNetwork?: () => boolean;
  isOffline?: () => boolean;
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
 * immediately on pending sends, pauses heavy metadata & thumbnail downloads during active streaming
 * turns while keeping lightweight text message hydration running at concurrency 1, and avoids
 * redundant N+1 metadata fetches while fresh.
 */
export function createIdlePrefetcher(options: IdlePrefetchOptions) {
  const {
    mirror,
    api,
    imageLoader,
    isIdle = () => true,
    canNetwork = () => true,
    isOffline = () => false,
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
  const inFlightRooms = new Map<string, Promise<boolean>>();
  const priorityControllers = new Set<AbortController>();
  let pendingTimer: ReturnType<typeof setTimeout> | undefined;
  let activeController: AbortController | null = null;
  let metaController: AbortController | null = null;
  let thumbController: AbortController | null = null;
  let activeRun: Promise<void> | null = null;

  function isHardContending(): boolean {
    return hasPendingSend() || isOffline() || !canNetwork();
  }

  function cancelThumbnails(): void {
    if (metaController) {
      metaController.abort();
      metaController = null;
    }
    if (thumbController) {
      thumbController.abort();
      thumbController = null;
    }
  }

  function cancel(): void {
    if (pendingTimer !== undefined) {
      timers.clearTimeout(pendingTimer);
      pendingTimer = undefined;
    }
    cancelThumbnails();
    if (activeController) {
      activeController.abort();
      activeController = null;
    }
    for (const controller of priorityControllers) {
      controller.abort();
    }
    priorityControllers.clear();
  }

  function hydrateRoomHistory(
    serverId: string,
    roomId: number,
    roomHint: MirrorRoomRecord | null,
    threadHint: MirrorThreadRecord | null,
    signal: AbortSignal,
  ): Promise<boolean> {
    const key = `${serverId}:${roomId}`;
    const existing = inFlightRooms.get(key);
    if (existing) return existing;

    const room = roomHint ?? mirror.getRoom(serverId, roomId);
    const thread = threadHint ?? mirror.getThread(serverId, roomId);
    const cached = mirror.listMessages(serverId, roomId, targetMessagesPerRoom);
    if (isRoomCacheFresh(room, thread, cached)) {
      return Promise.resolve(false);
    }

    const work = (async () => {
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
          return true;
        }
        if (!signal.aborted && after === 0 && page.chat.length === 0 && room !== null) {
          mirror.updateRoomPagination(serverId, roomId, { hasEarlier: false });
        }
        return false;
      } catch {
        // Skip room on error so remaining rooms and task threads still prefetch.
        return false;
      }
    })().finally(() => {
      inFlightRooms.delete(key);
    });

    inFlightRooms.set(key, work);
    return work;
  }

  async function runNow(serverId: string, activeRoomId?: number, externalSignal?: AbortSignal): Promise<void> {
    if (activeRun) return activeRun;
    if (isHardContending()) return;

    const controller = new AbortController();
    activeController = controller;
    const abortFromExternal = () => controller.abort(externalSignal?.reason);
    externalSignal?.addEventListener("abort", abortFromExternal, { once: true });

    const task = (async () => {
      const signal = controller.signal;
      let changed = false;
      let hardContended = false;
      let skippedForActiveTurn = false;

      const checkHardContention = (): boolean => {
        if (signal.aborted) return true;
        if (isHardContending()) {
          hardContended = true;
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

      const allRooms = mirror.listRooms(serverId).filter((r) => !r.archived);

      // 1 & 2. Heavy N+1 Agent Info & Group Info metadata (skipped/paused during active turns or on slow/cellular links).
      if (hasActiveTurn()) {
        skippedForActiveTurn = true;
      } else {
        const localMetaController = new AbortController();
        metaController = localMetaController;
        const abortMetaFromParent = () => localMetaController.abort(signal.reason);
        signal.addEventListener("abort", abortMetaFromParent, { once: true });
        const checkMetaStop = (): boolean => {
          if (checkHardContention()) {
            localMetaController.abort();
            return true;
          }
          if (localMetaController.signal.aborted) {
            skippedForActiveTurn = true;
            return true;
          }
          if (hasActiveTurn()) {
            skippedForActiveTurn = true;
            localMetaController.abort();
            return true;
          }
          return false;
        };

        try {
          const cachedAgents = mirror.listAgents(serverId);
          const cachedAgentInfoById = new Map(
            mirror.listEntitiesByKind<AgentInfoResponse>(serverId, ENTITY_KINDS.AGENT_INFO).map((e) => [e.entityKey, e]),
          );
          const cachedAgentSummaryById = new Map(
            mirror.listEntitiesByKind(serverId, ENTITY_KINDS.AGENT_SUMMARY).map((e) => [e.entityKey, e]),
          );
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

          if (shouldFetchAgentMetadata && !checkMetaStop()) {
            let agents: Agent[] = [];
            if (!agentsListFresh) {
              try {
                agents = await api.agents.list(localMetaController.signal);
                if (!localMetaController.signal.aborted) {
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
              await runBounded(agentIds, budget.concurrency, localMetaController.signal, checkMetaStop, async (agentId) => {
                try {
                  const info: AgentInfoResponse = await api.agents.info(agentId, localMetaController.signal);
                  if (!localMetaController.signal.aborted) {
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
              });
            }
          }

          if (!checkMetaStop() && budget.prefetchMetadataNPlusOne) {
            const cachedGroupInfoByRoom = new Map(
              mirror.listEntitiesByKind<GroupInfoResponse>(serverId, ENTITY_KINDS.GROUP_INFO).map((e) => [e.entityKey, e]),
            );
            const cachedGroupSummaryByRoom = new Map(
              mirror.listEntitiesByKind(serverId, ENTITY_KINDS.GROUP_SUMMARY).map((e) => [e.entityKey, e]),
            );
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
              await runBounded(staleGroupRooms, budget.concurrency, localMetaController.signal, checkMetaStop, async (room) => {
                try {
                  const groupInfo: GroupInfoResponse = await api.scopes.groupInfo(room.id, localMetaController.signal);
                  if (!localMetaController.signal.aborted) {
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
              });
            }
          }
        } finally {
          signal.removeEventListener("abort", abortMetaFromParent);
          if (metaController === localMetaController) metaController = null;
        }
      }

      if (checkHardContention()) return;

      // 3. Lightweight text message hydration (continues at concurrency 1 during active turns).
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
      const textConcurrency = hasActiveTurn() ? 1 : budget.concurrency;
      await runBounded(prefetchRoomIds, textConcurrency, signal, checkHardContention, async (roomId) => {
        const updated = await hydrateRoomHistory(
          serverId,
          roomId,
          roomById.get(roomId) ?? null,
          threadByRoomId.get(roomId) ?? null,
          signal,
        );
        if (updated && !signal.aborted) {
          updatedRoomIds.add(roomId);
          changed = true;
        }
        if (budget.prefetchThumbnails && !hasActiveTurn() && thumbnailRoomIds.has(roomId)) {
          const msgs = mirror.listMessages(serverId, roomId, targetMessagesPerRoom);
          for (const path of extractInlineImagePaths(msgs)) {
            if (imagePaths.size >= budget.maxThumbnailCount) break;
            imagePaths.add(path);
          }
        }
      });

      if (checkHardContention()) return;

      // 4. Heavy thumbnail downloads (paused/skipped during active streaming turns).
      if (budget.prefetchThumbnails && imageLoader && imagePaths.size > 0) {
        if (hasActiveTurn()) {
          skippedForActiveTurn = true;
        } else {
          const localThumbController = new AbortController();
          thumbController = localThumbController;
          const abortThumbFromParent = () => localThumbController.abort(signal.reason);
          signal.addEventListener("abort", abortThumbFromParent, { once: true });
          const checkThumbStop = (): boolean => {
            if (checkHardContention()) {
              localThumbController.abort();
              return true;
            }
            if (localThumbController.signal.aborted) {
              skippedForActiveTurn = true;
              return true;
            }
            if (hasActiveTurn()) {
              skippedForActiveTurn = true;
              localThumbController.abort();
              return true;
            }
            return false;
          };
          try {
            await runBounded([...imagePaths], budget.concurrency, localThumbController.signal, checkThumbStop, async (path) => {
              try {
                await imageLoader.load(path, { thumbWidth, thumbFormat: "webp", signal: localThumbController.signal });
              } catch {
                // Thumbnail prefetch is best-effort.
              }
            });
          } finally {
            signal.removeEventListener("abort", abortThumbFromParent);
            if (thumbController === localThumbController) thumbController = null;
          }
        }
      }

      if (!signal.aborted && !hardContended) {
        if (!skippedForActiveTurn) {
          lastCompletedAt.set(serverId, now());
        }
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

  /**
   * Immediately prefetches visible uncached rooms' text messages without waiting on `prefetchCooldownMs`.
   * Deduplicates already in-flight and fresh rooms, runs at `concurrency: 1` during active turns,
   * and honors offline, slow-link, and pending-send guards.
   */
  async function prioritizeRooms(serverId: string, roomIds: readonly number[], externalSignal?: AbortSignal): Promise<void> {
    if (roomIds.length === 0 || isHardContending()) return;

    const budget = resolveNetworkPrefetchBudget({
      isCellular: isCellular(),
      isSlowConnection: isSlowConnection(),
      rttMs: getRttMs(),
      defaultTopRooms: topRoomsCount,
      defaultMaxRooms: maxPrefetchRooms,
      defaultConcurrency: concurrency,
    });
    if (budget.tier === "slow") return;

    const maxRooms = budget.tier === "cellular" ? budget.topRoomsCount : budget.maxPrefetchRooms;
    const allRooms = mirror.listRooms(serverId);
    const roomById = new Map<number, MirrorRoomRecord>();
    const archivedRoomIds = new Set<number>();
    for (const room of allRooms) {
      roomById.set(room.id, room);
      if (room.archived) archivedRoomIds.add(room.id);
    }
    const allThreads = mirror.listThreads(serverId);
    const threadByRoomId = new Map<number, MirrorThreadRecord>();
    for (const thread of allThreads) {
      const rid = thread.roomId ?? thread.id;
      if (rid > 0) threadByRoomId.set(rid, thread);
    }

    const deduped: number[] = [];
    const seen = new Set<number>();
    for (const rawId of roomIds) {
      if (!Number.isFinite(rawId) || rawId <= 0 || archivedRoomIds.has(rawId) || seen.has(rawId)) continue;
      seen.add(rawId);
      deduped.push(rawId);
      if (deduped.length >= maxRooms) break;
    }
    if (deduped.length === 0) return;

    const controller = new AbortController();
    priorityControllers.add(controller);
    const abortFromExternal = () => controller.abort(externalSignal?.reason);
    externalSignal?.addEventListener("abort", abortFromExternal, { once: true });

    try {
      const updatedRoomIds = new Set<number>();
      const awaitingExisting: Promise<void>[] = [];
      const toFetch: number[] = [];

      for (const roomId of deduped) {
        const key = `${serverId}:${roomId}`;
        const existing = inFlightRooms.get(key);
        if (existing) {
          awaitingExisting.push(
            existing.then((updated) => {
              if (updated && !controller.signal.aborted) updatedRoomIds.add(roomId);
            }),
          );
          continue;
        }
        const room = roomById.get(roomId) ?? null;
        const thread = threadByRoomId.get(roomId) ?? null;
        const cached = mirror.listMessages(serverId, roomId, targetMessagesPerRoom);
        if (!isRoomCacheFresh(room, thread, cached)) {
          toFetch.push(roomId);
        }
      }

      const priorityConcurrency = hasActiveTurn() ? 1 : budget.concurrency;
      const shouldStop = () => controller.signal.aborted || isHardContending();

      await Promise.all([
        ...awaitingExisting,
        toFetch.length > 0
          ? runBounded(toFetch, priorityConcurrency, controller.signal, shouldStop, async (roomId) => {
              const updated = await hydrateRoomHistory(
                serverId,
                roomId,
                roomById.get(roomId) ?? null,
                threadByRoomId.get(roomId) ?? null,
                controller.signal,
              );
              if (updated && !controller.signal.aborted) {
                updatedRoomIds.add(roomId);
              }
            })
          : Promise.resolve(false),
      ]);

      if (!controller.signal.aborted && updatedRoomIds.size > 0) {
        onDataUpdated?.(serverId, [...updatedRoomIds]);
      }
    } finally {
      externalSignal?.removeEventListener("abort", abortFromExternal);
      priorityControllers.delete(controller);
    }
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
      if (!isIdle() || isHardContending()) return;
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
    prioritizeRooms,
    cancel,
    cancelThumbnails,
    resetCooldown,
  };
}

export type IdlePrefetcher = ReturnType<typeof createIdlePrefetcher>;
