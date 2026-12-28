import { createDeltaSyncCoordinator, type DeltaSyncCoordinatorState } from "@opensecond/client-sync/deltaCoordinator";
import type { SyncHttp } from "@opensecond/client-sync/syncEndpoint";
import type { SyncEnvelope, SyncSseEvent } from "@opensecond/client-sync/syncTypes";
import { toOpenSecondHttp } from "@/api/client/httpAdapter.ts";
import type { ChatMsg, OpenSecondState, RoomNotificationPrefs, SpaceView } from "@/api/types.ts";
import { getDesktopBridge } from "@/platform/bridge.ts";
import { hasMirrorPersistence } from "../offlineCache.ts";
import { normalizeRoomNotificationPrefs } from "../roomNotifications.ts";
import { reconcileOptimisticMessages, syncMessagePinFlags } from "./helpers.ts";
import { pruneStoreRooms } from "./roomMemoryLru.ts";
import type { WorkspaceGet, WorkspaceRuntime, WorkspaceSet } from "./types.ts";

export interface IncomingChatMessageOpts {
  turn?: number | null;
  agentId?: string | null;
  clientId?: string | null;
  updateRoomPreview?: boolean;
}

export interface CreateDesktopDeltaSyncOptions {
  rt: WorkspaceRuntime;
  set: WorkspaceSet;
  get: WorkspaceGet;
  onIncomingChatMessage: (roomId: number, msg: ChatMsg, opts?: IncomingChatMessageOpts) => void;
  onLastSeqChange?: (lastSeq: number) => void;
  onUnsupported?: () => void;
}

function normServerId(url: string | null | undefined): string | null {
  if (!url) return null;
  const trimmed = url.trim().replace(/\/+$/, "");
  return trimmed || null;
}

function upsertById<T extends { id: number }>(existing: readonly T[], incoming: readonly T[]): T[] {
  if (incoming.length === 0) return [...existing];
  const byId = new Map<number, T>();
  for (const item of incoming) byId.set(item.id, item);
  const out = existing.map((item) => {
    const updated = byId.get(item.id);
    if (!updated) return item;
    byId.delete(item.id);
    return updated;
  });
  for (const item of byId.values()) out.push(item);
  return out;
}

function parsePositiveId(raw: string | number | null | undefined): number | null {
  const num = typeof raw === "number" ? raw : Number(raw);
  return Number.isInteger(num) && num > 0 ? num : null;
}

/** Lazily loaded desktop controller wrapping `@opensecond/client-sync`'s `createDeltaSyncCoordinator`. */
export function createDesktopDeltaSyncController({
  rt,
  set,
  get,
  onIncomingChatMessage,
  onLastSeqChange,
  onUnsupported,
}: CreateDesktopDeltaSyncOptions) {
  let reportedUnsupportedForServer: string | null = null;
  const notifyUnsupported = (serverId: string | null): void => {
    if (!serverId || reportedUnsupportedForServer === serverId) return;
    reportedUnsupportedForServer = serverId;
    onUnsupported?.();
  };

  const http: SyncHttp = {
    async send(path, options) {
      const transport = rt.client?.transport;
      if (!transport) throw new Error("Desktop API transport unavailable for sync");
      const res = await toOpenSecondHttp(transport).send(path, options);
      if (res.status === 404 || res.status === 405) {
        const currentServer = coordinator.getState().serverId;
        queueMicrotask(() => notifyUnsupported(currentServer));
      }
      return res;
    },
    readBody(response) {
      const transport = rt.client?.transport;
      if (!transport) return response.json().catch(() => undefined);
      return toOpenSecondHttp(transport).readBody(response);
    },
  };

  const refreshState = (): void => {
    rt.client?.resetStateCache();
    get()
      .refreshRoomState()
      .catch(() => undefined);
  };

  const applyEnvelope = async (serverId: string, envelope: SyncEnvelope, etag: string | null) => {
    const bridge = getDesktopBridge();
    let mirrorLastSeq: number | null = null;
    if (hasMirrorPersistence(bridge)) {
      const meta = await bridge.mirror.applySyncEnvelope(serverId, envelope, etag).catch(() => null);
      if (meta && typeof meta.lastSeq === "number" && Number.isFinite(meta.lastSeq)) {
        mirrorLastSeq = meta.lastSeq;
      }
    }

    if (normServerId(get().primaryUrl) !== serverId) return;

    const deletedRoomIds = new Set<number>();
    let needsRefresh = envelope.reset === true;

    set((prev) => {
      if (normServerId(prev.primaryUrl) !== serverId) return prev;
      const activeRoom = prev.activeRoom;
      let nextSpaces: SpaceView[] = prev.spaces;
      let nextSpacesLoaded = prev.spacesLoaded;
      let nextActiveSpaceId = prev.activeSpaceId;
      let nextRoomMessages = prev.roomMessages;
      const nextRoomContextByRoom = envelope.roomContexts ? { ...prev.roomContextByRoom } : prev.roomContextByRoom;
      let nextRoomNotificationsByRoom = envelope.roomNotifications ? { ...prev.roomNotificationsByRoom } : prev.roomNotificationsByRoom;
      let nextState: OpenSecondState | null = prev.state;
      let touchedRoomId: number | undefined;
      let messagesChanged = false;

      for (const tomb of envelope.tombstones ?? []) {
        if (tomb.entityKind === "space") {
          const sid = parsePositiveId(tomb.entityId);
          if (sid !== null) {
            nextSpaces = nextSpaces.filter((sp) => sp.id !== sid);
            if (nextActiveSpaceId === sid) nextActiveSpaceId = 1;
          }
        } else if (tomb.entityKind === "room") {
          const rid = parsePositiveId(tomb.roomId ?? tomb.entityId);
          if (rid !== null) deletedRoomIds.add(rid);
        } else if (tomb.entityKind === "message") {
          const mid = parsePositiveId(tomb.entityId);
          const rid = parsePositiveId(tomb.roomId);
          if (mid !== null && rid !== null) {
            const existing = nextRoomMessages[rid];
            if (existing?.some((m) => m.id === mid)) {
              if (nextRoomMessages === prev.roomMessages) nextRoomMessages = { ...nextRoomMessages };
              nextRoomMessages[rid] = existing.filter((m) => m.id !== mid);
              messagesChanged = true;
            }
            if (nextState && nextState.room === rid && nextState.chat.some((m) => m.id === mid)) {
              nextState = { ...nextState, chat: nextState.chat.filter((m) => m.id !== mid) };
            }
          }
        } else if (
          tomb.entityKind === "agent" ||
          tomb.entityKind === "room_member" ||
          tomb.entityKind === "thread" ||
          tomb.entityKind === "approval"
        ) {
          needsRefresh = true;
        }
      }

      if (envelope.spaces?.length) {
        nextSpaces = upsertById(nextSpaces, envelope.spaces);
        nextSpacesLoaded = true;
      }

      if (envelope.rooms?.length) {
        for (const r of envelope.rooms) {
          if (r.notifications) {
            if (nextRoomNotificationsByRoom === prev.roomNotificationsByRoom) {
              nextRoomNotificationsByRoom = { ...nextRoomNotificationsByRoom };
            }
            nextRoomNotificationsByRoom[r.id] = normalizeRoomNotificationPrefs(r.notifications);
          }
        }
        if (nextState) {
          nextState = { ...nextState, rooms: upsertById(nextState.rooms ?? [], envelope.rooms) };
        }
      }

      if (envelope.roomNotifications) {
        for (const [rawRoomId, rawPrefs] of Object.entries(envelope.roomNotifications)) {
          const rid = parsePositiveId(rawRoomId);
          if (rid === null) continue;
          const normalized: RoomNotificationPrefs = normalizeRoomNotificationPrefs(rawPrefs);
          nextRoomNotificationsByRoom[rid] = normalized;
          if (nextState) {
            const nextRooms = nextState.rooms?.map((r) => (r.id === rid ? { ...r, notifications: normalized } : r));
            nextState = {
              ...nextState,
              ...(nextRooms !== undefined ? { rooms: nextRooms } : {}),
              ...(nextState.room === rid ? { roomNotifications: normalized } : {}),
            };
          }
        }
      }

      if (envelope.roomContexts) {
        for (const [rawRoomId, ctx] of Object.entries(envelope.roomContexts)) {
          const rid = parsePositiveId(rawRoomId);
          if (rid === null) continue;
          nextRoomContextByRoom[rid] = ctx;
          if (nextState && nextState.room === rid) nextState = { ...nextState, roomContext: ctx };
        }
      }

      if (envelope.messagesByRoom) {
        for (const [rawRoomId, rawMsgs] of Object.entries(envelope.messagesByRoom)) {
          const rid = parsePositiveId(rawRoomId);
          if (rid === null || !Array.isArray(rawMsgs) || rawMsgs.length === 0) continue;
          const incomingMsgs = rawMsgs as readonly ChatMsg[];
          const merged = syncMessagePinFlags(
            reconcileOptimisticMessages(nextRoomMessages[rid] ?? [], incomingMsgs, rt.optimisticMeta),
            prev.pinnedByRoom[rid] ?? [],
          );
          if (nextRoomMessages === prev.roomMessages) nextRoomMessages = { ...nextRoomMessages };
          nextRoomMessages[rid] = merged;
          touchedRoomId = rid;
          messagesChanged = true;

          if (nextState && nextState.room === rid) {
            nextState = {
              ...nextState,
              chat: syncMessagePinFlags(
                reconcileOptimisticMessages(nextState.chat, incomingMsgs, rt.optimisticMeta),
                prev.pinnedByRoom[rid] ?? [],
              ),
            };
          }
        }
      }

      if (
        (envelope.pinnedCounts &&
          nextState?.room === activeRoom &&
          typeof envelope.pinnedCounts[String(activeRoom)] === "number" &&
          envelope.pinnedCounts[String(activeRoom)] !== (prev.pinnedByRoom[activeRoom]?.length ?? 0)) ||
        envelope.agents?.length ||
        envelope.approvals?.length ||
        envelope.threads?.length ||
        envelope.roomMembers?.some((m) => m.roomId === activeRoom)
      ) {
        needsRefresh = true;
      }

      const pruned = messagesChanged
        ? pruneStoreRooms(rt, prev, nextRoomMessages, prev.roomHasEarlier, prev.pinnedByRoom, touchedRoomId)
        : null;

      return {
        spaces: nextSpaces,
        spacesLoaded: nextSpacesLoaded,
        activeSpaceId: nextActiveSpaceId,
        roomContextByRoom: nextRoomContextByRoom,
        roomNotificationsByRoom: nextRoomNotificationsByRoom,
        ...(pruned ?? {}),
        state: nextState,
      };
    });

    for (const rid of deletedRoomIds) get().removeRoomLocally(rid);
    if (needsRefresh) refreshState();
    return mirrorLastSeq !== null ? { lastSeq: mirrorLastSeq } : undefined;
  };

  const onSseEvent = (serverId: string, evt: SyncSseEvent): void => {
    if (normServerId(get().primaryUrl) !== serverId) return;
    onLastSeqChange?.(coordinator.getState().lastSeq);
    if (evt.kind === "chat_message") {
      onIncomingChatMessage(evt.roomId, evt.message, {
        turn: evt.turn,
        agentId: evt.agentId,
        clientId: evt.clientId ?? evt.message.clientId ?? null,
        updateRoomPreview: true,
      });
      return;
    }
    if (evt.kind === "room_updated" && evt.deleted) {
      get().removeRoomLocally(evt.roomId);
    } else if (evt.kind === "space_updated") {
      if (evt.deleted) {
        set((s) => ({
          spaces: s.spaces.filter((sp) => sp.id !== evt.spaceId),
          activeSpaceId: s.activeSpaceId === evt.spaceId ? 1 : s.activeSpaceId,
        }));
      } else if (evt.space) {
        const space = evt.space;
        set((s) => ({ spaces: [...s.spaces.filter((sp) => sp.id !== space.id), space], spacesLoaded: true }));
      }
      get()
        .refreshSpaces()
        .catch(() => undefined);
    }
    refreshState();
  };

  const coordinator = createDeltaSyncCoordinator({
    http,
    applyEnvelope,
    onSseEvent,
    onSyncError: () => {
      // Soft failure: live SSE/legacy polling remains active.
    },
    canSync: () => {
      const mode = get().connectionMode;
      return Boolean(rt.client?.transport) && mode !== "preview" && mode !== "signed_out";
    },
  });

  return {
    setServer(serverId: string | null, initial?: { lastSeq?: number; etag?: string | null }): void {
      reportedUnsupportedForServer = null;
      const normalized = normServerId(serverId);
      coordinator.setServer(normalized, initial);
      onLastSeqChange?.(coordinator.getState().lastSeq);
    },
    getState(): DeltaSyncCoordinatorState {
      return coordinator.getState();
    },
    receiveSseEvent(event: SyncSseEvent): void {
      coordinator.receiveSseEvent(event);
      onLastSeqChange?.(coordinator.getState().lastSeq);
    },
    async syncOnce(): Promise<{ kind: "ok" | "not_modified" | "unsupported" | "skipped"; lastSeq: number }> {
      const res = await coordinator.syncOnce();
      const state = coordinator.getState();
      onLastSeqChange?.(state.lastSeq);
      if (res.kind === "unsupported") {
        notifyUnsupported(state.serverId);
      }
      return { kind: res.kind, lastSeq: state.lastSeq };
    },
    dispose(): void {
      reportedUnsupportedForServer = null;
      coordinator.dispose();
    },
  };
}

export type DesktopDeltaSyncController = ReturnType<typeof createDesktopDeltaSyncController>;
