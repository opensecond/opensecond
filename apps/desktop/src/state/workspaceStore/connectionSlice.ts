import type { MirrorOutboxRecord } from "@opensecond/client-sync/mappers";
import {
  buildReachabilityProbeTargets,
  classifyServerFailure,
  createInternetProbeController,
  isLoopbackUrl,
} from "@opensecond/connect/reachability";
import { ApiError } from "@/api/client.ts";
import { FailoverController, isTransportFailure, NO_INTERNET_ERROR, SLOW_CONNECTION_ERROR } from "@/api/failover.ts";
import { SessionKeeper } from "@/api/sessionKeeper.ts";
import type { BusySendMode } from "@/api/types.ts";
import { clearHeicPreviewCache } from "@/features/fileViewer/heicClient.ts";
import { clearDesktopOpsOutbox, decodeOpsOutboxRecords, loadDesktopOpsOutbox, persistOpsOutboxEntry } from "@/features/chat/opsOutbox.ts";
import { clearRoomIconCaches } from "@/features/notifications/roomIconRenderer.ts";
import { applyScopeView } from "@/features/shell/channels.ts";
import { getDesktopBridge, isElectronMirrorBridge } from "@/platform/bridge.ts";
import type { SessionTokens } from "@/shared/ipc.ts";
import { desktopPerf } from "../clientPerf.ts";
import { clearServerOfflineCache, hydrateWorkspaceFromMirrorOrCache } from "../offlineCache.ts";
import { extractRoomNotificationsMap, revokeAllAttachments } from "./helpers.ts";
import { projectServerDrafts } from "./composerSlice.ts";
import { rememberLastServer } from "./preferences.ts";
import { pruneStoreRooms } from "./roomMemoryLru.ts";
import type { FailedOutgoing, WorkspaceGet, WorkspaceRuntime, WorkspaceSet, WorkspaceState, WorkspaceSyncController } from "./types.ts";

function decodePersistedOutbox(rows: readonly MirrorOutboxRecord[]): Record<number, FailedOutgoing[]> {
  const result: Record<number, FailedOutgoing[]> = {};
  for (const row of rows) {
    if (row.kind !== "send_message") continue;
    let parsed: unknown;
    try {
      parsed = JSON.parse(row.payloadJson) as unknown;
    } catch {
      continue;
    }
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) continue;
    const payload = parsed as Partial<FailedOutgoing>;
    const room =
      typeof payload.room === "number" && Number.isInteger(payload.room) && payload.room > 0
        ? payload.room
        : typeof row.roomId === "number" && Number.isInteger(row.roomId) && row.roomId > 0
          ? row.roomId
          : null;
    if (room === null) continue;
    const text = typeof payload.text === "string" ? payload.text : "";
    const files = Array.isArray(payload.files) ? payload.files : [];
    const quotes = Array.isArray(payload.quotes) ? payload.quotes : undefined;
    const replyTargets = Array.isArray(payload.replyTargets) ? payload.replyTargets : undefined;
    if (!text && files.length === 0 && (!quotes || quotes.length === 0) && (!replyTargets || replyTargets.length === 0)) {
      continue;
    }
    const clientId = typeof payload.clientId === "string" && payload.clientId.trim() ? payload.clientId : row.clientId;
    const localId = typeof payload.localId === "string" && payload.localId.trim() ? payload.localId : `outbox-${row.clientId}`;
    const retryable = row.status === "failed" ? false : typeof payload.retryable === "boolean" ? payload.retryable : true;
    const error =
      typeof row.lastError === "string" && row.lastError.trim()
        ? row.lastError
        : typeof payload.error === "string" && payload.error.trim()
          ? payload.error
          : "Waiting to resend…";
    const at =
      typeof payload.at === "string" && payload.at.trim() ? payload.at : row.createdAt?.trim() ? row.createdAt : new Date().toISOString();
    const mode: BusySendMode | undefined = payload.mode === "queue" || payload.mode === "interrupt" ? payload.mode : undefined;
    const item: FailedOutgoing = {
      localId,
      clientId,
      retryable,
      room,
      text,
      files,
      ...(typeof payload.replyTo === "number" ? { replyTo: payload.replyTo } : {}),
      ...(typeof payload.replyQuote === "string" ? { replyQuote: payload.replyQuote } : {}),
      ...(quotes && quotes.length > 0 ? { quotes } : {}),
      ...(replyTargets && replyTargets.length > 0 ? { replyTargets } : {}),
      ...(mode ? { mode } : {}),
      error,
      at,
    };
    const bucket = result[room] ?? [];
    bucket.push(item);
    result[room] = bucket;
  }
  return result;
}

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

const DEFAULT_RELAY_ORIGIN = "https://relay.opensecond.ai";

function defaultIsOsOnline(): boolean {
  return typeof navigator === "undefined" || typeof navigator.onLine !== "boolean" ? true : navigator.onLine;
}

function createDesktopInternetProbe(rt: WorkspaceRuntime): { probe: () => Promise<boolean>; reset: () => void } {
  const fetchFn = rt.options.fetchImpl ?? globalThis.fetch.bind(globalThis);
  let loaded = false;
  let directoryUrl: string | null = null;
  let liteUrl: string | null = null;
  const loadEndpoints = async (): Promise<void> => {
    if (loaded) return;
    loaded = true;
    const bridge = getDesktopBridge();
    const [acct, info] = await Promise.all([
      bridge.account?.getStatus?.().catch(() => null) ?? Promise.resolve(null),
      bridge.platform?.getInfo?.().catch(() => null) ?? Promise.resolve(null),
    ]);
    directoryUrl = acct?.activeAccount?.directoryUrl ?? acct?.defaultConfig?.directoryUrl ?? null;
    liteUrl = info?.liteUrl ?? null;
  };
  const controller = createInternetProbeController({
    getTargets: () =>
      buildReachabilityProbeTargets({
        directoryUrl,
        fallbackRelayOrigin: DEFAULT_RELAY_ORIGIN,
        liteUrl,
      }),
    fetchImpl: fetchFn,
  });
  return {
    probe: async () => {
      await loadEndpoints();
      return controller.probe();
    },
    reset: () => controller.reset(),
  };
}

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
      rt.homeStreamSupported = true;
      rt.homeStreamId = null;
      rt.homeLastSeq = 0;
      rt.optimisticMeta.clear();
      rt.autoRetryInFlight = false;
      rt.netCleanup?.();
      rt.netCleanup = null;
      rt.failoverCtrl?.stop();
      const prevPrimary = get().primaryUrl;
      const normalizedNext = primaryUrl.trim().replace(/\/+$/, "");
      if (prevPrimary && prevPrimary.trim().replace(/\/+$/, "") !== normalizedNext) {
        clearServerOfflineCache(prevPrimary).catch(() => undefined);
        clearDesktopOpsOutbox(prevPrimary);
        clearHeicPreviewCache();
        clearRoomIconCaches();
      }
      rt.connectGeneration += 1;
      const myConnectGen = rt.connectGeneration;
      rt.liveStateArrived = false;
      rt.homeStreamSupported = true;
      rt.homeStreamId = null;
      rt.homeLastSeq = 0;
      rt.homeFocusRoom = null;
      rt.nextOptimisticId = -1;
      rt.optimisticMeta.clear();
      rt.autoRetryInFlight = false;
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
              rt.deltaSync?.setServer(null);
              rt.homeStreamId = null;
              rt.homeLastSeq = 0;
              rt.optimisticMeta.clear();
              rt.autoRetryInFlight = false;
              rt.netCleanup?.();
              rt.netCleanup = null;
              rt.failoverCtrl?.stop();
              clearDesktopOpsOutbox(sessionUrl);
              clearServerOfflineCache(sessionUrl).catch(() => undefined);
              set({
                connectionMode: "signed_out",
                sseConnected: false,
                failedSends: {},
                opsOutboxByMessage: {},
                lastError: "This device was signed out of the hut. Pair it again to reconnect.",
              });
              // The server refused the refresh token: a saved copy would only be refused again.
              getDesktopBridge()
                .credentials.clearSession(sessionUrl)
                .catch(() => undefined);
            },
          })
        : null;

      const primaryIsLoopback = isLoopbackUrl(primaryUrl);
      const isOsOnline = rt.options.isOsOnline ?? defaultIsOsOnline;
      const defaultProbe = rt.options.probeInternet ? null : createDesktopInternetProbe(rt);
      const probeInternet = rt.options.probeInternet ?? (defaultProbe ? () => defaultProbe.probe() : undefined);

      const ctrl = new FailoverController({
        primary: { baseUrl: primaryUrl, accessToken, auth: keeper },
        fallback: fallbackUrl ? { baseUrl: fallbackUrl, accessToken: fallbackToken ?? accessToken } : null,
        fetchImpl: rt.options.fetchImpl,
        isOsOnline,
        probeInternet,
        onChange: (snapshot) => {
          if (keeper?.isSignedOut()) return;
          const prevMode = get().connectionMode;
          const active = ctrl.getActiveClient();
          const changedClient = rt.client !== active;
          rt.client = active;
          const nextMode =
            snapshot.health === "no_internet"
              ? "no_internet"
              : snapshot.health === "slow_connecting"
                ? "reconnecting"
                : snapshot.health === "offline"
                  ? "offline"
                  : snapshot.role === "fallback"
                    ? "fallback"
                    : "live";
          set({
            failover: snapshot,
            activeUrl: snapshot.activeUrl,
            connectionMode: nextMode,
          });
          if (snapshot.health === "healthy" || snapshot.health === "degraded") {
            get()
              .drainOpsOutbox()
              .catch(() => undefined);
          }
          if (changedClient) {
            rt.homeStreamSupported = true;
            rt.homeLastSeq = 0;
            const room = get().activeRoom;
            sync.startLiveStream(active, room);
            get()
              .refreshRoomState(room)
              .catch(() => undefined);
          }
          if (
            (prevMode === "reconnecting" || prevMode === "offline" || prevMode === "no_internet") &&
            (nextMode === "live" || nextMode === "fallback")
          ) {
            sync.retryPendingFailedSends().catch(() => undefined);
          }
        },
      });
      rt.failoverCtrl = ctrl;
      if (typeof window !== "undefined" && typeof window.addEventListener === "function") {
        const onOffline = () => {
          if (myConnectGen !== rt.connectGeneration || keeper?.isSignedOut()) return;
          defaultProbe?.reset();
          ctrl.setOsOnline(false);
        };
        const onOnline = () => {
          if (myConnectGen !== rt.connectGeneration || keeper?.isSignedOut()) return;
          defaultProbe?.reset();
          ctrl.setOsOnline(true);
          if (rt.client && get().connectionMode !== "signed_out") {
            const activeRoom = get().activeRoom;
            sync.startLiveStream(rt.client, activeRoom);
            get()
              .refreshRoomState(activeRoom)
              .catch(() => undefined);
            get()
              .drainOpsOutbox()
              .catch(() => undefined);
          }
        };
        window.addEventListener("offline", onOffline);
        window.addEventListener("online", onOnline);
        rt.netCleanup = () => {
          window.removeEventListener("offline", onOffline);
          window.removeEventListener("online", onOnline);
        };
      }
      rt.client = ctrl.getActiveClient();
      const normalizedCacheUrl = ctrl.getPrimaryClient().getBaseUrl();
      const useMirrorOutbox = isElectronMirrorBridge(getDesktopBridge());
      const legacyOpsOutbox = loadDesktopOpsOutbox(normalizedCacheUrl);
      rt.hasBaselineState = false;
      rt.seenApprovalIds.clear();
      rt.notifiedMsgIds.clear();
      rt.roomLruOrder = [];
      revokeAllAttachments(get().attachments);
      set({
        primaryUrl: normalizedCacheUrl,
        fallbackUrl,
        activeUrl: rt.client.getBaseUrl(),
        session: session ?? null,
        connectionMode: "live",
        state: null,
        enteringRoomUnread: null,
        lastError: null,
        failover: ctrl.getSnapshot(),
        roomMessages: {},
        roomHasEarlier: {},
        pinnedByRoom: {},
        queuedByRoom: {},
        roomNotificationsByRoom: {},
        roomNotificationsLoading: {},
        attachments: {},
        drafts: projectServerDrafts(rt.draftsCore, normalizedCacheUrl),
        failedSends: {},
        opsOutboxByMessage: useMirrorOutbox ? {} : legacyOpsOutbox,
        replyTargets: {},
        liveTurn: null,
        pluginState: {},
        reportPane: null,
        fileViewer: null,
        runtime: {
          target: null,
          loading: false,
          error: null,
        },
      });

      const room = get().activeRoom;
      const listOutbox = getDesktopBridge().mirror?.listOutbox;
      if (listOutbox) {
        listOutbox(normalizedCacheUrl, ["pending", "sending", "failed", "review"])
          .then((rows) => {
            if (myConnectGen !== rt.connectGeneration || keeper?.isSignedOut() || get().connectionMode === "signed_out") return;
            const decoded = Array.isArray(rows) && rows.length > 0 ? decodePersistedOutbox(rows) : {};
            const roomEntries = Object.entries(decoded);
            const decodedOps = useMirrorOutbox && Array.isArray(rows) && rows.length > 0 ? decodeOpsOutboxRecords(rows) : {};
            const migratedOpsEntries = useMirrorOutbox ? Object.entries(legacyOpsOutbox).filter(([k]) => !(Number(k) in decodedOps)) : [];
            if (useMirrorOutbox && Object.keys(legacyOpsOutbox).length > 0) {
              for (const [, entry] of migratedOpsEntries) {
                persistOpsOutboxEntry(normalizedCacheUrl, entry);
              }
              clearDesktopOpsOutbox(normalizedCacheUrl);
            }
            const hasOpsUpdates = Object.keys(decodedOps).length > 0 || migratedOpsEntries.length > 0;
            if (roomEntries.length === 0 && !hasOpsUpdates) return;
            let hasRetryable = false;
            let hasPendingOps = false;
            set((prev) => {
              if (myConnectGen !== rt.connectGeneration || keeper?.isSignedOut() || prev.connectionMode === "signed_out") return prev;
              const nextFailedSends = { ...prev.failedSends };
              for (const [rawRoomId, incoming] of roomEntries) {
                const rid = Number(rawRoomId);
                const existing = nextFailedSends[rid] ?? [];
                const seen = new Set(existing.map((f) => f.clientId ?? f.localId));
                const toAdd = incoming.filter((f) => {
                  const key = f.clientId ?? f.localId;
                  if (seen.has(key)) return false;
                  seen.add(key);
                  if (f.retryable) hasRetryable = true;
                  return true;
                });
                if (toAdd.length > 0) {
                  nextFailedSends[rid] = [...toAdd, ...existing];
                }
              }
              let nextOpsOutbox = prev.opsOutboxByMessage;
              if (hasOpsUpdates) {
                nextOpsOutbox = { ...prev.opsOutboxByMessage };
                for (const [rawMsgId, entry] of migratedOpsEntries) {
                  const mid = Number(rawMsgId);
                  if (!(mid in nextOpsOutbox)) {
                    nextOpsOutbox[mid] = entry;
                    if (entry.status === "pending") hasPendingOps = true;
                  }
                }
                for (const [rawMsgId, entry] of Object.entries(decodedOps)) {
                  const mid = Number(rawMsgId);
                  if (!(mid in nextOpsOutbox)) {
                    nextOpsOutbox[mid] = entry;
                    if (entry.status === "pending") hasPendingOps = true;
                  }
                }
              }
              return {
                ...(roomEntries.length > 0 ? { failedSends: nextFailedSends } : {}),
                ...(hasOpsUpdates ? { opsOutboxByMessage: nextOpsOutbox } : {}),
              };
            });
            const curMode = get().connectionMode;
            if (hasRetryable && rt.liveStateArrived && (curMode === "live" || curMode === "fallback")) {
              sync.retryPendingFailedSends().catch(() => undefined);
            }
            if (hasPendingOps && rt.liveStateArrived && (curMode === "live" || curMode === "fallback")) {
              get()
                .drainOpsOutbox()
                .catch(() => undefined);
            }
          })
          .catch(() => undefined);
      }
      const endColdBoot = desktopPerf.startSpan("cold_boot", { roomId: room });
      const hydratePromise = hydrateWorkspaceFromMirrorOrCache(normalizedCacheUrl, room)
        .then((hydrated) => {
          endColdBoot({ source: hydrated.source, hydratedRooms: Object.keys(hydrated.roomMessagesByRoom ?? {}).length });
          if (myConnectGen !== rt.connectGeneration) return null;
          if (!rt.liveStateArrived && (hydrated.workspace || hydrated.room || hydrated.roomMessagesByRoom)) {
            set((prev) => {
              if (myConnectGen !== rt.connectGeneration || rt.liveStateArrived) return prev;
              const hydratedState = hydrated.workspace?.state ?? prev.state;
              const hydratedMessages = hydrated.room?.messages ?? hydratedState?.chat ?? prev.roomMessages[room] ?? [];
              const hydratedPinned = hydrated.room?.pinned ?? hydratedState?.pinned ?? prev.pinnedByRoom[room] ?? [];
              const hydratedContext = hydratedState?.roomContext;
              const mergedRoomMessages = {
                ...prev.roomMessages,
                ...(hydrated.roomMessagesByRoom ?? {}),
                ...(hydratedMessages.length > 0 ? { [room]: hydratedMessages } : {}),
              };
              const mergedRoomHasEarlier = {
                ...prev.roomHasEarlier,
                ...(hydrated.roomHasEarlierByRoom ?? {}),
                ...(hydrated.hasEarlier !== undefined ? { [room]: hydrated.hasEarlier } : {}),
              };
              const mergedPinnedByRoom = {
                ...prev.pinnedByRoom,
                ...(hydratedPinned.length > 0 ? { [room]: hydratedPinned } : {}),
              };
              const pruned = pruneStoreRooms(rt, prev, mergedRoomMessages, mergedRoomHasEarlier, mergedPinnedByRoom, room);
              return {
                ...(hydratedState
                  ? {
                      state: hydratedState,
                      pluginState: hydratedState.pluginState ?? {},
                      roomNotificationsByRoom: extractRoomNotificationsMap(hydratedState),
                    }
                  : {}),
                ...(hydratedContext !== undefined
                  ? { roomContextByRoom: { ...prev.roomContextByRoom, [room]: hydratedContext ?? null } }
                  : {}),
                ...(Object.keys(pruned.roomMessages).length > 0 ? { roomMessages: pruned.roomMessages } : {}),
                ...(Object.keys(pruned.roomHasEarlier).length > 0 ? { roomHasEarlier: pruned.roomHasEarlier } : {}),
                ...(Object.keys(pruned.pinnedByRoom).length > 0 ? { pinnedByRoom: pruned.pinnedByRoom } : {}),
                ...(!prev.spacesLoaded && hydrated.spaces && hydrated.spaces.length > 0
                  ? { spaces: hydrated.spaces, spacesLoaded: true }
                  : {}),
              };
            });
          }
          return hydrated.syncMeta ?? null;
        })
        .catch(() => {
          endColdBoot({ source: "error" });
          return null;
        });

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
        if (get().connectionMode === "live" || get().connectionMode === "fallback") {
          sync.retryPendingFailedSends().catch(() => undefined);
        }
      } else {
        if (stateResult.reason instanceof ApiError && stateResult.reason.status === 401) {
          clearServerOfflineCache(normalizedCacheUrl).catch(() => undefined);
          clearHeicPreviewCache();
        }
        if (!keeper?.isSignedOut() && myConnectGen === rt.connectGeneration) {
          const canDiagnoseOffline = !primaryIsLoopback && isTransportFailure(stateResult.reason);
          const noInternet = canDiagnoseOffline && (!isOsOnline() || (probeInternet ? !(await probeInternet().catch(() => false)) : false));
          if (!keeper?.isSignedOut() && myConnectGen === rt.connectGeneration) {
            if (noInternet) {
              ctrl.setOsOnline(false);
              set({
                connectionMode: "no_internet",
                lastError: NO_INTERNET_ERROR,
              });
            } else if (classifyServerFailure(stateResult.reason) === "timeout") {
              set({
                connectionMode: "reconnecting",
                lastError: SLOW_CONNECTION_ERROR,
              });
            } else {
              set({
                lastError: stateResult.reason instanceof Error ? stateResult.reason.message : "Failed to connect",
              });
            }
          }
        }
      }
      if (pluginsResult.status === "fulfilled") {
        set({ plugins: pluginsResult.value.plugins, pluginsLoaded: true });
      }
      rt.initialThemeFetchInFlight = false;

      // Signed out while connecting (the refresh token was refused): nothing to follow or poll.
      if (keeper?.isSignedOut() || myConnectGen !== rt.connectGeneration) return;
      ctrl.start();
      sync.startLiveStream(rt.client, room);
      sync.startConnectionsStream(rt.client);
      hydratePromise
        .then((syncMeta) => {
          if (myConnectGen !== rt.connectGeneration || keeper?.isSignedOut()) return;
          sync.syncDeltaNow(syncMeta).catch(() => undefined);
        })
        .catch(() => undefined);
      if (stateResult.status === "fulfilled") {
        sync.preloadTopRooms().catch(() => undefined);
      }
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
        clearDesktopOpsOutbox(prevPrimary);
        rt.draftsCore.getState().clearServerDrafts(prevPrimary);
      }
      clearHeicPreviewCache();
      clearRoomIconCaches();
      sync.stopStreams();
      rt.deltaSync?.dispose();
      rt.deltaSync = null;
      rt.deltaSyncLoadPromise = null;
      rt.homeStreamSupported = true;
      rt.homeStreamId = null;
      rt.homeLastSeq = 0;
      rt.optimisticMeta.clear();
      rt.autoRetryInFlight = false;
      rt.netCleanup?.();
      rt.netCleanup = null;
      rt.failoverCtrl?.stop();
      rt.failoverCtrl = null;
      rt.client = null;
      rt.roomLruOrder = [];
      set({ opsOutboxByMessage: {} });
      get().enablePreviewDemo(null);
    },

    tryPrimary: async () => {
      if (!rt.failoverCtrl) return false;
      const res = await rt.failoverCtrl.tryPrimary();
      set({ failover: res.snapshot });
      if (res.switched) {
        rt.client = rt.failoverCtrl.getActiveClient();
        rt.homeStreamSupported = true;
        rt.homeLastSeq = 0;
        const room = get().activeRoom;
        sync.startLiveStream(rt.client, room);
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
        const hadLive = rt.liveStateArrived;
        sync.applyServerState(fresh);
        if (!hadLive && (get().connectionMode === "live" || get().connectionMode === "fallback")) {
          sync.retryPendingFailedSends().catch(() => undefined);
        }
        if (get().connectionMode === "no_internet" && rt.failoverCtrl) {
          rt.failoverCtrl.checkOnce().catch(() => undefined);
        }
        set({ lastError: null });
      } catch (err) {
        if (err instanceof ApiError && err.status === 304) return;
        if (err instanceof ApiError && err.status === 401) {
          const activePrimary = get().primaryUrl;
          if (activePrimary) clearServerOfflineCache(activePrimary).catch(() => undefined);
          clearHeicPreviewCache();
        }
        if (get().connectionMode === "no_internet" && rt.failoverCtrl) {
          rt.failoverCtrl.checkOnce().catch(() => undefined);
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
        rt.roomLruOrder = rt.roomLruOrder.filter((id) => !removed.has(id));
        const serverKey = cur.connectionMode === "preview" ? null : cur.primaryUrl;
        for (const id of removed) {
          rt.draftsCore.getState().clearDraft(serverKey, id);
        }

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
        sync.focusLiveRoom(switchToMain);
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
      rt.deltaSync?.dispose();
      rt.deltaSync = null;
      rt.deltaSyncLoadPromise = null;
      rt.homeStreamSupported = true;
      rt.homeStreamId = null;
      rt.homeLastSeq = 0;
      rt.optimisticMeta.clear();
      rt.autoRetryInFlight = false;
      rt.netCleanup?.();
      rt.netCleanup = null;
      rt.reportAbort?.abort();
      rt.reportAbort = null;
      rt.failoverCtrl?.stop();
      rt.failoverCtrl = null;
      revokeAllAttachments(get().attachments);
      set({ attachments: {} });
    },
  };
}
