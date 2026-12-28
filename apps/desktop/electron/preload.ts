import { contextBridge, ipcRenderer, type IpcRendererEvent } from "electron";
import {
  IPC_CHANNELS,
  type AccountAuthState,
  type ClaudeProbeOptions,
  type OpenSecondBridge,
  type LockSnapshot,
  type MenuAction,
  type UpdaterStatus,
} from "../src/shared/ipc.ts";

const on = <T>(channel: string, listener: (value: T) => void): (() => void) => {
  const handler = (_e: IpcRendererEvent, value: T) => listener(value);
  ipcRenderer.on(channel, handler);
  return () => ipcRenderer.removeListener(channel, handler);
};

const bridge: OpenSecondBridge = {
  platform: {
    getInfo: () => ipcRenderer.invoke(IPC_CHANNELS.PLATFORM_INFO),
  },
  window: {
    minimize: () => ipcRenderer.invoke(IPC_CHANNELS.WINDOW_MINIMIZE),
    toggleMaximize: () => ipcRenderer.invoke(IPC_CHANNELS.WINDOW_TOGGLE_MAXIMIZE),
    close: () => ipcRenderer.invoke(IPC_CHANNELS.WINDOW_CLOSE),
    syncTheme: (scheme, backgroundHex) => ipcRenderer.invoke(IPC_CHANNELS.WINDOW_SYNC_THEME, scheme, backgroundHex),
    onMaximizedChange: (listener) => on<boolean>(IPC_CHANNELS.WINDOW_ON_MAXIMIZED, listener),
    setCloseToTray: (enabled) => ipcRenderer.invoke(IPC_CHANNELS.WINDOW_SET_CLOSE_TO_TRAY, enabled),
    setTitleBarHeight: (height) => ipcRenderer.invoke(IPC_CHANNELS.WINDOW_SET_TITLE_BAR_HEIGHT, height),
    onCloseToTray: (listener) => on<void>(IPC_CHANNELS.WINDOW_ON_CLOSE_TO_TRAY, () => listener()),
  },
  credentials: {
    getSession: (serverUrl) => ipcRenderer.invoke(IPC_CHANNELS.CREDENTIALS_GET, serverUrl),
    setSession: (session) => ipcRenderer.invoke(IPC_CHANNELS.CREDENTIALS_SET, session),
    clearSession: (serverUrl) => ipcRenderer.invoke(IPC_CHANNELS.CREDENTIALS_CLEAR, serverUrl),
    listServers: () => ipcRenderer.invoke(IPC_CHANNELS.CREDENTIALS_LIST_SERVERS),
    getLastServer: () => ipcRenderer.invoke(IPC_CHANNELS.CREDENTIALS_GET_LAST_SERVER),
    setLastServer: (serverUrl) => ipcRenderer.invoke(IPC_CHANNELS.CREDENTIALS_SET_LAST_SERVER, serverUrl),
  },
  homes: {
    pair: (request) => ipcRenderer.invoke(IPC_CHANNELS.HOMES_PAIR, request),
    pairWithAccount: (homeMachineId) => ipcRenderer.invoke(IPC_CHANNELS.HOMES_PAIR_ACCOUNT, homeMachineId),
  },
  hut: {
    status: () => ipcRenderer.invoke(IPC_CHANNELS.HUT_STATUS),
    start: () => ipcRenderer.invoke(IPC_CHANNELS.HUT_START),
    pairCode: () => ipcRenderer.invoke(IPC_CHANNELS.HUT_PAIR_CODE),
    stop: () => ipcRenderer.invoke(IPC_CHANNELS.HUT_STOP),
    readLogs: (maxLines) => ipcRenderer.invoke(IPC_CHANNELS.HUT_READ_LOGS, maxLines),
    setKeepLit: (keep) => ipcRenderer.invoke(IPC_CHANNELS.HUT_SET_KEEP_LIT, keep),
  },
  files: {
    pick: (options) => ipcRenderer.invoke(IPC_CHANNELS.FILES_PICK, options),
    readPicked: (filePath) => ipcRenderer.invoke(IPC_CHANNELS.FILES_READ_PICKED, filePath),
    saveFile: (request) => ipcRenderer.invoke(IPC_CHANNELS.FILES_SAVE, request),
    exportHtmlToPdf: (request) => ipcRenderer.invoke(IPC_CHANNELS.FILES_EXPORT_HTML_TO_PDF, request),
    registerHtmlPreview: (html) => ipcRenderer.invoke(IPC_CHANNELS.FILES_REGISTER_HTML_PREVIEW, html),
    releaseHtmlPreview: (token) => ipcRenderer.invoke(IPC_CHANNELS.FILES_RELEASE_HTML_PREVIEW, token),
    revealPath: (targetPath) => ipcRenderer.invoke(IPC_CHANNELS.FILES_REVEAL, targetPath),
    decodeHeic: (bytes) => ipcRenderer.invoke(IPC_CHANNELS.FILES_DECODE_HEIC, bytes),
  },
  shell: {
    openExternal: (url) => ipcRenderer.invoke(IPC_CHANNELS.SHELL_OPEN_EXTERNAL, url),
    notify: (payload) => ipcRenderer.invoke(IPC_CHANNELS.SHELL_NOTIFY, payload),
    setBadge: (count) => ipcRenderer.invoke(IPC_CHANNELS.SHELL_SET_BADGE, count),
    requestMicrophone: () => ipcRenderer.invoke(IPC_CHANNELS.SHELL_REQUEST_MICROPHONE),
  },
  updater: {
    getStatus: () => ipcRenderer.invoke(IPC_CHANNELS.UPDATER_STATUS),
    checkNow: () => ipcRenderer.invoke(IPC_CHANNELS.UPDATER_CHECK),
    setChannel: (channel) => ipcRenderer.invoke(IPC_CHANNELS.UPDATER_SET_CHANNEL, channel),
    download: () => ipcRenderer.invoke(IPC_CHANNELS.UPDATER_DOWNLOAD),
    install: () => ipcRenderer.invoke(IPC_CHANNELS.UPDATER_INSTALL),
    onStatus: (listener) => on<UpdaterStatus>(IPC_CHANNELS.UPDATER_ON_STATUS, listener),
  },
  deepLink: {
    getPending: () => ipcRenderer.invoke(IPC_CHANNELS.DEEPLINK_GET_PENDING),
    onOpen: (listener) => on<string>(IPC_CHANNELS.DEEPLINK_ON_OPEN, listener),
  },
  menu: {
    onAction: (listener) => on<MenuAction>(IPC_CHANNELS.MENU_ON_ACTION, listener),
    syncState: (state) => ipcRenderer.invoke(IPC_CHANNELS.MENU_SYNC_STATE, state),
  },
  lock: {
    getStatus: () => ipcRenderer.invoke(IPC_CHANNELS.LOCK_STATUS),
    updatePrefs: (patch) => ipcRenderer.invoke(IPC_CHANNELS.LOCK_UPDATE_PREFS, patch),
    lockNow: () => ipcRenderer.invoke(IPC_CHANNELS.LOCK_NOW),
    unlock: () => ipcRenderer.invoke(IPC_CHANNELS.LOCK_UNLOCK),
    onChange: (listener) => on<LockSnapshot>(IPC_CHANNELS.LOCK_ON_CHANGE, listener),
  },
  account: {
    getStatus: () => ipcRenderer.invoke(IPC_CHANNELS.ACCOUNT_STATUS),
    startDeviceGrant: (config) => ipcRenderer.invoke(IPC_CHANNELS.ACCOUNT_START_DEVICE, config),
    startPkce: (config, provider) => ipcRenderer.invoke(IPC_CHANNELS.ACCOUNT_START_PKCE, config, provider),
    cancelSignIn: () => ipcRenderer.invoke(IPC_CHANNELS.ACCOUNT_CANCEL_SIGNIN),
    switchAccount: (key) => ipcRenderer.invoke(IPC_CHANNELS.ACCOUNT_SWITCH, key),
    signOut: (key) => ipcRenderer.invoke(IPC_CHANNELS.ACCOUNT_SIGN_OUT, key),
    deleteAccount: (key) => ipcRenderer.invoke(IPC_CHANNELS.ACCOUNT_DELETE, key),
    listMachines: () => ipcRenderer.invoke(IPC_CHANNELS.ACCOUNT_LIST_MACHINES),
    linkMachine: (signedLink) => ipcRenderer.invoke(IPC_CHANNELS.ACCOUNT_LINK_MACHINE, signedLink),
    unlinkMachine: (machineId) => ipcRenderer.invoke(IPC_CHANNELS.ACCOUNT_UNLINK_MACHINE, machineId),
    joinHome: (homeMachineId) => ipcRenderer.invoke(IPC_CHANNELS.ACCOUNT_JOIN_HOME, homeMachineId),
    getAccessToken: () => ipcRenderer.invoke(IPC_CHANNELS.ACCOUNT_ACCESS_TOKEN),
    onChange: (listener) => on<AccountAuthState>(IPC_CHANNELS.ACCOUNT_ON_CHANGE, listener),
  },
  cache: {
    readWorkspace: (serverUrl) => ipcRenderer.invoke(IPC_CHANNELS.CACHE_READ_WORKSPACE, serverUrl),
    writeWorkspace: (snapshot) => ipcRenderer.invoke(IPC_CHANNELS.CACHE_WRITE_WORKSPACE, snapshot),
    readRoom: (serverUrl, roomId) => ipcRenderer.invoke(IPC_CHANNELS.CACHE_READ_ROOM, serverUrl, roomId),
    writeRoom: (snapshot) => ipcRenderer.invoke(IPC_CHANNELS.CACHE_WRITE_ROOM, snapshot),
    clearServer: (serverUrl) => ipcRenderer.invoke(IPC_CHANNELS.CACHE_CLEAR_SERVER, serverUrl),
    clearAll: () => ipcRenderer.invoke(IPC_CHANNELS.CACHE_CLEAR_ALL),
  },
  mirror: {
    hydrateColdState: (serverUrl, activeRoomId, messageLimit) =>
      ipcRenderer.invoke(IPC_CHANNELS.MIRROR_HYDRATE_COLD_STATE, { serverUrl, activeRoomId, messageLimit }),
    hydrateTopRooms: (serverUrl, activeRoomId, options) =>
      ipcRenderer.invoke(IPC_CHANNELS.MIRROR_HYDRATE_TOP_ROOMS, { serverUrl, activeRoomId, ...options }),
    listRoomMessages: (serverUrl, roomId, limit) =>
      ipcRenderer.invoke(IPC_CHANNELS.MIRROR_LIST_ROOM_MESSAGES, { serverUrl, roomId, limit }),
    getRoom: (serverUrl, roomId) => ipcRenderer.invoke(IPC_CHANNELS.MIRROR_GET_ROOM, { serverUrl, roomId }),
    applySyncEnvelope: (serverUrl, envelope, etag, options) =>
      ipcRenderer.invoke(IPC_CHANNELS.MIRROR_APPLY_SYNC_ENVELOPE, { serverUrl, envelope, etag, options }),
    ingestLegacyState: (serverUrl, roomId, state, etag) =>
      ipcRenderer.invoke(IPC_CHANNELS.MIRROR_INGEST_LEGACY_STATE, { serverUrl, roomId, state, etag }),
    upsertRoomMessages: (serverUrl, roomId, messages, options) =>
      ipcRenderer.invoke(IPC_CHANNELS.MIRROR_UPSERT_ROOM_MESSAGES, { serverUrl, roomId, messages, ...options }),
    searchMessages: (serverUrl, query, roomIds) => ipcRenderer.invoke(IPC_CHANNELS.MIRROR_SEARCH_MESSAGES, { serverUrl, query, roomIds }),
    enqueueOutbox: (req) => ipcRenderer.invoke(IPC_CHANNELS.MIRROR_OUTBOX_ENQUEUE, req),
    listOutbox: (serverUrl, statuses) => ipcRenderer.invoke(IPC_CHANNELS.MIRROR_OUTBOX_LIST, { serverUrl, statuses }),
    markOutboxRetry: (req) => ipcRenderer.invoke(IPC_CHANNELS.MIRROR_OUTBOX_MARK_RETRY, req),
    removeOutbox: (serverUrl, clientId) => ipcRenderer.invoke(IPC_CHANNELS.MIRROR_OUTBOX_REMOVE, { serverUrl, clientId }),
    clearServer: (serverUrl) => ipcRenderer.invoke(IPC_CHANNELS.MIRROR_CLEAR_SERVER, serverUrl),
    clearAll: () => ipcRenderer.invoke(IPC_CHANNELS.MIRROR_CLEAR_ALL),
  },
  mediaCache: {
    get: (serverUrl, urlPath) => ipcRenderer.invoke(IPC_CHANNELS.MEDIA_CACHE_GET, { serverUrl, urlPath }),
    put: (serverUrl, urlPath, bytes, mimeType) => ipcRenderer.invoke(IPC_CHANNELS.MEDIA_CACHE_PUT, { serverUrl, urlPath, bytes, mimeType }),
    clearServer: (serverUrl) => ipcRenderer.invoke(IPC_CHANNELS.MEDIA_CACHE_CLEAR_SERVER, serverUrl),
    clearAll: () => ipcRenderer.invoke(IPC_CHANNELS.MEDIA_CACHE_CLEAR_ALL),
  },
  claude: {
    getStatus: (options?: ClaudeProbeOptions) => ipcRenderer.invoke(IPC_CHANNELS.CLAUDE_STATUS, options),
    signIn: (options?: ClaudeProbeOptions) => ipcRenderer.invoke(IPC_CHANNELS.CLAUDE_SIGN_IN, options),
    install: () => ipcRenderer.invoke(IPC_CHANNELS.CLAUDE_INSTALL),
  },
};

contextBridge.exposeInMainWorld("opensecond", bridge);
