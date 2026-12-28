import type { OpenSecondState } from "@opensecond/api-types";
import type {
  HydratedMirrorState,
  MirrorChatMsg,
  MirrorOutboxRecord,
  MirrorRoomRecord,
  MirrorSyncMeta,
  OutboxStatus,
} from "@opensecond/client-sync/mappers";
import type { ApplySyncEnvelopeOptions, MirrorMessageSearchHit, SyncEnvelopeInput } from "@opensecond/client-sync/mirrorDb";

export type DesktopPlatform = "darwin" | "win32" | "linux" | (string & {});

export interface PlatformInfo {
  platform: DesktopPlatform;
  arch: string;
  isElectron: boolean;
  appVersion: string;
  isMaximized: boolean;
  devToolsEnabled?: boolean;
  liteUrl?: string | null;
}

export interface HutKeepLit {
  whenClosed: boolean;
  atLogin: boolean;
}

export interface HutStatusSnapshot {
  available: boolean;
  running: boolean;
  url: string | null;
  port: number | null;
  binaryPath: string | null;
  dataDir: string;
  logPath: string;
  keep: HutKeepLit;
  error: string | null;
}

export interface HutPairResult {
  code: string;
  expiresAt?: string;
}

export interface SessionTokens {
  serverUrl: string;
  accessToken: string;
  refreshToken?: string;
  deviceId?: number;
  expires?: string;
  machineId?: string;
  deviceName?: string;
  pairedAt?: string;
}

export interface HomePairRequest {
  /** The Home's sealed relay address, `wss://<relay>/v1/sealed/<machine id>`. */
  relayUrl: string;
  /** The pairing code shown on the Home (Settings › Devices). */
  code: string;
  /** Direct addresses to try before the relay, when known. */
  directUrls?: string[];
}

/**
 * Pairing with a Home of the account, with no code: the session, or why not. `wantsCode` says the Home didn't take the
 * account for this computer (an older Home, or one not linked) and its pairing code is the way in.
 */
export type HomeAccountPairResult =
  { ok: true; session: SessionTokens } | { ok: false; wantsCode: boolean; status: number | null; message: string };

export interface PickedFile {
  path: string;
  name: string;
  size: number;
}

export interface PickedFileContent {
  name: string;
  mimeType: string;
  bytes: Uint8Array;
}

export interface NotificationIconBadgePayload {
  kind: "badge";
  glyph: string;
  color: string;
}

export interface NotificationIconImagePayload {
  kind: "image";
  path: string;
}

export interface NotificationIconGeometryPayload {
  kind: "geometry";
  shape: string;
  color?: string | null;
}

export type NotificationIconPayload = NotificationIconBadgePayload | NotificationIconImagePayload | NotificationIconGeometryPayload;

export interface NotificationPayload {
  title: string;
  body?: string;
  deepLink?: string;
  silent?: boolean;
  urgency?: "low" | "normal" | "critical";
  sound?: string;
  icon?: NotificationIconPayload | null;
  iconDataUrl?: string | null;
}

export interface UpdaterStatus {
  channel: "alpha" | "beta" | "stable";
  currentVersion: string;
  currentBuild: number;
  availableVersion: string | null;
  availableBuild?: number | null;
  notes?: string | null;
  downloadedPath?: string | null;
  downloading?: boolean;
  downloadProgress?: number | null;
  staged?: boolean;
  checking: boolean;
  supported: boolean;
  unsupportedReason?: string | null;
  lastChecked?: string | null;
  error: string | null;
}

export interface SaveFileFilter {
  name: string;
  extensions: string[];
}

export interface SaveFileRequest {
  name: string;
  dataUrl?: string;
  text?: string;
  mimeType?: string;
  mode?: "downloads" | "dialog";
  filters?: SaveFileFilter[];
}

export interface SaveFileResult {
  saved: boolean;
  path?: string | null;
}

export interface ExportHtmlToPdfRequest {
  html: string;
  defaultName: string;
}

export interface ExportHtmlToPdfResult {
  saved: boolean;
  path?: string;
  canceled?: boolean;
  error?: string;
}

export interface HtmlPreviewRegistration {
  url: string;
  token: string;
}

export interface LockPrefs {
  enabled: boolean;
  lockOnHide: boolean;
  idleTimeoutMs: number;
}

export interface LockSnapshot extends LockPrefs {
  locked: boolean;
  hidden: boolean;
  covered: boolean;
  couldntAsk: boolean;
  unlocking: boolean;
  biometricAvailable: boolean;
  platformSupportsTouchId: boolean;
}

export interface AccountProviderConfig {
  issuer: string;
  clientId: string;
  directoryUrl: string;
  relayDomain: string;
  associatedDomain?: string | null;
}

export interface AccountSummary {
  key: string;
  accountId: string;
  email?: string | null;
  name?: string | null;
  issuer: string;
  clientId: string;
  directoryUrl: string;
  relayDomain: string;
  expiresAt: number;
  unkeptReason?: string | null;
}

export interface AccountSignedLink {
  publicKey: string;
  name: string;
  account: string;
  relayDomain: string;
  time: number;
  signature: string;
  /** The computer's role in the account; a Home when left out. Not signed: the account token stands for it. */
  role?: AccountMachineRole;
  /** For a Device, the Home it joins. */
  homeMachineId?: string;
}

/** A linked computer's role: a Home keeps the account's chats and tasks; a Device works for the Home it joined. */
export type AccountMachineRole = "home" | "device";

/** What joining a Home as a Device came to. */
export interface AccountJoinHomeResult {
  /** `joined`: linked, and the Home runs work here; `linked`: linked, nothing runs here yet; `failed`: see `message`. */
  status: "joined" | "linked" | "failed";
  message: string;
  workerName?: string;
}

export interface AccountLinkedMachine {
  id: string;
  publicKey: string;
  name: string;
  relayUrl: string;
  connected: boolean;
  lastSeen: number | null;
  linkedAt: number;
  /** `home` or `device`; left out by directories before roles: a Home. */
  role?: string;
  /** For a Device, the Home it joined. */
  homeMachineId?: string | null;
  /** Public base URL of the regional gateway currently holding this machine's uplink. */
  gatewayUrl?: string | null;
  /** Region / box identifier of the regional gateway currently holding this machine's uplink. */
  region?: string | null;
}

export type AccountSignInProvider = "apple" | "google" | "github" | "email";

export interface AccountSignInFlow {
  kind: "starting" | "device_code" | "pkce_window";
  provider?: AccountSignInProvider;
  userCode?: string;
  pageUrl?: string;
  expiresAt?: number;
}

export interface AccountDeleteResult {
  state: AccountAuthState;
  deletedRemotely: boolean;
  openedManagementUrl: string | null;
}

export interface AccountAuthState {
  configured: boolean;
  defaultConfig: AccountProviderConfig | null;
  phase: "reading" | "signed_out" | "signing_in" | "signed_in";
  activeAccount: AccountSummary | null;
  accounts: AccountSummary[];
  signIn: AccountSignInFlow | null;
  machines: AccountLinkedMachine[] | null;
  fetchingMachines: boolean;
  error: string | null;
}

export interface HeicDecodeResult {
  ok: boolean;
  mimeType?: "image/png";
  bytes?: Uint8Array;
  reason?: string;
}

export interface SnapshotRoomData {
  serverUrl: string;
  roomId: number;
  savedAt: string;
  messages: unknown[];
  pinned?: unknown[];
}

export interface SnapshotWorkspaceData {
  serverUrl: string;
  activeRoom: number;
  savedAt: string;
  state: unknown;
}

export interface MirrorHydrateColdStateRequest {
  serverUrl: string;
  activeRoomId: number;
  messageLimit?: number;
}

export interface MirrorHydrateTopRoomsOptions {
  maxRooms?: number;
  messagesPerRoom?: number;
  activeMessageLimit?: number;
}

export interface MirrorHydrateTopRoomsRequest extends MirrorHydrateTopRoomsOptions {
  serverUrl: string;
  activeRoomId: number;
}

export interface HydratedTopRoomsState extends HydratedMirrorState {
  roomMessagesByRoom: Record<number, MirrorChatMsg[]>;
  roomHasEarlierByRoom: Record<number, boolean>;
}

export interface MirrorListRoomMessagesRequest {
  serverUrl: string;
  roomId: number;
  limit?: number;
}

export interface MirrorGetRoomRequest {
  serverUrl: string;
  roomId: number;
}

export interface MirrorApplySyncEnvelopeRequest {
  serverUrl: string;
  envelope: SyncEnvelopeInput;
  etag?: string | null;
  options?: ApplySyncEnvelopeOptions;
}

export interface MirrorIngestLegacyStateRequest {
  serverUrl: string;
  roomId: number;
  state: OpenSecondState;
  etag?: string | null;
}

export interface MirrorUpsertRoomMessagesRequest {
  serverUrl: string;
  roomId: number;
  messages: readonly MirrorChatMsg[];
  hasEarlier?: boolean;
  replaceAllForRoom?: boolean;
}

export interface MirrorSearchMessagesRequest {
  serverUrl: string;
  query: string;
  roomIds?: readonly number[];
}

export interface MirrorOutboxEnqueueRequest {
  serverUrl: string;
  clientId: string;
  kind?: string;
  roomId?: number | null;
  payload: unknown;
  status?: "pending" | "failed";
  lastError?: string | null;
}

export interface MirrorOutboxListRequest {
  serverUrl: string;
  statuses?: readonly OutboxStatus[];
}

export interface MirrorOutboxMarkRetryRequest {
  serverUrl: string;
  clientId: string;
  lastError: string;
  nextAttemptAt?: string | null;
  status?: "pending" | "failed";
}

export interface MirrorOutboxRemoveRequest {
  serverUrl: string;
  clientId: string;
}

export interface DesktopMirrorBridge {
  hydrateColdState: (serverUrl: string, activeRoomId: number, messageLimit?: number) => Promise<HydratedMirrorState | null>;
  hydrateTopRooms: (
    serverUrl: string,
    activeRoomId: number,
    options?: MirrorHydrateTopRoomsOptions,
  ) => Promise<HydratedTopRoomsState | null>;
  listRoomMessages: (serverUrl: string, roomId: number, limit?: number) => Promise<MirrorChatMsg[]>;
  getRoom: (serverUrl: string, roomId: number) => Promise<MirrorRoomRecord | null>;
  applySyncEnvelope: (
    serverUrl: string,
    envelope: SyncEnvelopeInput,
    etag?: string | null,
    options?: ApplySyncEnvelopeOptions,
  ) => Promise<MirrorSyncMeta | null>;
  ingestLegacyState: (serverUrl: string, roomId: number, state: OpenSecondState, etag?: string | null) => Promise<boolean>;
  upsertRoomMessages: (
    serverUrl: string,
    roomId: number,
    messages: readonly MirrorChatMsg[],
    options?: { hasEarlier?: boolean; replaceAllForRoom?: boolean },
  ) => Promise<boolean>;
  searchMessages: (serverUrl: string, query: string, roomIds?: readonly number[]) => Promise<MirrorMessageSearchHit[]>;
  enqueueOutbox?: (req: MirrorOutboxEnqueueRequest) => Promise<MirrorOutboxRecord | null>;
  listOutbox?: (serverUrl: string, statuses?: readonly OutboxStatus[]) => Promise<MirrorOutboxRecord[]>;
  markOutboxRetry?: (req: MirrorOutboxMarkRetryRequest) => Promise<boolean>;
  removeOutbox?: (serverUrl: string, clientId: string) => Promise<boolean>;
  clearServer: (serverUrl: string) => Promise<void>;
  clearAll: () => Promise<void>;
}

export interface MediaCacheEntry {
  bytes: Uint8Array;
  mimeType?: string;
}

export interface MediaCacheGetRequest {
  serverUrl: string;
  urlPath: string;
}

export interface MediaCachePutRequest {
  serverUrl: string;
  urlPath: string;
  bytes: Uint8Array;
  mimeType?: string;
}

export interface DesktopMediaCacheBridge {
  get: (serverUrl: string, urlPath: string) => Promise<MediaCacheEntry | null>;
  put: (serverUrl: string, urlPath: string, bytes: Uint8Array, mimeType?: string) => Promise<boolean>;
  clearServer: (serverUrl: string) => Promise<void>;
  clearAll: () => Promise<void>;
}

export type MenuAction =
  | { kind: "about" }
  | { kind: "checkUpdates" }
  | { kind: "settings" }
  | { kind: "lockApp" }
  | { kind: "newWindow" }
  | { kind: "quickNote" }
  | { kind: "diary" }
  | { kind: "calendar" }
  | { kind: "toggleSidebar" }
  | { kind: "room0" }
  | { kind: "needs" }
  | { kind: "tasks" }
  | { kind: "machines" }
  | { kind: "back" }
  | { kind: "spotlight" }
  | { kind: "taskMainAction" }
  | { kind: "taskNotNow" }
  | { kind: "taskArchive" }
  | { kind: "closeTab" };

export interface MenuSyncState {
  sidebarOpen: boolean;
  emberName?: string | null;
}

export const IPC_CHANNELS = {
  PLATFORM_INFO: "opensecond:platform:info",
  WINDOW_MINIMIZE: "opensecond:window:minimize",
  WINDOW_TOGGLE_MAXIMIZE: "opensecond:window:toggleMaximize",
  WINDOW_CLOSE: "opensecond:window:close",
  WINDOW_SYNC_THEME: "opensecond:window:syncTheme",
  WINDOW_ON_MAXIMIZED: "opensecond:window:onMaximized",
  WINDOW_SET_CLOSE_TO_TRAY: "opensecond:window:setCloseToTray",
  WINDOW_SET_TITLE_BAR_HEIGHT: "opensecond:window:setTitleBarHeight",
  WINDOW_ON_CLOSE_TO_TRAY: "opensecond:window:onCloseToTray",
  CREDENTIALS_GET: "opensecond:credentials:get",
  CREDENTIALS_SET: "opensecond:credentials:set",
  CREDENTIALS_CLEAR: "opensecond:credentials:clear",
  CREDENTIALS_LIST_SERVERS: "opensecond:credentials:listServers",
  CREDENTIALS_GET_LAST_SERVER: "opensecond:credentials:getLastServer",
  CREDENTIALS_SET_LAST_SERVER: "opensecond:credentials:setLastServer",
  HOMES_PAIR: "opensecond:homes:pair",
  HOMES_PAIR_ACCOUNT: "opensecond:homes:pairAccount",
  HUT_STATUS: "opensecond:hut:status",
  HUT_START: "opensecond:hut:start",
  HUT_PAIR_CODE: "opensecond:hut:pairCode",
  HUT_STOP: "opensecond:hut:stop",
  HUT_READ_LOGS: "opensecond:hut:readLogs",
  HUT_SET_KEEP_LIT: "opensecond:hut:setKeepLit",
  FILES_PICK: "opensecond:files:pick",
  FILES_READ_PICKED: "opensecond:files:readPicked",
  FILES_SAVE: "opensecond:files:save",
  FILES_EXPORT_HTML_TO_PDF: "opensecond:files:exportHtmlToPdf",
  FILES_REGISTER_HTML_PREVIEW: "opensecond:files:registerHtmlPreview",
  FILES_RELEASE_HTML_PREVIEW: "opensecond:files:releaseHtmlPreview",
  FILES_REVEAL: "opensecond:files:reveal",
  FILES_DECODE_HEIC: "opensecond:files:decodeHeic",
  SHELL_OPEN_EXTERNAL: "opensecond:shell:openExternal",
  SHELL_NOTIFY: "opensecond:shell:notify",
  SHELL_SET_BADGE: "opensecond:shell:setBadge",
  SHELL_REQUEST_MICROPHONE: "opensecond:shell:requestMicrophone",
  UPDATER_STATUS: "opensecond:updater:status",
  UPDATER_CHECK: "opensecond:updater:check",
  UPDATER_SET_CHANNEL: "opensecond:updater:setChannel",
  UPDATER_DOWNLOAD: "opensecond:updater:download",
  UPDATER_INSTALL: "opensecond:updater:install",
  UPDATER_ON_STATUS: "opensecond:updater:onStatus",
  DEEPLINK_ON_OPEN: "opensecond:deeplink:onOpen",
  DEEPLINK_GET_PENDING: "opensecond:deeplink:getPending",
  MENU_ON_ACTION: "opensecond:menu:onAction",
  MENU_SYNC_STATE: "opensecond:menu:syncState",
  LOCK_STATUS: "opensecond:lock:status",
  LOCK_UPDATE_PREFS: "opensecond:lock:updatePrefs",
  LOCK_NOW: "opensecond:lock:now",
  LOCK_UNLOCK: "opensecond:lock:unlock",
  LOCK_ON_CHANGE: "opensecond:lock:onChange",
  ACCOUNT_STATUS: "opensecond:account:status",
  ACCOUNT_START_DEVICE: "opensecond:account:startDevice",
  ACCOUNT_START_PKCE: "opensecond:account:startPkce",
  ACCOUNT_CANCEL_SIGNIN: "opensecond:account:cancelSignIn",
  ACCOUNT_SWITCH: "opensecond:account:switch",
  ACCOUNT_SIGN_OUT: "opensecond:account:signOut",
  ACCOUNT_DELETE: "opensecond:account:delete",
  ACCOUNT_LIST_MACHINES: "opensecond:account:listMachines",
  ACCOUNT_LINK_MACHINE: "opensecond:account:linkMachine",
  ACCOUNT_UNLINK_MACHINE: "opensecond:account:unlinkMachine",
  ACCOUNT_ACCESS_TOKEN: "opensecond:account:accessToken",
  ACCOUNT_JOIN_HOME: "opensecond:account:joinHome",
  ACCOUNT_ON_CHANGE: "opensecond:account:onChange",
  CACHE_READ_WORKSPACE: "opensecond:cache:readWorkspace",
  CACHE_WRITE_WORKSPACE: "opensecond:cache:writeWorkspace",
  CACHE_READ_ROOM: "opensecond:cache:readRoom",
  CACHE_WRITE_ROOM: "opensecond:cache:writeRoom",
  CACHE_CLEAR_SERVER: "opensecond:cache:clearServer",
  CACHE_CLEAR_ALL: "opensecond:cache:clearAll",
  MIRROR_HYDRATE_COLD_STATE: "opensecond:mirror:hydrateColdState",
  MIRROR_HYDRATE_TOP_ROOMS: "opensecond:mirror:hydrateTopRooms",
  MIRROR_LIST_ROOM_MESSAGES: "opensecond:mirror:listRoomMessages",
  MIRROR_GET_ROOM: "opensecond:mirror:getRoom",
  MIRROR_APPLY_SYNC_ENVELOPE: "opensecond:mirror:applySyncEnvelope",
  MIRROR_INGEST_LEGACY_STATE: "opensecond:mirror:ingestLegacyState",
  MIRROR_UPSERT_ROOM_MESSAGES: "opensecond:mirror:upsertRoomMessages",
  MIRROR_SEARCH_MESSAGES: "opensecond:mirror:searchMessages",
  MIRROR_OUTBOX_ENQUEUE: "opensecond:mirror:outboxEnqueue",
  MIRROR_OUTBOX_LIST: "opensecond:mirror:outboxList",
  MIRROR_OUTBOX_MARK_RETRY: "opensecond:mirror:outboxMarkRetry",
  MIRROR_OUTBOX_REMOVE: "opensecond:mirror:outboxRemove",
  MIRROR_CLEAR_SERVER: "opensecond:mirror:clearServer",
  MIRROR_CLEAR_ALL: "opensecond:mirror:clearAll",
  MEDIA_CACHE_GET: "opensecond:mediaCache:get",
  MEDIA_CACHE_PUT: "opensecond:mediaCache:put",
  MEDIA_CACHE_CLEAR_SERVER: "opensecond:mediaCache:clearServer",
  MEDIA_CACHE_CLEAR_ALL: "opensecond:mediaCache:clearAll",
  CLAUDE_STATUS: "opensecond:claude:status",
  CLAUDE_SIGN_IN: "opensecond:claude:signIn",
  CLAUDE_INSTALL: "opensecond:claude:install",
} as const;

export type ClaudeCliState = "ready" | "installed_not_logged_in" | "not_installed" | "error";

export interface ClaudeProbeOptions {
  binaryPath?: string;
  configDir?: string;
}

export interface ClaudeCliStatusSnapshot {
  state: ClaudeCliState;
  binaryPath?: string;
  version?: string;
  loggedIn: boolean;
  authMethod?: string;
  subscription?: string;
  email?: string;
  orgName?: string;
  configDir?: string;
  detail?: string;
  installCommand?: string;
  loginCommand?: string;
}

export interface ClaudeActionResult {
  launched: boolean;
  command: string;
  method?: string;
  detail?: string;
}

/** Narrow typed IPC bridge exposed to the renderer via `contextBridge`. */
export interface OpenSecondBridge {
  platform: {
    getInfo: () => Promise<PlatformInfo>;
  };
  window: {
    minimize: () => Promise<void>;
    toggleMaximize: () => Promise<void>;
    close: () => Promise<void>;
    syncTheme: (scheme: "light" | "dark", backgroundHex: string) => Promise<void>;
    onMaximizedChange: (listener: (maximized: boolean) => void) => () => void;
    setCloseToTray: (enabled: boolean) => Promise<void>;
    /** macOS: centre the traffic lights in a top bar this tall (the window's own strip is 36px). */
    setTitleBarHeight: (height: number) => Promise<void>;
    onCloseToTray: (listener: () => void) => () => void;
  };
  credentials: {
    getSession: (serverUrl: string) => Promise<SessionTokens | null>;
    setSession: (session: SessionTokens) => Promise<void>;
    clearSession: (serverUrl: string) => Promise<void>;
    listServers: () => Promise<string[]>;
    /** The server the person last opened: the app opens it first on its next start. */
    getLastServer?: () => Promise<string | null>;
    setLastServer?: (serverUrl: string | null) => Promise<void>;
  };
  /** Homes reached over their sealed relay (`opensecond-home://<machine id>`), served by the main process. */
  homes?: {
    /** Pairs with a Home by its code over its sealed relay; keeps and returns the new session. */
    pair: (request: HomePairRequest) => Promise<SessionTokens>;
    /** Pairs with the account's Home `homeMachineId` on the account, with no code; keeps and returns the new session. */
    pairWithAccount?: (homeMachineId: string) => Promise<HomeAccountPairResult>;
  };
  hut: {
    status: () => Promise<HutStatusSnapshot>;
    start: () => Promise<HutStatusSnapshot>;
    pairCode: () => Promise<HutPairResult>;
    stop: () => Promise<HutStatusSnapshot>;
    readLogs: (maxLines?: number) => Promise<string>;
    setKeepLit: (keep: HutKeepLit) => Promise<HutStatusSnapshot>;
  };
  files: {
    pick: (options?: { multiple?: boolean }) => Promise<PickedFile[]>;
    readPicked: (filePath: string) => Promise<PickedFileContent | null>;
    saveFile: (request: SaveFileRequest) => Promise<SaveFileResult>;
    exportHtmlToPdf: (request: ExportHtmlToPdfRequest) => Promise<ExportHtmlToPdfResult>;
    registerHtmlPreview?: (html: string) => Promise<HtmlPreviewRegistration | null>;
    releaseHtmlPreview?: (token: string) => Promise<void>;
    revealPath: (targetPath: string) => Promise<boolean>;
    decodeHeic: (bytes: Uint8Array) => Promise<HeicDecodeResult>;
  };
  shell: {
    openExternal: (url: string) => Promise<boolean>;
    notify: (payload: NotificationPayload) => Promise<void>;
    setBadge: (count: number) => Promise<void>;
    requestMicrophone: () => Promise<"granted" | "denied" | "restricted" | "unknown">;
  };
  updater: {
    getStatus: () => Promise<UpdaterStatus>;
    checkNow: () => Promise<UpdaterStatus>;
    setChannel: (channel: UpdaterStatus["channel"]) => Promise<UpdaterStatus>;
    download: () => Promise<UpdaterStatus>;
    install: () => Promise<UpdaterStatus>;
    onStatus: (listener: (status: UpdaterStatus) => void) => () => void;
  };
  deepLink: {
    getPending: () => Promise<string | null>;
    onOpen: (listener: (url: string) => void) => () => void;
  };
  menu: {
    onAction: (listener: (action: MenuAction) => void) => () => void;
    syncState: (state: MenuSyncState) => Promise<void>;
  };
  lock: {
    getStatus: () => Promise<LockSnapshot>;
    updatePrefs: (patch: Partial<LockPrefs>) => Promise<LockSnapshot>;
    lockNow: () => Promise<LockSnapshot>;
    unlock: () => Promise<LockSnapshot>;
    onChange: (listener: (snapshot: LockSnapshot) => void) => () => void;
  };
  account: {
    getStatus: () => Promise<AccountAuthState>;
    startDeviceGrant: (config?: AccountProviderConfig) => Promise<AccountAuthState>;
    startPkce: (config?: AccountProviderConfig, provider?: AccountSignInProvider) => Promise<AccountAuthState>;
    cancelSignIn: () => Promise<AccountAuthState>;
    switchAccount: (key: string) => Promise<AccountAuthState>;
    signOut: (key?: string) => Promise<AccountAuthState>;
    deleteAccount: (key?: string) => Promise<AccountDeleteResult>;
    listMachines: () => Promise<AccountLinkedMachine[]>;
    linkMachine: (signedLink: AccountSignedLink) => Promise<AccountLinkedMachine>;
    unlinkMachine: (machineId: string) => Promise<void>;
    /** Runs this computer's worker so the Home `homeMachineId` (already joined in the directory) runs work here. */
    joinHome?: (homeMachineId: string) => Promise<AccountJoinHomeResult>;
    getAccessToken?: () => Promise<string | null>;
    onChange: (listener: (state: AccountAuthState) => void) => () => void;
  };
  cache: {
    readWorkspace: (serverUrl: string) => Promise<SnapshotWorkspaceData | null>;
    writeWorkspace: (snapshot: SnapshotWorkspaceData) => Promise<void>;
    readRoom: (serverUrl: string, roomId: number) => Promise<SnapshotRoomData | null>;
    writeRoom: (snapshot: SnapshotRoomData) => Promise<void>;
    clearServer: (serverUrl: string) => Promise<void>;
    clearAll: () => Promise<void>;
  };
  mirror: DesktopMirrorBridge;
  mediaCache?: DesktopMediaCacheBridge;
  claude?: {
    getStatus: (options?: ClaudeProbeOptions) => Promise<ClaudeCliStatusSnapshot>;
    signIn: (options?: ClaudeProbeOptions) => Promise<ClaudeActionResult>;
    install: () => Promise<ClaudeActionResult>;
  };
}
