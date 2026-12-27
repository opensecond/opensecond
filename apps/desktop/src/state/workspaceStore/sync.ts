import type { OpenSecondApiClient } from "@/api/client.ts";
import type { BusySendMode, ChatMsg, LiveDeliveryMode, OpenSecondState, RoomNotificationPrefs } from "@/api/types.ts";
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
  reconcileHydratedRoomMessages,
  sanitizeMessagesForCache,
  sanitizeStateForCache,
} from "../offlineCache.ts";
import { isWithinQuietHours } from "../quietHours.ts";
import { evaluateRoomNotification } from "../roomNotifications.ts";
import { extractRoomNotificationsMap, mergeMessagesById, syncMessagePinFlags } from "./helpers.ts";
import { pruneStoreRooms } from "./roomMemoryLru.ts";
import type { WorkspaceGet, WorkspaceRuntime, WorkspaceSet, WorkspaceSyncController } from "./types.ts";

function isPreloadBlockedMode(mode: string): boolean {
  return mode === "preview" || mode === "signed_out" || mode === "no_internet" || mode === "offline";
}

/** Selects live token streaming for 1:1 direct chats and calm buffered typing heartbeats for group channels. */
export function resolveRoomLiveDelivery(roomId: number, state: OpenSecondState | null | undefined): LiveDeliveryMode {
  const roomRow = state?.rooms?.find((r) => r.id === roomId);
  const agents = state?.agents;
  const isDirect = roomRow ? isDirectDmRoom(roomRow, agents) : (agents ?? []).some((a) => agentDmRoomId(a) === roomId) || roomId === 1;
  return isDirect ? LIVE_DELIVERY_STREAMING : LIVE_DELIVERY_BUFFERED;
}

export function createSyncController(rt: WorkspaceRuntime, set: WorkspaceSet, get: WorkspaceGet): WorkspaceSyncController {
  let activeStream: { client: OpenSecondApiClient; room: number; delivery: LiveDeliveryMode } | null = null;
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

  const stopRoomStream = () => {
    activeStream = null;
    rt.sseAbort?.abort();
    rt.sseAbort = null;
    if (rt.pollTimer !== null) {
      clearInterval(rt.pollTimer);
      rt.pollTimer = null;
    }
  };

  const stopStreams = () => {
    stopRoomStream();
    rt.connSseAbort?.abort();
    rt.connSseAbort = null;
    rt.prefetchAbort?.abort();
    rt.prefetchAbort = null;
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
    const mergedChat = existing.length === 0 ? reconciled.chat : reconcileHydratedRoomMessages(existing, reconciled.chat);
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

    // Clear optimistic failures/local echoes when real messages arrive cleanly.
    const nextQueued = reconciled.queued ?? [];
    const busyMode: BusySendMode = reconciled.busySendMode ?? prev.busySendMode ?? "queue";
    const showContextIndicator = reconciled.showContextIndicator ?? prev.showContextIndicator ?? true;
    const roomContext = reconciled.roomContext ?? reconciled.live?.context ?? null;

    if (!liveState.following[room]) {
      liveState.set(room, reconciled.live ?? null);
    }

    const nextRoomNotifications = extractRoomNotificationsMap(reconciled);
    const matchesActiveRoom = room === prev.activeRoom;
    const nextState: OpenSecondState =
      !matchesActiveRoom && prev.state && prev.state.room === prev.activeRoom
        ? {
            ...reconciled,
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
        : reconciled;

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
          if (!following && !controller.signal.aborted && get().sseConnected) {
            desktopPerf.incrementCounter("sse_reconnect");
          }
          rt.liveStore.getState().setFollowing(room, following);
          set((s) => ({
            sseConnected: following,
            connectionMode:
              s.connectionMode === "preview"
                ? "preview"
                : following
                  ? s.failover?.role === "fallback"
                    ? "fallback"
                    : "live"
                  : s.connectionMode === "no_internet" || s.failover?.health === "no_internet"
                    ? "no_internet"
                    : "reconnecting",
          }));
        },
        onLegacyLive: (live) => {
          rt.liveStore.getState().set(room, live);
        },
        onStreamEvent: (evt) => {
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
              const nextQueued = evt.payload.queued;
              set((prev) => ({
                queuedByRoom: { ...prev.queuedByRoom, [room]: nextQueued },
                state: prev.state && prev.state.room === room ? { ...prev.state, queued: nextQueued } : prev.state,
              }));
              break;
            }
            case "chat_message": {
              const msg = evt.payload.message;
              ls.handOff(room, evt.payload.turn, msg.id, evt.payload.agentId);
              const cur = get();
              const alreadyInRoom = (cur.roomMessages[room] ?? []).some((m) => m.id === msg.id);
              const isInactiveWindow = typeof document !== "undefined" && (document.hidden || !document.hasFocus());
              const isOtherRoom = cur.route.kind !== "room" || cur.activeRoom !== room;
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
                  roomId: room,
                  importance: "normal",
                  body: excerpt || "New message",
                  deepLink: `opensecond://room/${room}`,
                });
              }
              set((prev) => {
                const list = prev.roomMessages[room] ?? [];
                const merged = mergeMessagesById(list, [msg]);
                const pruned = pruneStoreRooms(
                  rt,
                  prev,
                  { ...prev.roomMessages, [room]: merged },
                  prev.roomHasEarlier,
                  prev.pinnedByRoom,
                  room,
                );
                if (prev.connectionMode !== "preview" && prev.primaryUrl) {
                  const bridge = getDesktopBridge();
                  if (hasMirrorPersistence(bridge)) {
                    const sanitizedMsg = sanitizeMessagesForCache([msg]);
                    if (sanitizedMsg.length > 0) {
                      bridge.mirror.upsertRoomMessages(prev.primaryUrl, room, sanitizedMsg).catch(() => undefined);
                    }
                  } else {
                    persistRoomSnapshot(prev.primaryUrl, room, merged, prev.pinnedByRoom[room]);
                  }
                }
                return {
                  ...pruned,
                  state:
                    prev.state && prev.state.room === room
                      ? { ...prev.state, chat: mergeMessagesById(prev.state.chat, [msg]) }
                      : prev.state,
                };
              });
              break;
            }
            case "turn_end":
              ls.endTurn(room, evt.payload.turn, evt.payload.agentId, evt.payload.reason);
              get()
                .refreshRoomState(room)
                .catch(() => undefined);
              break;
          }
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
    stopRoomStream,
    stopStreams,
    startConnectionsStream,
    applyServerState,
    startRoomStream,
    preloadTopRooms,
  };
}
