import type { SyncSseEvent } from "@opensecond/client-sync/syncTypes";
import type { OpenSecondApiClient } from "@/api/client.ts";
import type {
  BusySendMode,
  ChatMsg,
  LiveDeliveryMode,
  OpenSecondState,
  QueuedMessage,
  RoomNotificationPrefs,
  RoomStreamEvent,
} from "@/api/types.ts";
import { LIVE_DELIVERY_BUFFERED, LIVE_DELIVERY_STREAMING } from "@/api/wire.ts";
import { resolveRoomNotificationIconDataUrl } from "@/features/notifications/roomIconRenderer.ts";
import { agentDmRoomId, isDirectDmRoom } from "@/features/shell/sidebarRooms.ts";
import { getDesktopBridge } from "@/platform/bridge.ts";
import { desktopPerf } from "../clientPerf.ts";
import { reconcilePolledState } from "../liveStore.ts";
import {
  hasMirrorPersistence,
  persistRoomSnapshot,
  persistWorkspaceSnapshot,
  sanitizeMessagesForCache,
  sanitizeStateForCache,
} from "../offlineCache.ts";
import { isWithinQuietHours } from "../quietHours.ts";
import { evaluateRoomNotification } from "../roomNotifications.ts";
import { extractRoomNotificationsMap, reconcileOptimisticMessages, syncMessagePinFlags } from "./helpers.ts";
import { pruneStoreRooms } from "./roomMemoryLru.ts";
import type { WorkspaceGet, WorkspaceRuntime, WorkspaceSet, WorkspaceSyncController } from "./types.ts";

function isPreloadBlockedMode(mode: string): boolean {
  return mode === "preview" || mode === "signed_out" || mode === "no_internet" || mode === "offline";
}

function isDisconnectedMode(mode: string): boolean {
  return mode === "reconnecting" || mode === "offline" || mode === "no_internet";
}

/** Selects live token streaming for 1:1 direct chats and calm buffered typing heartbeats for group channels. */
export function resolveRoomLiveDelivery(roomId: number, state: OpenSecondState | null | undefined): LiveDeliveryMode {
  const roomRow = state?.rooms?.find((r) => r.id === roomId);
  const agents = state?.agents;
  const isDirect = roomRow ? isDirectDmRoom(roomRow, agents) : (agents ?? []).some((a) => agentDmRoomId(a) === roomId) || roomId === 1;
  return isDirect ? LIVE_DELIVERY_STREAMING : LIVE_DELIVERY_BUFFERED;
}

function normServerUrl(url: string | null | undefined): string | null {
  if (!url) return null;
  const trimmed = url.trim().replace(/\/+$/, "");
  return trimmed || null;
}

export function createSyncController(rt: WorkspaceRuntime, set: WorkspaceSet, get: WorkspaceGet): WorkspaceSyncController {
  let activeStream: { client: OpenSecondApiClient; room: number; delivery: LiveDeliveryMode } | null = null;
  let pendingHomeEvents: SyncSseEvent[] = [];
  let homeConnectedOnce = false;
  let deltaSyncInitial: { lastSeq?: number; etag?: string | null } | null = null;

  const scheduleHomePoll = (): void => {
    if (rt.pollTimer !== null) {
      clearInterval(rt.pollTimer);
      rt.pollTimer = null;
    }
    if (!rt.homeSseAbort) return;
    const useLongPoll = Boolean(rt.homeSseAbort) && get().sseConnected && Boolean(rt.deltaSync?.getState().syncSupported);
    const intervalMs = useLongPoll ? 60_000 : 10_000;
    rt.pollTimer = setInterval(() => {
      get()
        .refreshRoomState(get().activeRoom)
        .catch(() => undefined);
    }, intervalMs);
  };

  const ensureDeltaSync = (serverId: string) => {
    if (rt.deltaSync) {
      if (rt.deltaSync.getState().serverId !== serverId) {
        rt.deltaSync.setServer(serverId, deltaSyncInitial ?? undefined);
        scheduleHomePoll();
      }
      return Promise.resolve(rt.deltaSync);
    }
    if (rt.deltaSyncLoadPromise) {
      return rt.deltaSyncLoadPromise;
    }
    const myGen = rt.connectGeneration;
    const load = import("./deltaSyncLazy.ts")
      .then(({ createDesktopDeltaSyncController }) => {
        if (myGen !== rt.connectGeneration) return null;
        const curServer = normServerUrl(get().primaryUrl);
        if (!curServer) return null;
        const controller = createDesktopDeltaSyncController({
          rt,
          set,
          get,
          onIncomingChatMessage: handleIncomingChatMessage,
          onLastSeqChange: (lastSeq) => {
            if (myGen === rt.connectGeneration) rt.homeLastSeq = lastSeq;
          },
          onUnsupported: () => {
            if (myGen !== rt.connectGeneration) return;
            scheduleHomePoll();
            get()
              .refreshRoomState()
              .catch(() => undefined);
          },
        });
        rt.deltaSync = controller;
        controller.setServer(curServer, deltaSyncInitial ?? undefined);
        scheduleHomePoll();
        if (pendingHomeEvents.length > 0) {
          const queued = pendingHomeEvents.splice(0);
          for (const queuedEvt of queued) {
            controller.receiveSseEvent(queuedEvt);
          }
        }
        return controller;
      })
      .catch(() => null)
      .finally(() => {
        if (rt.deltaSyncLoadPromise === load) rt.deltaSyncLoadPromise = null;
      });
    rt.deltaSyncLoadPromise = load;
    return load;
  };

  const syncDeltaNow = async (initial?: { lastSeq?: number; etag?: string | null } | null): Promise<void> => {
    const serverId = normServerUrl(get().primaryUrl);
    if (!serverId || !rt.client?.transport) return;
    const mode = get().connectionMode;
    if (mode === "preview" || mode === "signed_out") return;
    if (initial !== undefined) {
      deltaSyncInitial = initial;
    }
    const myGen = rt.connectGeneration;
    const controller = await ensureDeltaSync(serverId);
    if (!controller || myGen !== rt.connectGeneration) return;
    const activeServer = normServerUrl(get().primaryUrl);
    if (!activeServer) return;
    const curState = controller.getState();
    if (curState.serverId !== activeServer) {
      controller.setServer(activeServer, deltaSyncInitial ?? undefined);
    } else if (
      initial &&
      curState.lastSeq === 0 &&
      typeof initial.lastSeq === "number" &&
      initial.lastSeq > 0 &&
      curState.bufferedCount === 0
    ) {
      controller.setServer(activeServer, initial);
    }
    const res = await controller.syncOnce().catch(() => null);
    if (myGen !== rt.connectGeneration) return;
    rt.homeLastSeq = controller.getState().lastSeq;
    if (res?.kind === "unsupported") {
      scheduleHomePoll();
    }
  };

  const notifyRoomOs = (opts: {
    roomId: number;
    importance: "normal" | "important";
    body: string;
    eventTitle?: string;
    deepLink?: string;
    prefsOverride?: RoomNotificationPrefs | null;
    ignoreQuietHours?: boolean;
  }): void => {
    if (typeof window === "undefined") return;
    const cur = get();
    const roomRow = cur.state?.rooms?.find((r) => r.id === opts.roomId);
    const prefs =
      opts.prefsOverride ??
      cur.roomNotificationsByRoom[opts.roomId] ??
      roomRow?.notifications ??
      (cur.state?.room === opts.roomId ? cur.state.roomNotifications : null);

    const evaluated = evaluateRoomNotification({
      prefs,
      importance: opts.importance,
      roomId: opts.roomId,
      roomName: roomRow?.name ?? (opts.roomId === 1 ? "OpenSecond" : `Room #${opts.roomId}`),
      senderLabel: cur.state?.emberName?.name ?? "OpenSecond",
      eventTitle: opts.eventTitle,
      body: opts.body,
      deepLink: opts.deepLink,
      quietHoursActive: opts.ignoreQuietHours ? false : isWithinQuietHours(),
    });
    if (!evaluated) return;

    const dispatch = (iconDataUrl: string | null) => {
      try {
        const api = window.opensecond;
        api?.shell
          ?.notify({
            title: evaluated.title,
            body: evaluated.body,
            deepLink: evaluated.deepLink,
            silent: evaluated.silent,
            urgency: evaluated.urgency,
            sound: evaluated.sound,
            icon: evaluated.icon,
            iconDataUrl,
          })
          .catch(() => undefined);
      } catch {
        // Ignore notification errors outside desktop shell
      }
    };

    if (!evaluated.icon) {
      dispatch(null);
      return;
    }

    resolveRoomNotificationIconDataUrl(evaluated.icon, rt.client)
      .then((dataUrl) => dispatch(dataUrl))
      .catch(() => dispatch(null));
  };

  const retryPendingFailedSends = async (): Promise<void> => {
    if (rt.autoRetryInFlight || !rt.client) return;
    const mode = get().connectionMode;
    if (mode !== "live" && mode !== "fallback") return;

    const snapshot: { roomId: number; localId: string }[] = [];
    for (const [rawRoomId, list] of Object.entries(get().failedSends)) {
      const roomId = Number(rawRoomId);
      if (!Number.isFinite(roomId)) continue;
      for (const item of list) {
        if (item.retryable === true) {
          snapshot.push({ roomId, localId: item.localId });
        }
      }
    }
    if (snapshot.length === 0) return;

    rt.autoRetryInFlight = true;
    try {
      for (const { roomId, localId } of snapshot) {
        const curMode = get().connectionMode;
        if (!rt.client || (curMode !== "live" && curMode !== "fallback")) break;
        const stillPending = (get().failedSends[roomId] ?? []).some((f) => f.localId === localId && f.retryable === true);
        if (!stillPending) continue;
        await get().retryFailedSend(roomId, localId);
      }
    } finally {
      rt.autoRetryInFlight = false;
    }
  };

  const handleSseConnectionChange = (following: boolean, aborted: boolean): void => {
    const before = get();
    if (!following && !aborted && before.sseConnected) {
      desktopPerf.incrementCounter("sse_reconnect");
    }
    const nextMode =
      before.connectionMode === "preview" || before.connectionMode === "signed_out"
        ? before.connectionMode
        : following
          ? before.failover?.role === "fallback"
            ? "fallback"
            : "live"
          : before.connectionMode === "no_internet" || before.failover?.health === "no_internet"
            ? "no_internet"
            : "reconnecting";
    set({ sseConnected: following, connectionMode: nextMode });
    if (isDisconnectedMode(before.connectionMode) && (nextMode === "live" || nextMode === "fallback")) {
      retryPendingFailedSends().catch(() => undefined);
    }
  };

  const handleIncomingChatMessage = (
    roomId: number,
    msg: ChatMsg,
    opts?: { turn?: number | null; agentId?: string | null; clientId?: string | null; updateRoomPreview?: boolean },
  ): void => {
    rt.liveStore.getState().handOff(roomId, opts?.turn ?? undefined, msg.id, opts?.agentId ?? undefined);
    const cur = get();
    const alreadyInRoom = (cur.roomMessages[roomId] ?? []).some((m) => m.id === msg.id);
    const isInactiveWindow = typeof document !== "undefined" && (document.hidden || !document.hasFocus());
    const isOtherRoom = cur.route.kind !== "room" || cur.activeRoom !== roomId;
    if (
      !msg.mine &&
      !alreadyInRoom &&
      cur.connectionMode !== "preview" &&
      (isInactiveWindow || isOtherRoom) &&
      !rt.notifiedMsgIds.has(msg.id)
    ) {
      rt.notifiedMsgIds.add(msg.id);
      const excerpt = msg.text.replace(/\s+/g, " ").trim().slice(0, 200);
      notifyRoomOs({
        roomId,
        importance: "normal",
        body: excerpt || "New message",
        deepLink: `opensecond://room/${roomId}`,
      });
    }
    const clientIdMap = opts?.clientId ? new Map([[msg.id, opts.clientId]]) : undefined;
    set((prev) => {
      const list = prev.roomMessages[roomId] ?? [];
      const merged = reconcileOptimisticMessages(list, [msg], rt.optimisticMeta, clientIdMap);
      const pruned = pruneStoreRooms(rt, prev, { ...prev.roomMessages, [roomId]: merged }, prev.roomHasEarlier, prev.pinnedByRoom, roomId);
      if (prev.connectionMode !== "preview" && prev.primaryUrl) {
        const bridge = getDesktopBridge();
        if (hasMirrorPersistence(bridge)) {
          const sanitizedMsg = sanitizeMessagesForCache([msg]);
          if (sanitizedMsg.length > 0) {
            bridge.mirror.upsertRoomMessages(prev.primaryUrl, roomId, sanitizedMsg).catch(() => undefined);
          }
        } else {
          persistRoomSnapshot(prev.primaryUrl, roomId, merged, prev.pinnedByRoom[roomId]);
        }
      }

      const prevState = prev.state;
      if (!prevState) return pruned;
      const shouldUpdateChat = prevState.room === roomId;
      const shouldUpdatePreview = opts?.updateRoomPreview !== false && Boolean(prevState.rooms) && !msg.event;
      const prevViewingOtherRoom = prev.route.kind !== "room" || prev.activeRoom !== roomId;
      const nextRooms = shouldUpdatePreview
        ? prevState.rooms?.map((r) => {
            if (r.id !== roomId) return r;
            const newer = r.lastId == null || msg.id >= r.lastId;
            const bumpUnread = !msg.mine && !alreadyInRoom && prevViewingOtherRoom;
            if (!newer && !bumpUnread) return r;
            const preview = msg.text.replace(/\s+/g, " ").trim().slice(0, 140);
            return {
              ...r,
              ...(newer
                ? {
                    last: preview || r.last,
                    lastId: msg.id,
                    lastAt: msg.at ?? r.lastAt,
                    lastMine: msg.mine,
                  }
                : {}),
              ...(bumpUnread ? { unread: (r.unread ?? 0) + 1 } : {}),
            };
          })
        : prevState.rooms;

      const nextState =
        shouldUpdateChat || nextRooms !== prevState.rooms
          ? {
              ...prevState,
              ...(shouldUpdateChat ? { chat: reconcileOptimisticMessages(prevState.chat, [msg], rt.optimisticMeta, clientIdMap) } : {}),
              ...(nextRooms !== prevState.rooms ? { rooms: nextRooms } : {}),
            }
          : prevState;

      return {
        ...pruned,
        state: nextState,
      };
    });
  };

  const mergeQueuedWithOptimistic = (
    roomId: number,
    prevQueued: readonly QueuedMessage[] | undefined,
    serverQueued: readonly QueuedMessage[],
  ): QueuedMessage[] => {
    const metaMap = rt.optimisticMeta;
    if (!metaMap || !prevQueued || prevQueued.length === 0) return [...serverQueued];
    const pendingOptimistic = prevQueued.filter((q) => {
      if (q.id >= 0) return false;
      const meta = metaMap.get(q.id);
      if (!meta || !meta.queued || meta.roomId !== roomId) return false;
      if (serverQueued.some((s) => (s.fullText ?? s.text).trim() === meta.text.trim())) {
        metaMap.delete(q.id);
        return false;
      }
      return true;
    });
    return pendingOptimistic.length > 0 ? [...serverQueued, ...pendingOptimistic] : [...serverQueued];
  };

  const applyRoomStreamEvent = (room: number, evt: RoomStreamEvent): void => {
    const ls = rt.liveStore.getState();
    switch (evt.kind) {
      case "snapshot":
        ls.applySnapshot(room, evt.payload);
        if (evt.payload.live?.context !== undefined) {
          const liveContext = evt.payload.live.context ?? null;
          set((prev) => ({
            roomContextByRoom: { ...prev.roomContextByRoom, [room]: liveContext },
            state: prev.state && prev.state.room === room ? { ...prev.state, roomContext: liveContext } : prev.state,
          }));
        }
        break;
      case "delta":
        ls.applyDelta(room, evt.payload);
        break;
      case "think":
        ls.applyThink(room, evt.payload);
        break;
      case "step":
        ls.applyStep(room, evt.payload);
        break;
      case "plan":
        ls.applyPlan(room, evt.payload);
        break;
      case "subagent":
        ls.applySubagent(room, evt.payload);
        break;
      case "typing":
        ls.applyTyping(room, evt.payload);
        break;
      case "queue": {
        const serverQueued = evt.payload.queued;
        if (rt.optimisticMeta) {
          for (const [id, meta] of rt.optimisticMeta) {
            if (meta.roomId === room && meta.queued && serverQueued.some((q) => (q.fullText ?? q.text).trim() === meta.text.trim())) {
              rt.optimisticMeta.delete(id);
            }
          }
        }
        set((prev) => ({
          queuedByRoom: { ...prev.queuedByRoom, [room]: serverQueued },
          state: prev.state && prev.state.room === room ? { ...prev.state, queued: serverQueued } : prev.state,
        }));
        break;
      }
      case "chat_message":
        handleIncomingChatMessage(room, evt.payload.message, {
          turn: evt.payload.turn,
          agentId: evt.payload.agentId,
          updateRoomPreview: false,
        });
        break;
      case "turn_end":
        ls.endTurn(room, evt.payload.turn, evt.payload.agentId, evt.payload.reason);
        get()
          .refreshRoomState(room)
          .catch(() => undefined);
        break;
    }
  };

  const stopHomeStream = () => {
    rt.homeSseAbort?.abort();
    rt.homeSseAbort = null;
    rt.homeStreamId = null;
    rt.homeStreamClient = null;
    rt.homeFocusRoom = null;
    pendingHomeEvents = [];
    homeConnectedOnce = false;
    if (rt.pollTimer !== null) {
      clearInterval(rt.pollTimer);
      rt.pollTimer = null;
    }
  };

  const stopRoomStream = () => {
    activeStream = null;
    rt.sseAbort?.abort();
    rt.sseAbort = null;
    if (rt.pollTimer !== null && !rt.homeSseAbort) {
      clearInterval(rt.pollTimer);
      rt.pollTimer = null;
    }
  };

  const stopStreams = () => {
    stopHomeStream();
    stopRoomStream();
    rt.connSseAbort?.abort();
    rt.connSseAbort = null;
    rt.prefetchAbort?.abort();
    rt.prefetchAbort = null;
    rt.homeLastSeq = 0;
    deltaSyncInitial = null;
    rt.deltaSync?.setServer(null);
  };

  const startConnectionsStream = (activeClient: OpenSecondApiClient) => {
    rt.connSseAbort?.abort();
    const controller = new AbortController();
    rt.connSseAbort = controller;
    activeClient
      .followConnectionEvents({
        signal: controller.signal,
        onEvent: (kind, evt) => {
          if (kind === "connection.removed") {
            set((s) => ({
              connectionsCache: s.connectionsCache.filter((c) => c.id !== evt.id),
              connectionsVersion: s.connectionsVersion + 1,
            }));
            return;
          }
          if (evt.connection) {
            const incoming = evt.connection;
            set((s) => {
              const exists = s.connectionsCache.some((c) => c.id === incoming.id);
              const next = exists
                ? s.connectionsCache.map((c) => (c.id === incoming.id ? incoming : c))
                : [...s.connectionsCache, incoming];
              return { connectionsCache: next, connectionsVersion: s.connectionsVersion + 1 };
            });
          } else {
            get()
              .refreshConnections()
              .catch(() => undefined);
          }
          if (kind === "connection.auth_expired" || kind === "connection.recovered" || kind === "connection.changed") {
            get()
              .refreshRoomState()
              .catch(() => undefined);
          }
        },
      })
      .catch(() => undefined);
  };

  const applyServerState = (rawState: OpenSecondState) => {
    rt.liveStateArrived = true;
    const liveState = get().liveState;
    const reconciled = reconcilePolledState(liveState, rawState.room, rawState);
    const prev = get();
    const room = reconciled.room;
    const existing = prev.roomMessages[room] ?? [];
    const mergedChat = existing.length === 0 ? reconciled.chat : reconcileOptimisticMessages(existing, reconciled.chat, rt.optimisticMeta);
    const serverPinned = reconciled.pinned ?? [];
    const syncedChat = syncMessagePinFlags(mergedChat, serverPinned);

    const nextNeedRows = (reconciled.working ?? []).filter((w) => w.kind === "task" && (w.state === "needs_you" || Boolean(w.need)));
    const nextApprovals = (reconciled.approvals ?? []).filter((a) => a.state === "pending");
    if (rt.hasBaselineState && prev.connectionMode !== "preview") {
      for (const row of nextNeedRows) {
        const tid = row.task ?? 0;
        if (tid > 0 && !rt.seenNeedTaskIds.has(tid)) {
          const targetRoomId = reconciled.rooms?.find((r) => row.pid != null && r.project === row.pid)?.id ?? 1;
          notifyRoomOs({
            roomId: targetRoomId,
            importance: "important",
            eventTitle: "Needs your input",
            body: row.title,
            deepLink: `opensecond://task/${tid}`,
          });
        }
      }
      for (const appr of nextApprovals) {
        if (!rt.seenApprovalIds.has(appr.id)) {
          const targetRoomId = reconciled.agents?.find((a) => a.id === appr.agent)?.room ?? 1;
          notifyRoomOs({
            roomId: targetRoomId,
            importance: "important",
            eventTitle: "Approval requested",
            body: appr.summary || appr.target || appr.kind,
            deepLink: `opensecond://approval/${appr.id}`,
          });
        }
      }
    }
    rt.hasBaselineState = true;
    for (const row of nextNeedRows) {
      if (row.task && row.task > 0) rt.seenNeedTaskIds.add(row.task);
    }
    for (const appr of nextApprovals) {
      rt.seenApprovalIds.add(appr.id);
    }

    const nextQueued = mergeQueuedWithOptimistic(room, prev.queuedByRoom[room], reconciled.queued ?? []);
    const busyMode: BusySendMode = reconciled.busySendMode ?? prev.busySendMode ?? "queue";
    const showContextIndicator = reconciled.showContextIndicator ?? prev.showContextIndicator ?? true;
    const roomContext = reconciled.roomContext ?? reconciled.live?.context ?? null;

    if (!liveState.following[room]) {
      liveState.set(room, reconciled.live ?? null);
    }

    const nextRoomNotifications = extractRoomNotificationsMap(reconciled);
    // Preserve bounded/task thread rooms delivered via /api/sync or POST /api/threads because
    // GET /api/state intentionally excludes task/bounded rooms from state.rooms.
    const mergedRooms = (() => {
      const incoming = reconciled.rooms;
      const prevRooms = prev.state?.rooms;
      if (!incoming || !prevRooms?.length) return incoming;
      const incomingIds = new Set(incoming.map((r) => r.id));
      const preservedThreads = prevRooms.filter((r) => (r.kind === "bounded" || r.task != null) && !incomingIds.has(r.id));
      return preservedThreads.length > 0 ? [...incoming, ...preservedThreads] : incoming;
    })();
    const reconciledWithThreads: OpenSecondState = mergedRooms !== reconciled.rooms ? { ...reconciled, rooms: mergedRooms } : reconciled;
    const matchesActiveRoom = room === prev.activeRoom;
    const nextState: OpenSecondState =
      !matchesActiveRoom && prev.state && prev.state.room === prev.activeRoom
        ? {
            ...reconciledWithThreads,
            room: prev.state.room,
            busy: prev.state.busy,
            live: prev.state.live,
            unread: prev.state.unread,
            chat: prev.state.chat,
            earlier: prev.state.earlier,
            roomTarget: prev.state.roomTarget,
            roomNotifications: prev.state.roomNotifications,
            roomContext: prev.state.roomContext,
            thread: prev.state.thread,
            nodeCard: prev.state.nodeCard,
            nodeLinks: prev.state.nodeLinks,
            pinned: prev.state.pinned,
            queued: prev.state.queued,
            t3Running: prev.state.t3Running,
          }
        : { ...reconciledWithThreads, chat: syncedChat, queued: nextQueued };

    const nextHasEarlier =
      existing.length > reconciled.chat.length ? (prev.roomHasEarlier[room] ?? reconciled.earlier) : reconciled.earlier;
    const pruned = pruneStoreRooms(
      rt,
      prev,
      { ...prev.roomMessages, [room]: syncedChat },
      { ...prev.roomHasEarlier, [room]: nextHasEarlier },
      { ...prev.pinnedByRoom, [room]: serverPinned },
      room,
    );
    set({
      state: nextState,
      busySendMode: busyMode,
      showContextIndicator,
      roomContextByRoom: { ...prev.roomContextByRoom, [room]: roomContext },
      ...pruned,
      queuedByRoom: { ...prev.queuedByRoom, [room]: nextQueued },
      roomNotificationsByRoom: { ...prev.roomNotificationsByRoom, ...nextRoomNotifications },
      liveTurn: liveState.byRoom[prev.activeRoom] ?? null,
    });

    if (prev.connectionMode !== "preview" && prev.primaryUrl) {
      const bridge = getDesktopBridge();
      if (hasMirrorPersistence(bridge)) {
        if (matchesActiveRoom) {
          const sanitizedState = sanitizeStateForCache({ ...nextState, chat: syncedChat, earlier: nextHasEarlier, pinned: serverPinned });
          bridge.mirror.ingestLegacyState(prev.primaryUrl, room, sanitizedState).catch(() => undefined);
        } else {
          const sanitizedMsgs = sanitizeMessagesForCache(syncedChat);
          bridge.mirror.upsertRoomMessages(prev.primaryUrl, room, sanitizedMsgs, { hasEarlier: nextHasEarlier }).catch(() => undefined);
        }
      } else {
        if (matchesActiveRoom) {
          persistWorkspaceSnapshot(prev.primaryUrl, room, nextState);
        }
        persistRoomSnapshot(prev.primaryUrl, room, syncedChat, serverPinned);
      }
    }

    if (!matchesActiveRoom && rt.client && prev.connectionMode !== "preview") {
      const activeRow = reconciled.rooms?.find((r) => r.id === prev.activeRoom);
      if (activeRow) {
        const activeMsgs = get().roomMessages[prev.activeRoom] ?? [];
        let latestSaid: ChatMsg | undefined;
        for (let i = activeMsgs.length - 1; i >= 0; i -= 1) {
          if (!activeMsgs[i]?.event) {
            latestSaid = activeMsgs[i];
            break;
          }
        }
        const activeStale =
          activeRow.lastId != null
            ? latestSaid === undefined || activeRow.lastId > latestSaid.id
            : activeRow.lastAt != null && (latestSaid?.at == null || Date.parse(activeRow.lastAt) > Date.parse(latestSaid.at));
        const watermark = `${prev.activeRoom}:${activeRow.lastId ?? ""}:${activeRow.lastAt ?? ""}:${activeRow.last ?? ""}`;
        if (activeStale && rt.reconciledRoomWatermarks.get(prev.activeRoom) !== watermark) {
          rt.reconciledRoomWatermarks.set(prev.activeRoom, watermark);
          get()
            .refreshRoomState(prev.activeRoom)
            .catch(() => undefined);
        }
      }
    }

    const nextThemeAt = reconciled.theme?.at ?? null;
    if (
      prev.connectionMode !== "preview" &&
      rt.client &&
      !rt.initialThemeFetchInFlight &&
      nextThemeAt &&
      nextThemeAt !== rt.lastSeenThemeAt
    ) {
      rt.lastSeenThemeAt = nextThemeAt;
      rt.client
        .getTheme()
        .then((nextPage) => {
          if (!nextPage?.choice) return;
          rt.lastSeenThemeAt = nextPage.choice.at ?? nextThemeAt;
          rt.lastThemeSyncCallback?.(nextPage);
        })
        .catch(() => undefined);
    }

    if (activeStream && activeStream.room === prev.activeRoom && rt.client === activeStream.client) {
      const desiredDelivery = resolveRoomLiveDelivery(activeStream.room, nextState);
      if (desiredDelivery !== activeStream.delivery) {
        startRoomStream(activeStream.client, activeStream.room);
      }
    }
  };

  const startRoomStream = (activeClient: OpenSecondApiClient, room: number) => {
    stopRoomStream();
    const controller = new AbortController();
    rt.sseAbort = controller;
    const delivery = resolveRoomLiveDelivery(room, get().state);
    activeStream = { client: activeClient, room, delivery };

    activeClient
      .followRoomLive({
        room,
        delivery,
        signal: controller.signal,
        onConnection: (following) => {
          if (controller.signal.aborted) return;
          rt.liveStore.getState().setFollowing(room, following);
          handleSseConnectionChange(following, controller.signal.aborted);
        },
        onLegacyLive: (live) => {
          rt.liveStore.getState().set(room, live);
        },
        onStreamEvent: (evt) => {
          applyRoomStreamEvent(room, evt);
        },
        onApprovals: () => {
          get()
            .refreshRoomState(room)
            .catch(() => undefined);
        },
        onRoomNotifications: (evt) => {
          activeClient.resetStateCache();
          get().applyRoomNotificationsEvent(evt);
        },
        onRoomContext: (evt) => {
          activeClient.resetStateCache();
          get().applyRoomContextEvent(evt);
        },
        onRooms: (evt) => {
          activeClient.resetStateCache();
          if (evt.kind === "deleted") {
            get().removeRoomLocally(evt.room);
          }
          get()
            .refreshRoomState()
            .catch(() => undefined);
        },
        onTaskLive: (evt) => {
          activeClient.resetStateCache();
          const curState = get();
          const prevEvt = curState.taskLiveById[evt.taskId];
          const seenInStore = Boolean(curState.state?.issues?.some((iss) => iss.id === evt.taskId));
          const seenInExecutions = Boolean(curState.state?.executions?.some((e) => e.task === evt.taskId));
          const prevRunning = prevEvt ? prevEvt.state === "running" || prevEvt.state === "queued" : false;
          const nextRunning = evt.state === "running" || evt.state === "queued";
          get().applyTaskLiveEvent(evt);
          if (!seenInStore || prevRunning !== nextRunning || (nextRunning && !seenInExecutions)) {
            get()
              .refreshRoomState(room)
              .catch(() => undefined);
          }
        },
        onOnboardingChanged: (evt) => {
          get().applyOnboardingChanged(evt);
        },
        onGoals: () => {
          get().bumpGoalsVersion();
        },
        onPluginEvent: (evt) => {
          get().applyPluginEvent(evt);
        },
      })
      .catch(() => undefined);

    rt.pollTimer = setInterval(() => {
      get()
        .refreshRoomState(room)
        .catch(() => undefined);
    }, 10_000);
  };

  const pushLiveFocus = async (activeClient: OpenSecondApiClient, streamId: string, roomId: number): Promise<void> => {
    const seq = (rt.homeFocusSyncSeq ?? 0) + 1;
    rt.homeFocusSyncSeq = seq;
    const controller = rt.homeSseAbort;
    try {
      const res = await activeClient.setLiveFocus({ streamId, room: roomId }, controller?.signal);
      if (seq !== rt.homeFocusSyncSeq || rt.client !== activeClient || rt.homeSseAbort !== controller || controller?.signal.aborted) {
        return;
      }
      if (res.ok) {
        rt.liveStore.getState().setFollowing(roomId, true);
      } else if (res.streamNotFound) {
        rt.homeStreamId = null;
        startHomeStream(activeClient);
      } else if (res.unsupported) {
        rt.homeStreamSupported = false;
        stopHomeStream();
        startRoomStream(activeClient, get().activeRoom);
      }
    } catch {
      // Transient focus update error leaves stream alive until reconnect or next switch
    }
  };

  const startHomeStream = (activeClient: OpenSecondApiClient): void => {
    if (typeof activeClient.followHomeLive !== "function") {
      startRoomStream(activeClient, get().activeRoom);
      return;
    }
    stopHomeStream();
    stopRoomStream();
    const controller = new AbortController();
    const initialRoom = get().activeRoom;
    let openedFocusRoom = initialRoom;
    rt.homeSseAbort = controller;
    rt.homeStreamClient = activeClient;
    rt.homeStreamId = null;
    rt.homeFocusRoom = initialRoom;

    activeClient
      .followHomeLive({
        signal: controller.signal,
        getSince: () => (rt.deltaSync ? rt.deltaSync.getState().lastSeq : (rt.homeLastSeq ?? 0)),
        getFocusRoom: () => {
          openedFocusRoom = rt.homeFocusRoom ?? get().activeRoom;
          return openedFocusRoom;
        },
        onStreamReady: (streamId) => {
          if (controller.signal.aborted || rt.client !== activeClient) return;
          rt.homeStreamId = streamId;
          const targetRoom = rt.homeFocusRoom ?? get().activeRoom;
          if (targetRoom !== openedFocusRoom) {
            pushLiveFocus(activeClient, streamId, targetRoom).catch(() => undefined);
          }
        },
        onConnection: (following) => {
          if (controller.signal.aborted) return;
          if (!following) rt.homeStreamId = null;
          const focused = rt.homeFocusRoom ?? get().activeRoom;
          rt.liveStore.getState().setFollowing(focused, following);
          const wasConnected = get().sseConnected;
          handleSseConnectionChange(following, controller.signal.aborted);
          scheduleHomePoll();
          if (following && !wasConnected && homeConnectedOnce) {
            syncDeltaNow().catch(() => undefined);
          }
          if (following) {
            homeConnectedOnce = true;
          }
        },
        onUnsupported: () => {
          if (controller.signal.aborted || rt.client !== activeClient) return;
          rt.homeStreamSupported = false;
          stopHomeStream();
          startRoomStream(activeClient, get().activeRoom);
        },
        onEvent: (evt) => {
          if (controller.signal.aborted) return;
          const curServer = normServerUrl(get().primaryUrl);
          if (!curServer) return;
          if (rt.deltaSync) {
            if (rt.deltaSync.getState().serverId !== curServer) {
              rt.deltaSync.setServer(curServer, deltaSyncInitial ?? undefined);
              scheduleHomePoll();
            }
            rt.deltaSync.receiveSseEvent(evt);
            return;
          }
          pendingHomeEvents.push(evt);
          ensureDeltaSync(curServer).catch(() => undefined);
        },
        onStreamEvent: (streamEvt, streamFocusRoom) => {
          if (controller.signal.aborted) return;
          const targetRoom = rt.homeFocusRoom ?? streamFocusRoom ?? get().activeRoom;
          applyRoomStreamEvent(targetRoom, streamEvt);
        },
        onApprovals: () => {
          get()
            .refreshRoomState(rt.homeFocusRoom ?? get().activeRoom)
            .catch(() => undefined);
        },
        onRoomNotifications: (evt) => {
          activeClient.resetStateCache();
          get().applyRoomNotificationsEvent(evt);
        },
        onRoomContext: (evt) => {
          activeClient.resetStateCache();
          get().applyRoomContextEvent(evt);
        },
        onRooms: (evt) => {
          activeClient.resetStateCache();
          if (evt.kind === "deleted") {
            get().removeRoomLocally(evt.room);
          }
          get()
            .refreshRoomState()
            .catch(() => undefined);
        },
        onTaskLive: (evt) => {
          activeClient.resetStateCache();
          const curState = get();
          const room = rt.homeFocusRoom ?? curState.activeRoom;
          const prevEvt = curState.taskLiveById[evt.taskId];
          const seenInStore = Boolean(curState.state?.issues?.some((iss) => iss.id === evt.taskId));
          const seenInExecutions = Boolean(curState.state?.executions?.some((e) => e.task === evt.taskId));
          const prevRunning = prevEvt ? prevEvt.state === "running" || prevEvt.state === "queued" : false;
          const nextRunning = evt.state === "running" || evt.state === "queued";
          get().applyTaskLiveEvent(evt);
          if (!seenInStore || prevRunning !== nextRunning || (nextRunning && !seenInExecutions)) {
            get()
              .refreshRoomState(room)
              .catch(() => undefined);
          }
        },
        onOnboardingChanged: (evt) => {
          get().applyOnboardingChanged(evt);
        },
        onGoals: () => {
          get().bumpGoalsVersion();
        },
        onPluginEvent: (evt) => {
          get().applyPluginEvent(evt);
        },
        onUnscopedChatMessage: (evt) => {
          if (controller.signal.aborted) return;
          handleIncomingChatMessage(rt.homeFocusRoom ?? get().activeRoom, evt.payload.message, {
            turn: evt.payload.turn,
            agentId: evt.payload.agentId,
            updateRoomPreview: true,
          });
        },
      })
      .catch(() => undefined);

    scheduleHomePoll();
  };

  const startLiveStream = (activeClient: OpenSecondApiClient, room: number): void => {
    if ((rt.homeStreamSupported ?? true) && typeof activeClient.followHomeLive === "function") {
      startHomeStream(activeClient);
      return;
    }
    startRoomStream(activeClient, room);
  };

  const focusLiveRoom = (room: number): void => {
    if (!rt.client) return;
    if ((rt.homeStreamSupported ?? true) && rt.homeSseAbort && rt.homeStreamClient === rt.client) {
      const prevFocus = rt.homeFocusRoom;
      rt.homeFocusRoom = room;
      if (prevFocus !== null && prevFocus !== room) {
        // Flip following off without wiping byRoom[prevFocus], so background live turns stay visible and LRU-protected.
        rt.liveStore.setState((ls) => ({ following: { ...ls.following, [prevFocus]: false } }));
      }
      if (rt.homeStreamId) {
        pushLiveFocus(rt.client, rt.homeStreamId, room).catch(() => undefined);
      }
      return;
    }
    if (!(rt.homeStreamSupported ?? true)) {
      startRoomStream(rt.client, room);
      return;
    }
    startHomeStream(rt.client);
  };

  const preloadTopRooms = async (opts?: { spaceId?: number }): Promise<void> => {
    const cur = get();
    if (!rt.client || !cur.primaryUrl || !cur.state || isPreloadBlockedMode(cur.connectionMode)) return;
    rt.prefetchAbort?.abort();
    const controller = new AbortController();
    rt.prefetchAbort = controller;
    const myGen = rt.connectGeneration;
    try {
      const { runRoomPreload } = await import("./mirrorPreload.ts");
      if (controller.signal.aborted || myGen !== rt.connectGeneration) return;
      await runRoomPreload({ rt, set, get, signal: controller.signal, connectGen: myGen, spaceId: opts?.spaceId });
    } finally {
      if (rt.prefetchAbort === controller) rt.prefetchAbort = null;
    }
  };

  return {
    notifyRoomOs,
    stopHomeStream,
    stopRoomStream,
    stopStreams,
    startConnectionsStream,
    applyServerState,
    startHomeStream,
    startRoomStream,
    startLiveStream,
    focusLiveRoom,
    retryPendingFailedSends,
    syncDeltaNow,
    preloadTopRooms,
  };
}
