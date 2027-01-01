import AsyncStorage from "@react-native-async-storage/async-storage";
import Constants from "expo-constants";
import * as Crypto from "expo-crypto";
import * as Device from "expo-device";
import { File, FileMode, Paths, UploadType } from "expo-file-system";
import { fetch } from "expo/fetch";
import * as SecureStore from "expo-secure-store";
import { AppState, Platform } from "react-native";
import { getAccountBearerToken, getDirectoryBearerToken } from "@/account/accountStatus";
import { createLiteTokenForwarder } from "@/account/liteToken";
import {
  ApiError,
  AuthSession,
  createApi,
  createHealthCheck,
  createReach,
  createServerAddress,
  createServerHttp,
  failureKindOf,
  slotPrefix,
  type Fetch,
  type OpenFileSliceSource,
  type OpenSecondState,
  type SecureStorage,
  type UploadFile,
} from "@/api";
import { createDirectory, preferredRelayUrl, type Directory } from "@/account/directory";
import { accountConfig } from "@/config/account";
import { resolveLiteUrl } from "@/config/lite";
import { hasUnsent } from "@opensecond/ext-diary/model";
import { createTasksMirrorStore } from "@opensecond/ext-tasks/mirror";
import { createDiaryStore } from "@/features/diary/store";
import { createExpoMediaFs } from "@/features/files/expoMediaFs";
import { createMediaCache } from "@/features/files/mediaCache";
import { resolveHomeDeviceName } from "@/features/machines/huts";
import { createNeedsUiStore } from "@/features/needsYou/store";
import { appleHealth } from "@/health/native";
import { createHealthStore, type HealthKept } from "@/health/sharing";
import { createLiteClient } from "@/lite/client";
import { inBackground, logError } from "@/log";
import { createMirrorDb, deriveServerId } from "@/mirror";
import { createExpoSqliteAdapter } from "@/mirror/expoSqliteAdapter";
import { expoPush } from "@/push/native";
import { createPushStore } from "@/push/registration";
import { buildReachabilityProbeTargets, createInternetProbeController, isLoopbackUrl, isRelayRoute } from "@opensecond/connect";
import { createDeviceKeyStore } from "@/connect/deviceKey";
import { initExpoNativeCrypto } from "@/connect/expoNativeCrypto";
import { getNativeCryptoBackend } from "@/connect/nativeCrypto";
import { createExpoNetworkMonitorSource } from "@/connect/expoNetworkMonitor";
import { createMobileTransport } from "@/connect/mobileTransport";
import { createNetworkMonitor, isNetworkSnapshotOnline } from "@/connect/networkMonitor";
import { createRelayStore } from "@/connect/relayStore";
import { createServerImageLoader } from "@/features/files/serverImageLoader";
import { createActionsStore } from "@/state/actions";
import { createChatStore } from "@/state/chat";
import { mobilePerf } from "@/state/clientPerf";
import { connectionDiagnosis, createConnectionStore, isNoInternet, isSlowConnecting } from "@/state/connection";
import { createSqliteDraftStore } from "@/state/drafts";
import { createFallbackStore } from "@/state/fallback";
import { createLiteStore } from "@/state/lite";
import { createLiveStore } from "@/state/live";
import { createMetadataCache } from "@/state/metadataCache";
import { createPrefsStore } from "@/state/prefs";
import { queryClient, queryKeys } from "@/state/query";
import { createRoomNotificationsStore } from "@/state/roomNotifications";
import { createRoomSyncStore, type RefreshRoomOptions } from "@/state/roomSync";
import { createLiveActivitySync, type LiveActivityKept } from "@/services/liveActivity";
import { activityKit } from "@/services/liveActivityNative";
import { createSessionStore } from "@/state/session";
import { createStateSnapshot } from "@/state/stateSnapshot";
import { createSyncQueueStore, LOCAL_UNPAIRED_SERVER_ID, mobileQueueServerId } from "@/state/syncQueue";
import { createTalkStore } from "@/state/talk";
import { createThemeStore } from "@/state/theme";
import { createOutboxProcessor, createSyncEngine, type DiarySaveMutationPayload } from "@/sync";
import { createExpoPushPreHydrationStorage } from "@/sync/expoPushPreHydrationStorage";

// The app's one set of services, built from the native pieces. Tests build their own from the same factories.
const endColdBootSpan = mobilePerf.startSpan("cold_boot");

const storage: SecureStorage = {
  getItem: (key) => SecureStore.getItemAsync(key),
  setItem: (key, value) => SecureStore.setItemAsync(key, value),
  deleteItem: (key) => SecureStore.deleteItemAsync(key),
};

// The server is typed in at pairing and kept here. Until then the app shows sign-in (Not now needs a server) and asks
// nothing; the reserved .invalid name only makes a stray request fail at once. The fallback server, when there is one,
// is kept beside it with its own session (src/state/fallback.ts).
export const serverAddress = createServerAddress(storage);
const fallbackAddress = createServerAddress(storage, slotPrefix.fallback);
const baseUrl = () => serverAddress.url ?? "http://server.invalid";
// expo/fetch has its own Request and Response types; at runtime it answers what the API layer reads of a DOM Response.
const nativeFetch = fetch as unknown as Fetch;

// The file goes up from disk as it is read, never whole in memory; the reply comes back as a Response like fetch's.
const uploadFile: UploadFile = async (fileUri, url, { headers, signal, onProgress }) => {
  const result = await new File(fileUri).upload(url, {
    httpMethod: "POST",
    uploadType: UploadType.BINARY_CONTENT,
    headers,
    signal,
    onProgress: onProgress && (({ bytesSent, totalBytes }) => totalBytes > 0 && onProgress(bytesSent / totalBytes)),
  });
  return new Response(result.body, { status: result.status, headers: result.headers });
};

const openFileSliceSource: OpenFileSliceSource = async (fileUri) => {
  const file = new File(fileUri);
  const size = file.size;
  if (typeof size !== "number" || !Number.isFinite(size) || size < 0) return null;
  try {
    const handle = file.open(FileMode.ReadOnly);
    return {
      size,
      readSlice: async (offset, length) => {
        handle.offset = offset;
        return await handle.readBytes(length);
      },
      close: () => {
        try {
          handle.close();
        } catch {
          // Handle may already be closed.
        }
      },
    };
  } catch {
    const all = await file.bytes();
    return {
      size: all.byteLength,
      readSlice: (offset, length) => Promise.resolve(all.slice(offset, Math.min(offset + length, all.byteLength))),
    };
  }
};

// What the server calls this phone when the system won't say.
const phoneKind = Platform.OS === "ios" ? "iPhone" : "Android";

const auth = new AuthSession({
  baseUrl,
  fetch: (...args) => mobileTransport.fetch(...args),
  storage,
  newId: Crypto.randomUUID,
  log: logError,
  signDeviceKey: (machineId, code) => deviceKeyStore.signDeviceKeyProof(machineId, code),
});
const fallbackAuth = new AuthSession({
  baseUrl: () => fallbackAddress.url ?? "http://server.invalid",
  fetch: nativeFetch,
  storage,
  newId: Crypto.randomUUID,
  log: logError,
  prefix: slotPrefix.fallback,
});
export const connectionStore = createConnectionStore();
initExpoNativeCrypto();
const deviceKeyStore = createDeviceKeyStore(storage, (size) => Crypto.getRandomBytes(size));
const relayStore = createRelayStore(storage, slotPrefix.server);
export const mobileTransport = createMobileTransport({
  serverAddress,
  nativeFetch,
  nativeUploadFile: uploadFile,
  readFileBytes: (fileUri) => new File(fileUri).bytes(),
  openFileSliceSource,
  deviceKeyStore,
  relayStore,
  random: (size) => Crypto.getRandomBytes(size),
  onRouteChange: (kind) => connectionStore.getState().setRouteKind(kind),
  onSignedOut: () => inBackground(auth.signOut(), "services: sealed signedOut"),
  resolveRelayUrl: async (machineId) => {
    const dir = accountDirectory(getDirectoryBearerToken);
    if (dir === null) return null;
    const machines = await dir.machines().catch(() => null);
    const found = machines?.find((m) => m.id === machineId);
    return found ? preferredRelayUrl(found) || null : null;
  },
  log: logError,
});
const places = { server: { address: serverAddress, auth }, fallback: { address: fallbackAddress, auth: fallbackAuth } };
// Every request goes to the server in use: this phone's server (direct LAN or sealed relay), or its fallback server while down.
const http = createServerHttp({
  places,
  using: () => fallbackStore.getState().using,
  fetch: mobileTransport.fetch,
  uploadFile: mobileTransport.uploadFile,
  openFileSlice: openFileSliceSource,
});
/** Active failover-aware HTTP client bound onto the extension host SDK (`HOST_HTTP_TOKEN`). */
export const serverHttp = http.inUse;
// The account's sign-in token for Ember Lite: handed to Home in memory, never kept on the phone (src/account/liteToken.ts).
export const liteTokenForwarder = createLiteTokenForwarder({
  getToken: getAccountBearerToken,
  put: (token) => api.focus.putLiteToken(token),
  log: logError,
});
export const api = createApi(http.inUse, { liteToken: () => liteTokenForwarder.peekToken() });

const expoMediaFs = createExpoMediaFs();
export const mirrorDb = createMirrorDb(createExpoSqliteAdapter(), {
  onRemoveMediaDir: (hash) => expoMediaFs.deleteDir(expoMediaFs.mediaDirFor(hash)),
});
export const tasksMirror = createTasksMirrorStore(mirrorDb);
export const mediaCache = createMediaCache({ mirror: mirrorDb, fs: expoMediaFs });

export const serverImageLoader = createServerImageLoader({
  fetchResponse: (path, signal) => api.http.send(path, { timeoutMs: 30_000, signal }),
  diskCache: mediaCache.asDiskCache(() => activeServerId()),
});

export const sessionStore = createSessionStore({
  auth,
  api,
  address: serverAddress,
  device: { name: Device.deviceName ?? Device.modelName ?? phoneKind, model: Device.modelName ?? phoneKind },
  reach: createReach(nativeFetch, (size) => Crypto.getRandomBytes(size)),
  fallback: places.fallback,
  revoke: (slot, id) => createApi(http.own[slot]).devices.revoke(id),
  sealedPair: (opts) => mobileTransport.pairSealed(opts),
  accountPair: (opts) => mobileTransport.pairAccount(opts),
  onSignOut: () => mobileTransport.reset(),
});
export const prefsStore = createPrefsStore(AsyncStorage);
export const draftStore = createSqliteDraftStore({ mirror: mirrorDb, legacyStorage: AsyncStorage });
export const themeStore = createThemeStore(api, prefsStore);
export const chatStore = createChatStore(api, {
  readLocalEarlier: (room, beforeId, limit) => {
    const sid = syncEngine.getActiveServerId() ?? activeServerId();
    if (!sid) return [];
    try {
      return mirrorDb.listMessages(sid, room, limit, beforeId);
    } catch (cause) {
      logError("services: readLocalEarlier", cause);
      return [];
    }
  },
  onFetchedEarlier: (room, messages, hasEarlier) => {
    const sid = syncEngine.getActiveServerId() ?? activeServerId();
    if (!sid) return;
    try {
      mirrorDb.upsertMessages(sid, room, messages, { hasEarlier });
    } catch (cause) {
      logError("services: onFetchedEarlier", cause);
    }
  },
});
export const liveStore = createLiveStore();
export const roomNotificationsStore = createRoomNotificationsStore();
export const roomSyncStore = createRoomSyncStore();
export const needsUiStore = createNeedsUiStore();
export const metadataCache = createMetadataCache({ storage: AsyncStorage });

// Legacy JSON snapshot storage kept only for one-time migration and cleanup of the retired 4 MB cache file.
const snapshotFile = () => new File(Paths.cache, "opensecond-state.json");
const legacySnapshotStorage = {
  read: async () => {
    const file = snapshotFile();
    return file.exists ? file.text() : null;
  },
  write: async (text: string) => {
    const file = snapshotFile();
    file.create({ overwrite: true });
    await file.write(text);
  },
  remove: async () => {
    const file = snapshotFile();
    if (file.exists) file.delete();
  },
};
export const stateSnapshot = createStateSnapshot({ storage: legacySnapshotStorage });

export const syncEngine = createSyncEngine({
  mirror: mirrorDb,
  api,
  queryClient,
  chatStore,
  draftStore: {
    hydrateServer: (sid) => draftStore.hydrateServer(sid),
    clearDraft: (sid, roomId) => draftStore.getState().clearDraft(sid, roomId),
    clearServerDrafts: (sid) => draftStore.getState().clearServerDrafts(sid),
  },
  imageLoader: serverImageLoader,
  legacySnapshot: legacySnapshotStorage,
  pushPreHydrationStorage: createExpoPushPreHydrationStorage(),
  supportsZstdDictV1: () => getNativeCryptoBackend().isZstdDictSupported(),
  isDeviceOffline: () => isNoInternet(connectionStore.getState()),
  isCellular: () => networkMonitor.isCellular(),
  isSlowConnection: () => isSlowConnecting(connectionStore.getState()),
  hasActiveTurn: () =>
    Object.values(liveStore.getState().byRoom).some((line) => line !== null) ||
    Object.values(liveStore.getState().lanes).some((lanes) => Object.keys(lanes).length > 0),
  hasPendingSend: () => Object.keys(talkStore.getState().pending).length > 0,
  canNetwork: () => sessionStore.getState().status === "signedIn" && !isNoInternet(connectionStore.getState()),
  onNetworkFailure: (err) => {
    const kind = failureKindOf(err);
    connectionStore
      .getState()
      .noteFailure(
        err instanceof ApiError && !err.unreachable ? err.message : kind === "timeout" ? "Connection timed out" : "Can't reach OpenSecond",
        undefined,
        { failureKind: kind },
      );
  },
  isForeground: () => AppState.currentState === "active",
  isRoomLiveFollowing: (roomId) => liveStore.getState().following[roomId] === true,
  randomBytes: (size) => Crypto.getRandomBytes(size),
});

const extraLiteUrl =
  typeof Constants.expoConfig?.extra?.opensecondLiteUrl === "string" ? Constants.expoConfig.extra.opensecondLiteUrl : undefined;
const configuredLiteUrl = resolveLiteUrl({
  publicUrl: process.env.EXPO_PUBLIC_OPENSECOND_LITE_URL,
  liteUrl: process.env.OPENSECOND_LITE_URL,
  extraUrl: extraLiteUrl,
});

const DIRECTORY_CHECK_COOLDOWN_MS = 15_000;
let lastDirectoryCheckAt = 0;
let directoryCheckInFlight: Promise<void> | null = null;

function checkDirectoryHomeStatus(): Promise<void> {
  if (directoryCheckInFlight) return directoryCheckInFlight;
  const machineId = sessionStore.getState().machineId;
  if (!machineId) return Promise.resolve();
  const nowMs = Date.now();
  if (lastDirectoryCheckAt > 0 && nowMs - lastDirectoryCheckAt < DIRECTORY_CHECK_COOLDOWN_MS) {
    return Promise.resolve();
  }
  const dir = accountDirectory(getDirectoryBearerToken);
  if (!dir) return Promise.resolve();
  lastDirectoryCheckAt = nowMs;
  const task = dir
    .machines()
    .then((machines) => {
      if (sessionStore.getState().machineId !== machineId) return;
      if (connectionStore.getState().failingSince === null) return;
      const found = machines.find((m) => m.id === machineId);
      if (!found) return;
      connectionStore.getState().setHomeOfflineConfirmed(!found.connected);
    })
    .catch(() => {
      // Never confirm Home offline on directory error or timeout.
    })
    .finally(() => {
      directoryCheckInFlight = null;
    });
  directoryCheckInFlight = task;
  return task;
}

const internetProbeController = createInternetProbeController({
  getTargets: () =>
    buildReachabilityProbeTargets({
      relayUrls: relayStore
        .getState()
        .routes.filter(isRelayRoute)
        .map((r) => r.url),
      directoryUrl: accountConfig?.directoryUrl,
      liteUrl: configuredLiteUrl,
    }),
  fetchImpl: (url, init) => nativeFetch(url, init ?? {}),
  onStart: () => connectionStore.getState().setProbingInternet(true),
  onResult: (reachable) => {
    connectionStore.getState().setInternetProbe(reachable ? "online" : "offline");
    if (reachable && connectionStore.getState().failingSince !== null && !connectionStore.getState().homeOfflineConfirmed) {
      inBackground(checkDirectoryHomeStatus(), "services: directory home status");
    }
  },
});

/** Probes relay/cloud endpoints to confirm whether the device has internet access. */
export function probeInternetConnectivity(force = false): Promise<boolean> {
  if (!connectionStore.getState().osOnline && !force) return Promise.resolve(false);
  return internetProbeController.probe({ force });
}

export const networkMonitor = createNetworkMonitor({
  source: createExpoNetworkMonitorSource(),
  onLinkKindChanged: (kind) => {
    mobileTransport.setNetworkKind(kind);
  },
  onConnectivityChanged: (online) => {
    lastDirectoryCheckAt = 0;
    internetProbeController.reset();
    connectionStore.getState().setOsOnline(online);
  },
  onNetworkChanged: (next, prev) => {
    const nextOnline = isNetworkSnapshotOnline(next);
    const prevOnline = prev ? isNetworkSnapshotOnline(prev) : true;
    lastDirectoryCheckAt = 0;
    internetProbeController.reset();
    connectionStore.getState().setOsOnline(nextOnline);
    if (nextOnline) {
      inBackground(mobileTransport.networkChanged(next.kind), "services: network transport reset");
      roomSyncStore.getState().bumpReconnectAll();
      syncEngine.onNetworkChanged();
      if (!prevOnline && sessionStore.getState().status === "signedIn") {
        inBackground(queryClient.invalidateQueries({ queryKey: queryKeys.allStates }), "services: refetch after network restored");
        sendWaitingNotes();
        flushWaitingCaptures();
      }
    } else {
      syncEngine.stopHomeStream();
      syncEngine.onConnectivityChanged();
    }
  },
});

// Preload metadata cache and relay routes in parallel with Keychain hydration; SQLite mirror hydrates synchronously.
metadataCache.preload();
inBackground(relayStore.load(), "services: preload relayStore");

/** The canonical SQLite tenant partition key (`server_id`) for the active server, or null when signed out. */
export function activeServerId(session = sessionStore.getState(), using = fallbackStore.getState().using): string | null {
  if (using === "fallback") {
    return session.fallback?.signedIn
      ? deriveServerId({
          machineId: session.fallback.machineId,
          serverUrl: session.fallback.url,
          slot: "fallback",
        })
      : null;
  }
  if (session.status !== "signedIn") return null;
  return deriveServerId({
    machineId: session.machineId,
    serverUrl: session.serverUrl,
    slot: "server",
  });
}

/** The server in use and this phone's sign-in on it: whose a kept state is. Null when signed in nowhere. */
export function serverKey({ status, serverUrl, device, fallback } = sessionStore.getState()): string | null {
  if (fallbackStore.getState().using === "fallback") return fallback?.signedIn ? `fallback ${fallback.url}` : null;
  return status === "signedIn" && serverUrl !== null ? `server ${serverUrl} ${device ?? ""}` : null;
}

metadataCache.attach(queryClient, () => serverKey());

/**
 * Hydrates the SQLite mirror synchronously on launch (15-30 ms cold paint), migrates any legacy
 * Phase 1A AsyncStorage drafts / 4 MB JSON snapshot once in background, and starts the Sync Engine.
 */
async function restoreState(): Promise<void> {
  const sid = activeServerId();
  const key = serverKey();
  const room = prefsStore.getState().room;
  if (sid !== null) {
    syncEngine.hydrateSync(sid, room);
    await syncEngine.drainPushPreHydration(sid, room).catch(() => undefined);
  }
  stateSnapshot.ready.setState({ ready: true });
  endColdBootSpan({ signedIn: sid !== null, hydrated: sid !== null && syncEngine.mirrorStore.getState().hydrated });

  if (sid !== null) {
    inBackground(
      draftStore.migrateLegacyAsyncStorage(() => sid),
      "services: migrate legacy drafts",
    );
    inBackground(syncEngine.migrateLegacySnapshotIfPresent(sid, room), "services: migrate legacy snapshot");
    syncEngine.start(sid, room);
  }

  await metadataCache.hydrate(key, queryClient);
}

/** Marks cached state stale, optionally reconnects SSE and reveals the newest message, then forces an active refetch. */
export function forceRefreshRoom(room?: number, options: RefreshRoomOptions = {}): void {
  stateSnapshot.markStale(room);
  if (options.revealNewest && room !== undefined) {
    roomSyncStore.getState().bumpRevealNewest(room);
  }
  if (options.reconnectLive) {
    if (room !== undefined) roomSyncStore.getState().bumpRoomReconnect(room);
    else roomSyncStore.getState().bumpReconnectAll();
  }
  inBackground(
    queryClient.invalidateQueries({ queryKey: room !== undefined ? queryKeys.state(room) : queryKeys.allStates }),
    "services: forceRefreshRoom",
  );
}

/** What was fetched from one server says nothing about the other's: dropped, and fetched again from the one in use. */
function serverChanged(): void {
  api.state.reset();
  serverImageLoader.clearMemoryCache();
  inBackground(stateSnapshot.clear(), "services: clear state snapshot");
  inBackground(metadataCache.clear(), "services: clear metadata cache");
  chatStore.setState({ chats: {}, complete: {} });
  liveStore.setState({
    byRoom: {},
    following: {},
    doingSeq: {},
    thinkingHeading: {},
    handedOffId: {},
    lastEndedTurn: {},
    typingStateByRoom: {},
  });
  roomNotificationsStore.getState().reset();
  roomSyncStore.getState().reset();
  needsUiStore.getState().reset();
  inBackground(queryClient.resetQueries(), "services: resetQueries");
  const sid = activeServerId();
  if (sid !== null) {
    syncEngine.start(sid, prefsStore.getState().room);
  }
  syncQueueStore.getState().refresh();
}

export const fallbackStore = createFallbackStore({
  session: sessionStore,
  health: createHealthCheck(nativeFetch),
  canCheck: () => !isNoInternet(connectionStore.getState()) && !isSlowConnecting(connectionStore.getState()),
  onSwitch: () => {
    serverChanged();
    liveActivities.reset();
  },
});
// Another server, or another sign-in on the same one: atomically wipe the departed server's SQLite mirror and media dir.
sessionStore.subscribe((now, before) => {
  if (before.status === "signedIn" && serverKey(now) !== serverKey(before)) {
    const oldSid = activeServerId(before, fallbackStore.getState().using);
    if (oldSid !== null) {
      inBackground(syncEngine.wipeServer(oldSid), "services: wipe departed server mirror");
    }
    serverImageLoader.clearMemoryCache();
    inBackground(stateSnapshot.clear(), "services: clear state snapshot");
    inBackground(metadataCache.clear(), "services: clear metadata cache");
  }
});
const stopWaiting = sessionStore.subscribe((now) => {
  if (now.status === "starting") return;
  stopWaiting();
  inBackground(restoreState(), "services: restore state");
});
export const pushStore = createPushStore({
  platform: expoPush,
  register: (address) => api.devices.registerPush(address),
  session: sessionStore,
});
// Which live activities were shown, and whether the server takes their tokens: this phone's own, not a secret.
const liveActivityKey = "opensecond.liveActivities";
export const liveActivities = createLiveActivitySync({
  platform: activityKit,
  register: (registration) => api.devices.registerLiveActivity(registration),
  remove: (key) => api.devices.removeLiveActivity(key),
  session: sessionStore,
  active: () => AppState.currentState === "active",
  keep: {
    async load() {
      const text = await AsyncStorage.getItem(liveActivityKey);
      return text ? (JSON.parse(text) as LiveActivityKept) : null;
    },
    save: (kept) => AsyncStorage.setItem(liveActivityKey, JSON.stringify(kept)),
  },
});
// Every state read from the server in use, whichever screen asked for it, brings the activities in line.
if (Platform.OS === "ios") {
  queryClient.getQueryCache().subscribe((event) => {
    if (event.type !== "updated" || event.action.type !== "success" || event.query.queryKey[0] !== queryKeys.allStates[0]) return;
    const state = event.query.state.data as OpenSecondState | undefined;
    if (state) inBackground(liveActivities.sync(state), "services: live activities");
  });
}
// Whether Share Health is on, and when days last went up: this phone's own, not a secret.
const healthKey = "opensecond.health";
export const healthStore = createHealthStore({
  platform: appleHealth,
  send: (upload) => api.healthData.send(upload),
  session: sessionStore,
  keep: {
    async load() {
      const text = await AsyncStorage.getItem(healthKey);
      return text ? (JSON.parse(text) as HealthKept) : null;
    },
    save: (kept) => AsyncStorage.setItem(healthKey, JSON.stringify(kept)),
  },
});
export const talkStore = createTalkStore({
  api,
  chat: (room) => chatStore.getState().chats[room] ?? [],
  isDeviceOffline: () => isNoInternet(connectionStore.getState()),
  onSent: (room) => {
    // When the room's live stream is connected, SSE delivers the committed message without an extra /api/state refetch.
    if (!liveStore.getState().following[room]) {
      inBackground(queryClient.invalidateQueries({ queryKey: queryKeys.state(room) }), "services: invalidateQueries");
    }
  },
});
export const actionsStore = createActionsStore(api, {
  onApplied: () => inBackground(queryClient.invalidateQueries({ queryKey: queryKeys.allStates }), "services: invalidateQueries"),
  onUndo: (task) => needsUiStore.getState().unrecordResolvedByTask(task),
  queryClient,
  chat: chatStore,
  roomNotifications: roomNotificationsStore,
});

// Dedicated passive SQLite outbox processor for mobile local-queue mutations (`create_note`, `create_task`, `diary_save`).
const mobileMutationOutbox = createOutboxProcessor({
  mirror: mirrorDb,
  canSend: () => false,
  execute: () => Promise.resolve(),
  randomBytes: (size) => Crypto.getRandomBytes(size),
});
const localMutationPartition = () => mobileQueueServerId(activeServerId());
const diaryOutboxPartitionByUid = new Map<string, string>();
const diaryOutboxClientId = (uid: string) => `diary:${uid}`;

// The diary and the quick note: kept on this phone with what the server hasn't taken yet (src/features/diary/store.ts).
export const diaryStore = createDiaryStore({
  notes: api.notes,
  storage: AsyncStorage,
  newId: Crypto.randomUUID,
  onOutboxUpsert: (note) => {
    try {
      const partition = localMutationPartition();
      const prevPartition = diaryOutboxPartitionByUid.get(note.uid);
      const clientId = diaryOutboxClientId(note.uid);
      if (prevPartition && prevPartition !== partition) {
        mobileMutationOutbox.removeMutation(prevPartition, clientId);
      }
      if (partition !== LOCAL_UNPAIRED_SERVER_ID) {
        mobileMutationOutbox.removeMutation(LOCAL_UNPAIRED_SERVER_ID, clientId);
      }
      const payload: DiarySaveMutationPayload = {
        uid: note.uid,
        text: note.text,
        updatedAt: note.updated || note.at,
      };
      mobileMutationOutbox.enqueueMutation(partition, "diary_save", payload, {
        clientId,
        targetId: note.uid,
      });
      diaryOutboxPartitionByUid.set(note.uid, partition);
    } catch (cause) {
      logError("services: diary outbox upsert", cause);
    }
  },
  onOutboxRemove: (uid) => {
    try {
      const clientId = diaryOutboxClientId(uid);
      const partitions = new Set<string>([localMutationPartition(), LOCAL_UNPAIRED_SERVER_ID]);
      const tracked = diaryOutboxPartitionByUid.get(uid);
      if (tracked) partitions.add(tracked);
      for (const partition of partitions) {
        mobileMutationOutbox.removeMutation(partition, clientId);
      }
      diaryOutboxPartitionByUid.delete(uid);
    } catch (cause) {
      logError("services: diary outbox remove", cause);
    }
  },
});

const liteClient = createLiteClient({
  url: configuredLiteUrl,
  fetch: nativeFetch,
  getToken: getAccountBearerToken,
});
export const liteStore = createLiteStore({
  client: liteClient,
  storage: AsyncStorage,
  newId: Crypto.randomUUID,
});

const canFlushQueue = () => sessionStore.getState().status === "signedIn" && connectionDiagnosis(connectionStore.getState()) === "online";
export const syncQueueStore = createSyncQueueStore({
  storage: AsyncStorage,
  newId: Crypto.randomUUID,
  canFlush: canFlushQueue,
  sendTask: (title) => api.settings.apply({ taskCreate: title }),
  sendNote: (note) => api.notes.save(note),
  durableOutbox: {
    mirror: mirrorDb,
    outbox: mobileMutationOutbox,
    getServerId: localMutationPartition,
    unpairedServerId: LOCAL_UNPAIRED_SERVER_ID,
  },
  onSynced: (kind) => {
    if (kind === "task") {
      inBackground(queryClient.invalidateQueries({ queryKey: queryKeys.allStates }), "services: syncQueue task");
    } else {
      diaryStore.getState().kick();
      inBackground(queryClient.invalidateQueries({ queryKey: queryKeys.notes }), "services: syncQueue note");
    }
  },
});

// Notes and queued captures written offline go once Home answers again, and at launch once read from storage.
const sendWaitingNotes = () => {
  if (hasUnsent(diaryStore.getState().book) && sessionStore.getState().status === "signedIn") diaryStore.getState().kick();
};
const flushWaitingCaptures = () => {
  syncQueueStore.getState().refresh();
  if (canFlushQueue() && syncQueueStore.getState().items.some((item) => item.status === "pending")) {
    inBackground(syncQueueStore.getState().flush(), "services: flush syncQueue");
  }
};
diaryStore.persist.onFinishHydration(sendWaitingNotes);
syncQueueStore.persist.onFinishHydration(flushWaitingCaptures);
connectionStore.subscribe((now, before) => {
  if (now.lastFailure !== before.lastFailure && now.failingSince !== null && now.osOnline && !now.serverIsLoopback) {
    inBackground(probeInternetConnectivity(), "services: internet probe");
  }
  const nowDiagnosis = connectionDiagnosis(now);
  const beforeDiagnosis = connectionDiagnosis(before);
  if (nowDiagnosis !== beforeDiagnosis) {
    syncEngine.onConnectivityChanged();
  }
  const recoveredOnline =
    (beforeDiagnosis !== "online" && nowDiagnosis === "online") || (before.failingSince !== null && now.failingSince === null);
  if (recoveredOnline && sessionStore.getState().status === "signedIn") {
    sendWaitingNotes();
    flushWaitingCaptures();
    syncEngine.onNetworkChanged();
  }
});
sessionStore.subscribe((now, before) => {
  connectionStore.getState().setServerIsLoopback(isLoopbackUrl(now.serverUrl));
  if (before.status !== "signedIn" && now.status === "signedIn") {
    liteStore.getState().exitLiteMode();
    if (before.pin?.name) {
      prefsStore.getState().setHomeDeviceName(before.pin.name);
    } else if (prefsStore.getState().homeDeviceName === null && now.serverUrl) {
      const host = resolveHomeDeviceName(undefined, { serverHost: now.serverUrl });
      if (host !== "Home") prefsStore.getState().setHomeDeviceName(host);
    }
    const sid = activeServerId(now, fallbackStore.getState().using);
    if (sid !== null && before.status === "signedOut") {
      syncEngine.start(sid, prefsStore.getState().room);
    }
    sendWaitingNotes();
    flushWaitingCaptures();
  }
});
AppState.addEventListener("change", (state) => {
  if (state === "background") {
    inBackground(stateSnapshot.flush(), "services: write state snapshot");
    inBackground(draftStore.flush(), "services: flush drafts");
    inBackground(metadataCache.flush(), "services: flush metadata cache");
    syncEngine.setForeground(false);
  }
  if (state !== "active") return;
  syncEngine.setForeground(true);
  sendWaitingNotes();
  flushWaitingCaptures();
});

// What the server held for a session that left belongs to nobody now.
sessionStore.subscribe((now, before) => {
  if (before.status === "signedIn" && now.status === "signedOut") {
    const oldSid = activeServerId(before, fallbackStore.getState().using);
    liveStore.setState({
      byRoom: {},
      following: {},
      doingSeq: {},
      thinkingHeading: {},
      handedOffId: {},
      lastEndedTurn: {},
      typingStateByRoom: {},
    });
    roomNotificationsStore.getState().reset();
    roomSyncStore.getState().reset();
    needsUiStore.getState().reset();
    chatStore.setState({ chats: {}, complete: {} });
    draftStore.getState().clearServerDrafts(oldSid ?? serverKey(before));
    serverImageLoader.clearMemoryCache();
    inBackground(metadataCache.clear(), "services: clear metadata cache");
    if (oldSid !== null) {
      inBackground(syncEngine.wipeServer(oldSid), "services: wipe server mirror on signOut");
    }
    queryClient.clear();
    diaryStore.getState().forgetServer();
    syncQueueStore.getState().refresh();
  }
});

/** The account directory's client, calling with the account's token; null in a build without the account. */
export function accountDirectory(token: () => Promise<string | null>): Directory | null {
  return accountConfig === null ? null : createDirectory({ baseUrl: accountConfig.directoryUrl, fetch: nativeFetch, token });
}
