import { ApiError } from "@/api/client.ts";
import { FailoverController } from "@/api/failover.ts";
import { SessionKeeper } from "@/api/sessionKeeper.ts";
import { clearHeicPreviewCache } from "@/features/fileViewer/heicClient.ts";
import { clearRoomIconCaches } from "@/features/notifications/roomIconRenderer.ts";
import { applyScopeView } from "@/features/shell/channels.ts";
import { getDesktopBridge } from "@/platform/bridge.ts";
import type { SessionTokens } from "@/shared/ipc.ts";
import { clearServerOfflineCache, hydrateWorkspaceFromCache } from "../offlineCache.ts";
import { extractRoomNotificationsMap, revokeAllAttachments } from "./helpers.ts";
import { rememberLastServer } from "./preferences.ts";
import type { WorkspaceGet, WorkspaceRuntime, WorkspaceSet, WorkspaceState, WorkspaceSyncController } from "./types.ts";

type ConnectionSlice = Pick<
  WorkspaceState,
  | "getClient"
  | "connect"
  | "disconnect"
  | "tryPrimary"
  | "refreshRoomState"
  | "applyScope"
  | "removeRoomLocally"
  | "syncThemeToServer"
  | "dispose"
>;

export function createConnectionSlice(
  rt: WorkspaceRuntime,
  set: WorkspaceSet,
  get: WorkspaceGet,
  sync: WorkspaceSyncController,
): ConnectionSlice {
  return {
    getClient: () => rt.client,

    connect: async ({ primaryUrl, accessToken = null, session = null, fallbackUrl = null, fallbackToken = null, onThemePage }) => {
      sync.stopStreams();
      rt.failoverCtrl?.stop();
      const prevPrimary = get().primaryUrl;
      const normalizedNext = primaryUrl.trim().replace(/\/+$/, "");
      if (prevPrimary && prevPrimary.trim().replace(/\/+$/, "") !== normalizedNext) {
        clearServerOfflineCache(prevPrimary).catch(() => undefined);
        clearHeicPreviewCache();
        clearRoomIconCaches();
      }
      rt.connectGeneration += 1;
      const myConnectGen = rt.connectGeneration;
      rt.liveStateArrived = false;
      rememberLastServer(normalizedNext);

      const sessionUrl = session?.serverUrl ?? normalizedNext;
      // The session with the primary server: renewed on a 401 that asks for a sign-in, kept when the server turns it over.
      const keeper = accessToken
        ? new SessionKeeper({
            baseUrl: primaryUrl,
            tokens: {
              accessToken,
              ...(session?.refreshToken ? { refreshToken: session.refreshToken } : {}),
              ...(session?.deviceId != null ? { deviceId: session.deviceId } : {}),
              ...(session?.expires ? { expires: session.expires } : {}),
            },
            fetchImpl: rt.options.fetchImpl,
            onRenewed: (tokens) => {
              if (myConnectGen !== rt.connectGeneration) return;
              const next: SessionTokens = { ...(get().session ?? { serverUrl: sessionUrl }), ...tokens };
              set({ session: next });
              getDesktopBridge()
                .credentials.setSession(next)
                .catch(() => undefined);
            },
            onSignedOut: () => {
              if (myConnectGen !== rt.connectGeneration) return;
              sync.stopStreams();
              rt.failoverCtrl?.stop();
              set({
                connectionMode: "signed_out",
                sseConnected: false,
                lastError: "This device was signed out of the hut. Pair it again to reconnect.",
              });
              // The server refused the refresh token: a saved copy would only be refused again.
              getDesktopBridge()
                .credentials.clearSession(sessionUrl)
                .catch(() => undefined);
            },
          })
        : null;

      const ctrl = new FailoverController({
        primary: { baseUrl: primaryUrl, accessToken, auth: keeper },
        fallback: fallbackUrl ? { baseUrl: fallbackUrl, accessToken: fallbackToken ?? accessToken } : null,
        fetchImpl: rt.options.fetchImpl,
        onChange: (snapshot) => {
          if (keeper?.isSignedOut()) return;
          const active = ctrl.getActiveClient();
          const changedClient = rt.client !== active;
          rt.client = active;
          set({
            failover: snapshot,
            activeUrl: snapshot.activeUrl,
            connectionMode: snapshot.health === "offline" ? "offline" : snapshot.role === "fallback" ? "fallback" : "live",
          });
          if (changedClient) {
            const room = get().activeRoom;
            sync.startRoomStream(active, room);
            get()
              .refreshRoomState(room)
              .catch(() => undefined);
          }
        },
      });
      rt.failoverCtrl = ctrl;
      rt.client = ctrl.getActiveClient();
      rt.hasBaselineState = false;
      rt.seenNeedTaskIds.clear();
      rt.seenApprovalIds.clear();
      rt.notifiedMsgIds.clear();
      revokeAllAttachments(get().attachments);
      set({
        primaryUrl: ctrl.getPrimaryClient().getBaseUrl(),
        fallbackUrl,
        activeUrl: rt.client.getBaseUrl(),
        session: session ?? null,
        connectionMode: "live",
        state: null,
        lastError: null,
        failover: ctrl.getSnapshot(),
        roomMessages: {},
        roomHasEarlier: {},
        pinnedByRoom: {},
        queuedByRoom: {},
        roomNotificationsByRoom: {},
        roomNotificationsLoading: {},
        attachments: {},
        failedSends: {},
        replyTargets: {},
        liveTurn: null,
        taskLiveById: {},
        taskLiveSeq: 0,
        reportPane: null,
        fileViewer: null,
        runtime: {
          target: null,
          loading: false,
          error: null,
        },
      });

      const room = get().activeRoom;
      const normalizedCacheUrl = ctrl.getPrimaryClient().getBaseUrl();
      hydrateWorkspaceFromCache(normalizedCacheUrl, room)
        .then((hydrated) => {
          if (myConnectGen !== rt.connectGeneration || rt.liveStateArrived) return;
          if (!hydrated.workspace && !hydrated.room) return;
          set((prev) => {
            if (myConnectGen !== rt.connectGeneration || rt.liveStateArrived) return prev;
            const hydratedState = hydrated.workspace?.state ?? prev.state;
            const hydratedMessages = hydrated.room?.messages ?? hydratedState?.chat ?? prev.roomMessages[room] ?? [];
            const hydratedPinned = hydrated.room?.pinned ?? hydratedState?.pinned ?? prev.pinnedByRoom[room] ?? [];
            return {
              ...(hydratedState ? { state: hydratedState, roomNotificationsByRoom: extractRoomNotificationsMap(hydratedState) } : {}),
              ...(hydratedMessages.length > 0 ? { roomMessages: { ...prev.roomMessages, [room]: hydratedMessages } } : {}),
              ...(hydratedPinned.length > 0 ? { pinnedByRoom: { ...prev.pinnedByRoom, [room]: hydratedPinned } } : {}),
            };
          });
        })
        .catch(() => undefined);

      rt.lastThemeSyncCallback = onThemePage ?? rt.options.onThemeSync ?? rt.lastThemeSyncCallback;
      rt.lastSeenThemeAt = null;
      rt.initialThemeFetchInFlight = true;
      const [stateResult, themeResult, pluginsResult] = await Promise.allSettled([
        rt.client.getStateCached(room, true),
        rt.client.getTheme(),
        rt.client.getPlugins(),
      ]);
      if (themeResult.status === "fulfilled" && themeResult.value?.choice) {
        rt.lastSeenThemeAt = themeResult.value.choice.at ?? null;
        rt.lastThemeSyncCallback?.(themeResult.value);
      }
      if (stateResult.status === "fulfilled") {
        sync.applyServerState(stateResult.value);
      } else {
        if (stateResult.reason instanceof ApiError && stateResult.reason.status === 401) {
          clearServerOfflineCache(normalizedCacheUrl).catch(() => undefined);
          clearHeicPreviewCache();
        }
        set({
          lastError: stateResult.reason instanceof Error ? stateResult.reason.message : "Failed to connect",
        });
      }
      if (pluginsResult.status === "fulfilled") {
        set({ plugins: pluginsResult.value.plugins, pluginsLoaded: true });
      }
      rt.initialThemeFetchInFlight = false;

      // Signed out while connecting (the refresh token was refused): nothing to follow or poll.
      if (keeper?.isSignedOut() || myConnectGen !== rt.connectGeneration) return;
      ctrl.start();
      sync.startRoomStream(rt.client, room);
      sync.startConnectionsStream(rt.client);
      get()
        .refreshSpaces()
        .catch(() => undefined);
      get()
        .refreshConnections()
        .catch(() => undefined);
      get()
        .loadRuntimeDetails(room)
        .catch(() => undefined);
    },

    disconnect: () => {
      rt.connectGeneration += 1;
      rt.liveStateArrived = false;
      rt.lastSeenThemeAt = null;
      rt.initialThemeFetchInFlight = false;
      const prevPrimary = get().primaryUrl;
      if (prevPrimary) {
        clearServerOfflineCache(prevPrimary).catch(() => undefined);
      }
      clearHeicPreviewCache();
      clearRoomIconCaches();
      sync.stopStreams();
      rt.failoverCtrl?.stop();
      rt.failoverCtrl = null;
      rt.client = null;
      get().enablePreviewDemo(null);
    },

    tryPrimary: async () => {
      if (!rt.failoverCtrl) return false;
      const res = await rt.failoverCtrl.tryPrimary();
      set({ failover: res.snapshot });
      if (res.switched) {
        rt.client = rt.failoverCtrl.getActiveClient();
        const room = get().activeRoom;
        sync.startRoomStream(rt.client, room);
        await get().refreshRoomState(room);
      }
      return res.switched;
    },

    refreshRoomState: async (targetRoom) => {
      if (!rt.client || get().connectionMode === "signed_out") return;
      const room = targetRoom ?? get().activeRoom;
      const seq = (rt.roomRefreshSeq.get(room) ?? 0) + 1;
      rt.roomRefreshSeq.set(room, seq);
      try {
        const fresh = await rt.client.getStateCached(room, true);
        if (rt.roomRefreshSeq.get(room) !== seq) return;
        sync.applyServerState(fresh);
        set({ lastError: null });
      } catch (err) {
        if (err instanceof ApiError && err.status === 304) return;
        if (err instanceof ApiError && err.status === 401) {
          const activePrimary = get().primaryUrl;
          if (activePrimary) clearServerOfflineCache(activePrimary).catch(() => undefined);
          clearHeicPreviewCache();
        }
        set({ lastError: err instanceof Error ? err.message : "State sync error" });
      }
    },

    applyScope: (view) => set((cur) => (cur.state ? { state: applyScopeView(cur.state, view) } : cur)),

    removeRoomLocally: (roomId) => {
      let switchToMain: number | null = null;
      set((cur) => {
        const removed = new Set<number>([roomId]);
        let grew = true;
        while (grew) {
          grew = false;
          for (const r of cur.state?.rooms ?? []) {
            if (r.parent != null && removed.has(r.parent) && !removed.has(r.id)) {
              removed.add(r.id);
              grew = true;
            }
          }
        }
        const omitIds = <T>(record: Record<number, T>): Record<number, T> => {
          const next = { ...record };
          for (const id of removed) delete next[id];
          return next;
        };
        const nextRooms = cur.state?.rooms?.filter((r) => !removed.has(r.id) && (r.parent == null || !removed.has(r.parent)));
        const nextStarred = cur.state?.starred?.filter((id) => !removed.has(id));
        const nextTaskThreads = cur.state?.taskThreads?.filter((t) => !removed.has(t.room));
        const nextState = cur.state
          ? {
              ...cur.state,
              ...(nextRooms !== undefined ? { rooms: nextRooms } : {}),
              ...(nextStarred !== undefined ? { starred: nextStarred } : {}),
              ...(nextTaskThreads !== undefined ? { taskThreads: nextTaskThreads } : {}),
            }
          : cur.state;

        const viewingDeleted =
          removed.has(cur.activeRoom) || ((cur.route.kind === "room" || cur.route.kind === "nodeDetails") && removed.has(cur.route.roomId));
        const mainId =
          nextRooms?.find((r) => r.id === 1)?.id ?? nextRooms?.find((r) => r.project === null || r.project === undefined)?.id ?? 1;
        if (viewingDeleted) switchToMain = mainId;

        return {
          state: nextState,
          roomMessages: omitIds(cur.roomMessages),
          roomHasEarlier: omitIds(cur.roomHasEarlier),
          pinnedByRoom: omitIds(cur.pinnedByRoom),
          roomNotificationsByRoom: omitIds(cur.roomNotificationsByRoom),
          roomContextByRoom: omitIds(cur.roomContextByRoom),
          drafts: omitIds(cur.drafts),
          replyTargets: omitIds(cur.replyTargets),
          attachments: omitIds(cur.attachments),
          ...(viewingDeleted
            ? {
                activeRoom: mainId,
                route: { kind: "room" as const, roomId: mainId },
              }
            : {}),
        };
      });
      if (switchToMain !== null && rt.client && get().connectionMode !== "preview") {
        sync.startRoomStream(rt.client, switchToMain);
        get()
          .refreshRoomState(switchToMain)
          .catch(() => undefined);
      }
    },

    syncThemeToServer: async (change) => {
      if (!rt.client || get().connectionMode === "preview") return null;
      const nextPage = await rt.client.postTheme(change);
      if (nextPage?.choice) {
        rt.lastSeenThemeAt = nextPage.choice.at ?? null;
        rt.lastThemeSyncCallback?.(nextPage);
      }
      return nextPage;
    },

    dispose: () => {
      sync.stopStreams();
      rt.reportAbort?.abort();
      rt.reportAbort = null;
      rt.failoverCtrl?.stop();
      rt.failoverCtrl = null;
      revokeAllAttachments(get().attachments);
      set({ attachments: {} });
    },
  };
}
