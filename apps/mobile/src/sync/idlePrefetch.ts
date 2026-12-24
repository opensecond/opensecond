import type { Agent, AgentInfoResponse, ChatPage, GroupInfoResponse, OpenSecondApi } from "@/api";
import { ENTITY_KINDS, type MirrorDb } from "@/mirror";

export interface PrefetchImageLoader {
  load(path: string, options?: { thumbWidth?: number; thumbFormat?: "webp" | "jpeg" | null; signal?: AbortSignal }): Promise<string>;
}

export interface IdlePrefetchOptions {
  mirror: MirrorDb;
  api: Pick<OpenSecondApi, "agents" | "scopes" | "chat">;
  imageLoader?: PrefetchImageLoader;
  isIdle?: () => boolean;
  concurrency?: number;
  idleDelayMs?: number;
  topRoomsCount?: number;
  targetMessagesPerRoom?: number;
  thumbWidth?: number;
  prefetchCooldownMs?: number;
  onDataUpdated?: (serverId: string) => void;
  now?: () => number;
  timers?: Pick<typeof globalThis, "setTimeout" | "clearTimeout">;
}

async function runBounded<T>(
  items: readonly T[],
  concurrency: number,
  signal: AbortSignal,
  worker: (item: T) => Promise<void>,
): Promise<void> {
  let cursor = 0;
  const count = Math.max(1, Math.min(concurrency, items.length));
  await Promise.all(
    Array.from({ length: count }, async () => {
      while (!signal.aborted && cursor < items.length) {
        const idx = cursor;
        cursor += 1;
        await worker(items[idx]!);
      }
    }),
  );
}

/** Extracts unique inline `/uploads/...` image attachment paths from chat messages. */
export function extractInlineImagePaths(messages: readonly { files?: readonly { kind?: string; url?: string }[] }[]): string[] {
  const seen = new Set<string>();
  for (const msg of messages) {
    for (const file of msg.files ?? []) {
      if (file.kind === "image" && typeof file.url === "string" && file.url.startsWith("/uploads/")) {
        seen.add(file.url);
      }
    }
  }
  return [...seen];
}

/**
 * Background idle prefetcher hydrating all Agent Info records, all Group Info rosters,
 * and the top 5 active rooms (last 50 messages + inline WebP thumbnails) into SQLite
 * so opening any of them renders immediately at 0 ms.
 */
export function createIdlePrefetcher(options: IdlePrefetchOptions) {
  const {
    mirror,
    api,
    imageLoader,
    isIdle = () => true,
    concurrency = 2,
    idleDelayMs = 400,
    topRoomsCount = 5,
    targetMessagesPerRoom = 50,
    thumbWidth = 400,
    prefetchCooldownMs = 60_000,
    onDataUpdated,
    now = () => Date.now(),
    timers = globalThis,
  } = options;

  const lastCompletedAt = new Map<string, number>();
  let pendingTimer: ReturnType<typeof setTimeout> | undefined;
  let activeController: AbortController | null = null;
  let activeRun: Promise<void> | null = null;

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
    const controller = new AbortController();
    activeController = controller;
    const abortFromExternal = () => controller.abort(externalSignal?.reason);
    externalSignal?.addEventListener("abort", abortFromExternal, { once: true });

    const task = (async () => {
      const signal = controller.signal;
      let changed = false;

      // 1. All Agent Info records.
      let agents: Agent[] = [];
      try {
        agents = await api.agents.list(signal);
        if (agents.length > 0 && !signal.aborted) {
          mirror.upsertAgents(serverId, agents);
          changed = true;
        }
      } catch {
        // Older server or transient error: fall back to already-mirrored agents.
      }
      const agentIds = [...new Set([...agents.map((a) => a.id), ...mirror.listAgents(serverId).map((a) => a.id)])];
      await runBounded(agentIds, concurrency, signal, async (agentId) => {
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
      });

      if (signal.aborted) return;

      // 2. All Group Info rosters (room_members).
      const allRooms = mirror.listRooms(serverId).filter((r) => !r.archived);
      const groupRooms = allRooms.filter((r) => r.kind === "ongoing");
      await runBounded(groupRooms, concurrency, signal, async (room) => {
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
      });

      if (signal.aborted) return;

      // 3. Top 5 active rooms (last 50 messages + inline WebP thumbnails).
      const topRoomIds: number[] = [];
      if (activeRoomId !== undefined && allRooms.some((r) => r.id === activeRoomId)) {
        topRoomIds.push(activeRoomId);
      }
      for (const room of allRooms) {
        if (topRoomIds.length >= topRoomsCount) break;
        if (!topRoomIds.includes(room.id)) topRoomIds.push(room.id);
      }

      const imagePaths = new Set<string>();
      await runBounded(topRoomIds, concurrency, signal, async (roomId) => {
        const room = mirror.getRoom(serverId, roomId);
        const cached = mirror.listMessages(serverId, roomId, targetMessagesPerRoom);
        const behind = room?.lastMessageId != null && (room.newestLoadedMsgId === null || room.newestLoadedMsgId < room.lastMessageId);
        let msgs = cached;
        if (cached.length < targetMessagesPerRoom || behind) {
          try {
            const after = cached.length >= targetMessagesPerRoom ? (room?.newestLoadedMsgId ?? 0) : 0;
            const page: ChatPage = await api.chat.history(roomId, { after });
            if (!signal.aborted && page.chat.length > 0) {
              mirror.upsertMessages(serverId, roomId, page.chat, {
                hasEarlier: after === 0 ? page.chat.length >= 60 : undefined,
              });
              msgs = mirror.listMessages(serverId, roomId, targetMessagesPerRoom);
              changed = true;
            }
          } catch {
            // Skip room on error so remaining top rooms still prefetch.
          }
        }
        for (const path of extractInlineImagePaths(msgs)) {
          imagePaths.add(path);
        }
      });

      if (signal.aborted) return;

      if (imageLoader && imagePaths.size > 0) {
        await runBounded([...imagePaths], concurrency, signal, async (path) => {
          try {
            await imageLoader.load(path, { thumbWidth, thumbFormat: "webp", signal });
          } catch {
            // Thumbnail prefetch is best-effort.
          }
        });
      }

      if (!signal.aborted) {
        lastCompletedAt.set(serverId, now());
        if (changed) {
          onDataUpdated?.(serverId);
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
      if (!isIdle()) return;
      runNow(serverId, activeRoomId).catch(() => undefined);
    }, idleDelayMs);
  }

  function resetCooldown(serverId?: string): void {
    if (serverId === undefined) lastCompletedAt.clear();
    else lastCompletedAt.delete(serverId);
  }

  return {
    schedule,
    runNow,
    cancel,
    resetCooldown,
  };
}

export type IdlePrefetcher = ReturnType<typeof createIdlePrefetcher>;
