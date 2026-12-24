import AsyncStorage from "@react-native-async-storage/async-storage";
import Constants from "expo-constants";
import * as Crypto from "expo-crypto";
import * as Device from "expo-device";
import { File, Directory as FsDirectory, Paths, UploadType } from "expo-file-system";
import { fetch } from "expo/fetch";
import * as SecureStore from "expo-secure-store";
import { AppState, Platform } from "react-native";
import { getAccountBearerToken, getDirectoryBearerToken } from "@/account/accountStatus";
import { createLiteTokenForwarder } from "@/account/liteToken";
import {
  AuthSession,
  createApi,
  createHealthCheck,
  createReach,
  createServerAddress,
  createServerHttp,
  slotPrefix,
  type Fetch,
  type OpenSecondState,
  type SecureStorage,
  type UploadFile,
} from "@/api";
import { createDirectory, preferredRelayUrl, type Directory } from "@/account/directory";
import { accountConfig } from "@/config/account";
import { resolveLiteUrl } from "@/config/lite";
import { hasUnsent } from "@/features/diary/book";
import { createDiaryStore } from "@/features/diary/store";
import { resolveHomeDeviceName } from "@/features/machines/huts";
import { createNeedsUiStore } from "@/features/needsYou/store";
import { appleHealth } from "@/health/native";
import { createHealthStore, type HealthKept } from "@/health/sharing";
import { createLiteClient } from "@/lite/client";
import { inBackground, logError } from "@/log";
import { expoPush } from "@/push/native";
import { createPushStore } from "@/push/registration";
import { createDeviceKeyStore } from "@/connect/deviceKey";
import { createMobileTransport } from "@/connect/mobileTransport";
import { createRelayStore } from "@/connect/relayStore";
import { createServerImageLoader } from "@/features/files/serverImageLoader";
import { createActionsStore } from "@/state/actions";
import { createChatStore } from "@/state/chat";
import { createConnectionStore, offlineReason } from "@/state/connection";
import { createDraftStore } from "@/state/drafts";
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
import { createSyncQueueStore } from "@/state/syncQueue";
import { createTalkStore } from "@/state/talk";
import { createThemeStore } from "@/state/theme";

// The app's one set of services, built from the native pieces. Tests build their own from the same factories.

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
const deviceKeyStore = createDeviceKeyStore(storage, (size) => Crypto.getRandomBytes(size));
const relayStore = createRelayStore(storage, slotPrefix.server);
export const mobileTransport = createMobileTransport({
  serverAddress,
  nativeFetch,
  nativeUploadFile: uploadFile,
  readFileBytes: (fileUri) => new File(fileUri).bytes(),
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
});
// The account's sign-in token for Ember Lite: handed to Home in memory, never kept on the phone (src/account/liteToken.ts).
export const liteTokenForwarder = createLiteTokenForwarder({
  getToken: getAccountBearerToken,
  put: (token) => api.focus.putLiteToken(token),
  log: logError,
});
export const api = createApi(http.inUse, { liteToken: () => liteTokenForwarder.peekToken() });

function imageCacheFile(key: string, contentType?: string | null): File {
  const dir = new FsDirectory(Paths.cache, "opensecond-images");
  if (!dir.exists) dir.create({ intermediates: true });
  const ext = contentType?.includes("webp")
    ? ".webp"
    : contentType?.includes("png")
      ? ".png"
      : contentType?.includes("gif")
        ? ".gif"
        : ".img";
  const safe = key.replace(/[^A-Za-z0-9]/g, "_").slice(-120);
  return new File(dir, `${safe}${ext}`);
}

export const serverImageLoader = createServerImageLoader({
  fetchResponse: (path, signal) => api.http.send(path, { timeoutMs: 30_000, signal }),
  diskCache: {
    get: async (key) => {
      for (const mime of [null, "image/webp", "image/png", "image/gif"]) {
        const candidate = imageCacheFile(key, mime);
        if (candidate.exists && candidate.size > 0) return candidate.uri;
      }
      return null;
    },
    put: async (key, bytes, contentType) => {
      const file = imageCacheFile(key, contentType);
      file.create({ overwrite: true });
      await file.write(bytes);
      return file.uri;
    },
  },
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
export const draftStore = createDraftStore(AsyncStorage);
export const themeStore = createThemeStore(api, prefsStore);
export const chatStore = createChatStore(api);
export const liveStore = createLiveStore();
export const roomNotificationsStore = createRoomNotificationsStore();
export const roomSyncStore = createRoomSyncStore();
export const needsUiStore = createNeedsUiStore();
export const metadataCache = createMetadataCache({ storage: AsyncStorage });

// The last state the server answered, to open on (src/state/stateSnapshot.ts). In the cache folder: it is only a copy, is
// kept out of the phone's backups, and is past what AsyncStorage holds in one entry on Android.
const snapshotFile = () => new File(Paths.cache, "opensecond-state.json");
export const stateSnapshot = createStateSnapshot({
  storage: {
    read: async () => {
      const file = snapshotFile();
      return file.exists ? file.text() : null;
    },
    write: async (text) => {
      const file = snapshotFile();
      file.create({ overwrite: true });
      await file.write(text);
    },
    remove: async () => {
      const file = snapshotFile();
      if (file.exists) file.delete();
    },
  },
});

// Preload snapshot, metadata cache, and relay routes in parallel with Keychain hydration so launch skips serial waits.
stateSnapshot.preload();
metadataCache.preload();
inBackground(relayStore.load(), "services: preload relayStore");

/** The server in use and this phone's sign-in on it: whose a kept state is. Null when signed in nowhere. */
export function serverKey({ status, serverUrl, device, fallback } = sessionStore.getState()): string | null {
  if (fallbackStore.getState().using === "fallback") return fallback?.signedIn ? `fallback ${fallback.url}` : null;
  return status === "signedIn" && serverUrl !== null ? `server ${serverUrl} ${device ?? ""}` : null;
}

metadataCache.attach(queryClient, () => serverKey());

/** Opens the app on the last state and metadata kept for this server; called once, as the kept sign-in is read. */
async function restoreState(): Promise<void> {
  const key = serverKey();
  const [kept] = await Promise.all([stateSnapshot.restore(key), metadataCache.hydrate(key, queryClient)]);
  if (kept === null) return;
  for (const entry of kept.roomStates) {
    api.state.keep(entry.room, entry.etag, entry.state);
  }
  if (kept.etag !== null) api.state.keep(kept.state.room, kept.etag, kept.state);
  for (const [room, chat] of kept.chats) chatStore.getState().hold(room, chat);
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
  liveStore.setState({ byRoom: {}, following: {}, doingSeq: {}, thinkingHeading: {}, handedOffId: {}, lastEndedTurn: {} });
  roomNotificationsStore.getState().reset();
  roomSyncStore.getState().reset();
  needsUiStore.getState().reset();
  inBackground(queryClient.resetQueries(), "services: resetQueries");
}

export const fallbackStore = createFallbackStore({
  session: sessionStore,
  health: createHealthCheck(nativeFetch),
  onSwitch: () => {
    serverChanged();
    liveActivities.reset();
  },
});
// Another server, or another sign-in on the same one, before the first answer: nothing of the last one is shown for it.
sessionStore.subscribe((now, before) => {
  if (before.status === "signedIn" && serverKey(now) !== serverKey(before)) {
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
});

// The diary and the quick note: kept on this phone with what the server hasn't taken yet (src/features/diary/store.ts).
export const diaryStore = createDiaryStore({ notes: api.notes, storage: AsyncStorage, newId: Crypto.randomUUID });

const extraLiteUrl =
  typeof Constants.expoConfig?.extra?.opensecondLiteUrl === "string" ? Constants.expoConfig.extra.opensecondLiteUrl : undefined;
const configuredLiteUrl = resolveLiteUrl({
  publicUrl: process.env.EXPO_PUBLIC_OPENSECOND_LITE_URL,
  liteUrl: process.env.OPENSECOND_LITE_URL,
  extraUrl: extraLiteUrl,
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

const canFlushQueue = () => sessionStore.getState().status === "signedIn" && offlineReason(connectionStore.getState()) === null;
export const syncQueueStore = createSyncQueueStore({
  storage: AsyncStorage,
  newId: Crypto.randomUUID,
  canFlush: canFlushQueue,
  sendTask: (title) => api.settings.apply({ taskCreate: title }),
  sendNote: (note) => api.notes.save(note),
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
  if (canFlushQueue() && syncQueueStore.getState().items.some((item) => item.status === "pending")) {
    inBackground(syncQueueStore.getState().flush(), "services: flush syncQueue");
  }
};
diaryStore.persist.onFinishHydration(sendWaitingNotes);
syncQueueStore.persist.onFinishHydration(flushWaitingCaptures);
connectionStore.subscribe((now, before) => {
  if (before.failingSince !== null && now.failingSince === null && sessionStore.getState().status === "signedIn") {
    sendWaitingNotes();
    flushWaitingCaptures();
  }
});
sessionStore.subscribe((now, before) => {
  if (before.status !== "signedIn" && now.status === "signedIn") {
    liteStore.getState().exitLiteMode();
    if (before.pin?.name) {
      prefsStore.getState().setHomeDeviceName(before.pin.name);
    } else if (prefsStore.getState().homeDeviceName === null && now.serverUrl) {
      const host = resolveHomeDeviceName(undefined, { serverHost: now.serverUrl });
      if (host !== "Home") prefsStore.getState().setHomeDeviceName(host);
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
  }
  if (state !== "active") return;
  sendWaitingNotes();
  flushWaitingCaptures();
});

// What the server held for a session that left belongs to nobody now.
sessionStore.subscribe((now, before) => {
  if (before.status === "signedIn" && now.status === "signedOut") {
    liveStore.setState({ byRoom: {}, following: {}, doingSeq: {}, thinkingHeading: {}, handedOffId: {}, lastEndedTurn: {} });
    roomNotificationsStore.getState().reset();
    roomSyncStore.getState().reset();
    needsUiStore.getState().reset();
    chatStore.setState({ chats: {}, complete: {} });
    draftStore.getState().clearServerDrafts(serverKey(before));
    serverImageLoader.clearMemoryCache();
    inBackground(metadataCache.clear(), "services: clear metadata cache");
    queryClient.clear();
    diaryStore.getState().forgetServer();
  }
});

/** The account directory's client, calling with the account's token; null in a build without the account. */
export function accountDirectory(token: () => Promise<string | null>): Directory | null {
  return accountConfig === null ? null : createDirectory({ baseUrl: accountConfig.directoryUrl, fetch: nativeFetch, token });
}
