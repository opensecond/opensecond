import type { StoreApi } from "zustand/vanilla";
import type { DraftsStore } from "@opensecond/client-sync/draftsStore";
import type { SyncSseEvent } from "@opensecond/client-sync/syncTypes";
import type { OpenSecondApiClient } from "@/api/client.ts";
import type { FailoverController, FailoverSnapshot } from "@/api/failover.ts";
import type {
  BusySendMode,
  ChatFile,
  ChatMsg,
  ConnectionView,
  Live,
  MessageTrace,
  OnboardingChangedEvent,
  OnboardingStateResponse,
  OpenSecondState,
  PinnedMessage,
  PluginDescriptor,
  PluginLiveEvent,
  QueuedMessage,
  QuoteInput,
  RoomContextEvent,
  RoomContextUsage,
  RoomNotificationPage,
  RoomNotificationPatch,
  RoomNotificationPrefs,
  RoomNotificationsEvent,
  RoomTargetChange,
  RoomTargetPage,
  ScopeView,
  SpacePatch,
  SpaceView,
  SpaceWrite,
  TaskLiveEvent,
} from "@/api/types.ts";
import type { ThemeChange, ThemePage } from "@/design-system/theme/types.ts";
import type { DesktopRoute } from "@/app/routes.ts";
import type { DesktopOpsOutboxEntry, DesktopOpsReportPayload } from "@/features/chat/opsOutbox.ts";
import type { ReplyTarget } from "@/features/chat/quoteTargets.ts";
import type { HutStatusSnapshot, SessionTokens } from "@/shared/ipc.ts";
import type { LiveState } from "../liveStore.ts";

/** `signed_out`: the hut refused this device's refresh token; nothing is polled until it is paired again. */
export type ConnectionMode = "preview" | "live" | "fallback" | "reconnecting" | "offline" | "no_internet" | "signed_out";

export type { ReplyTarget };

/** What the task launcher opens: a new task, or a run on a device for a task (a new one when `taskId` is absent). */
export type TaskLauncherState = { mode: "create"; owner?: "owner" | "assistant" } | { mode: "run"; taskId?: number; title?: string };

export interface ComposerAttachment {
  id: string;
  name: string;
  kind: "image" | "video" | "file";
  mimeType?: string;
  previewUrl?: string | null;
  uploading: boolean;
  progress: number;
  uploaded?: ChatFile;
  error?: string | null;
}

export interface FailedOutgoing {
  localId: string;
  clientId?: string;
  retryable?: boolean;
  room: number;
  text: string;
  files: ChatFile[];
  replyTo?: number;
  replyQuote?: string;
  quotes?: QuoteInput[];
  replyTargets?: ReplyTarget[];
  mode?: BusySendMode;
  error: string;
  at: string;
}

export interface OptimisticMessageMeta {
  clientId: string;
  roomId: number;
  text: string;
  fileCount: number;
  baseMaxRealId: number;
  queued: boolean;
}

export interface OpenReportState {
  title: string;
  url: string;
  html: string | null;
  loading: boolean;
  error: string | null;
  widthPx: number;
  expanded: boolean;
}

export interface TraceDrawerState {
  messageId: number;
  trace: MessageTrace | null;
  loading: boolean;
  error: string | null;
}

export interface OpenFileViewerState {
  file: ChatFile;
  mode: "modal" | "split";
}

export interface WorkspaceRuntimeData {
  target: RoomTargetPage | null;
  loading: boolean;
  error: string | null;
}

export interface WorkspaceState {
  connectionMode: ConnectionMode;
  sseConnected: boolean;
  primaryUrl: string | null;
  fallbackUrl: string | null;
  activeUrl: string | null;
  session: SessionTokens | null;
  failover: FailoverSnapshot | null;
  hutStatus: HutStatusSnapshot | null;
  lastError: string | null;

  state: OpenSecondState | null;
  activeRoom: number;
  enteringRoomUnread: { roomId: number; count: number } | null;
  route: DesktopRoute;
  history: DesktopRoute[];
  sidebarOpen: boolean;
  /** The width you dragged the sidebar to; null takes the layout's own. */
  sidebarWidth: number | null;
  showAllSidebarSections: boolean;
  /** Developer Mode: shows the Lab and the math behind each gate. Off by default. */
  developerMode: boolean;
  spotlightOpen: boolean;
  runtimePopoverOpen: boolean;

  roomMessages: Record<number, ChatMsg[]>;
  roomHasEarlier: Record<number, boolean>;
  loadingEarlier: Record<number, boolean>;
  pinnedByRoom: Record<number, PinnedMessage[]>;
  queuedByRoom: Record<number, QueuedMessage[]>;
  busySendMode: BusySendMode;
  showContextIndicator: boolean;
  roomContextByRoom: Record<number, RoomContextUsage | null>;
  roomNotificationsByRoom: Record<number, RoomNotificationPrefs>;
  roomNotificationsLoading: Record<number, boolean>;

  drafts: Record<number, string>;
  replyTargets: Record<number, ReplyTarget[]>;
  attachments: Record<number, ComposerAttachment[]>;
  failedSends: Record<number, FailedOutgoing[]>;
  sendingRooms: Record<number, boolean>;
  opsOutboxByMessage: Record<number, DesktopOpsOutboxEntry>;
  jumpRequest: { room: number; messageId: number; seq: number } | null;

  reportPane: OpenReportState | null;
  traceDrawer: TraceDrawerState | null;
  fileViewer: OpenFileViewerState | null;
  quickNoteOpen: boolean;
  /** The Import teammate window, with the code it opens with (empty when opened by hand). */
  teammateImport: { code: string } | null;
  /** The New Task / Run on device launcher (ADR 0038): a run on a device always belongs to a task. */
  taskLauncher: TaskLauncherState | null;
  runtime: WorkspaceRuntimeData;

  liveState: LiveState;
  liveTurn: Live | null;
  taskLiveById: Record<number, TaskLiveEvent>;
  taskLiveSeq: number;
  plugins: PluginDescriptor[];
  pluginsLoaded: boolean;
  pluginEvents: PluginLiveEvent[];
  onboardingState: OnboardingStateResponse | null;
  onboardingVersion: number;
  lastOnboardingEvent: OnboardingChangedEvent | null;
  spaces: SpaceView[];
  spacesLoaded: boolean;
  /** The person's first name for the Lead's greeting, when known on this device (null: the greeting goes without it). */
  ownerName: string | null;
  /** Preview only: greet as Morning (false) or Evening (true) whatever the clock says, so a demo matches its look. */
  previewEvening: boolean | null;
  /** Preview only: how many apps the demo's teammates reach, for the sidebar's Apps count. */
  previewAppsCount: number | null;
  activeSpaceId: number;
  goalsVersion: number;
  connectionsCache: ConnectionView[];
  connectionsVersion: number;
  deepLinkSeq: number;

  // Setup & actions
  getClient: () => OpenSecondApiClient | null;
  openFileViewer: (file: ChatFile, mode?: "modal" | "split") => void;
  closeFileViewer: () => void;
  setFileViewerMode: (mode: "modal" | "split") => void;
  setQuickNoteOpen: (open: boolean) => void;
  /** Opens the Import teammate window, filled with an import code (or a teammate's name) when there is one. */
  openTeammateImport: (code?: string) => void;
  closeTeammateImport: () => void;
  openTaskLauncher: (launcher: TaskLauncherState | null) => void;
  setHutStatus: (status: HutStatusSnapshot | null) => void;
  setSidebarOpen: (open: boolean) => void;
  toggleSidebar: () => void;
  /** Leaves the full-window Settings overlay for the page it was opened over. */
  closeSettings: () => void;
  setSidebarWidth: (width: number | null) => void;
  setShowAllSidebarSections: (showAll: boolean) => void;
  setDeveloperMode: (on: boolean) => void;
  setSpotlightOpen: (open: boolean) => void;
  setRuntimePopoverOpen: (open: boolean) => void;

  navigate: (route: DesktopRoute) => void;
  /** Swaps the current page for another without a history entry (a legacy link that redirects). */
  replaceRoute: (route: DesktopRoute) => void;
  goBack: () => void;
  handleDeepLink: (rawUrl: string) => boolean;
  selectRoom: (roomId: number) => void;

  enablePreviewDemo: (demoMode?: string | null) => void;
  connect: (opts: {
    primaryUrl: string;
    accessToken?: string | null;
    session?: SessionTokens | null;
    fallbackUrl?: string | null;
    fallbackToken?: string | null;
    onThemePage?: (page: ThemePage) => void;
  }) => Promise<void>;
  disconnect: () => void;
  tryPrimary: () => Promise<boolean>;
  refreshRoomState: (room?: number) => Promise<void>;
  /** Folds a Scope change (a new Channel, a roster, a star, an external connection) into the state at once. */
  applyScope: (view: ScopeView) => void;
  /** Removes a deleted channel and its bounded child threads from local state and navigates away if currently open. */
  removeRoomLocally: (roomId: number) => void;

  loadEarlier: (roomId: number) => Promise<void>;
  jumpToMessage: (roomId: number, messageId: number) => Promise<boolean>;
  clearJumpRequest: () => void;

  setDraft: (roomId: number, text: string) => void;
  addReplyTarget: (roomId: number, target: ReplyTarget) => void;
  removeReplyTarget: (roomId: number, index: number) => void;
  setReplyComment: (roomId: number, index: number, comment: string) => void;
  clearReplyTargets: (roomId: number) => void;
  addAttachment: (roomId: number, attachment: ComposerAttachment) => void;
  updateAttachment: (roomId: number, id: string, patch: Partial<ComposerAttachment>) => void;
  removeAttachment: (roomId: number, id: string) => void;
  uploadAndAttach: (
    roomId: number,
    data: Blob | Uint8Array | ArrayBuffer,
    name: string,
    kind: ComposerAttachment["kind"],
    contentType?: string,
  ) => Promise<void>;
  transcribeAudio: (data: Blob | Uint8Array | ArrayBuffer, name: string, words?: string[]) => Promise<string>;

  sendMessage: (roomId: number, overrideMode?: BusySendMode) => Promise<boolean>;
  sendPrompt: (roomId: number, text: string) => Promise<boolean>;
  /** Hides a reply's one-tap answers at once, as one of them is sent. */
  dropQuickReplies: (roomId: number, messageId: number) => void;
  retryFailedSend: (roomId: number, localId: string) => Promise<boolean>;
  dismissFailedSend: (roomId: number, localId: string) => void;
  enqueueOpsReport: (payload: DesktopOpsReportPayload) => void;
  updateAndResendOpsReport: (messageId: number, payload: DesktopOpsReportPayload) => void;
  drainOpsOutbox: () => Promise<void>;
  retryOpsReport: (messageId: number) => void;
  discardOpsReport: (messageId: number) => void;
  clearOpsOutbox: () => void;
  interruptTurn: (roomId: number) => Promise<void>;

  pinMessage: (roomId: number, messageId: number) => Promise<void>;
  unpinMessage: (roomId: number, messageId: number) => Promise<void>;

  setBusySendMode: (mode: BusySendMode) => Promise<void>;
  setShowContextIndicator: (show: boolean) => Promise<void>;
  applyRoomContextEvent: (event: RoomContextEvent) => void;
  cancelQueued: (roomId: number, messageId: number) => Promise<void>;
  runQueuedNow: (roomId: number, messageId: number) => Promise<void>;
  /** Changes what a queued message says before its turn starts (its quotes and files stay). */
  editQueued: (roomId: number, messageId: number, text: string) => Promise<void>;

  openReport: (title: string, url: string) => Promise<void>;
  closeReport: () => void;
  toggleReportExpanded: () => void;
  setReportWidth: (widthPx: number) => void;

  openTrace: (messageId: number) => Promise<void>;
  closeTrace: () => void;

  loadRuntimeDetails: (roomId: number) => Promise<void>;
  setRoomTarget: (roomId: number, change: RoomTargetChange) => Promise<void>;

  loadRoomNotifications: (roomId: number) => Promise<RoomNotificationPage>;
  updateRoomNotifications: (roomId: number, patch: RoomNotificationPatch) => Promise<RoomNotificationPage>;
  applyRoomNotificationsEvent: (event: RoomNotificationsEvent) => void;
  applyTaskLiveEvent: (event: TaskLiveEvent) => void;
  refreshPlugins: () => Promise<void>;
  applyPluginEvent: (event: PluginLiveEvent) => void;
  setOnboardingState: (state: OnboardingStateResponse | null) => void;
  applyOnboardingChanged: (event: OnboardingChangedEvent) => void;
  setSpaces: (spaces: SpaceView[]) => void;
  setActiveSpaceId: (spaceId: number) => void;
  refreshSpaces: () => Promise<SpaceView[]>;
  createSpace: (request: SpaceWrite) => Promise<SpaceView>;
  updateSpace: (id: number, patch: SpacePatch) => Promise<SpaceView>;
  deleteSpace: (id: number) => Promise<void>;
  refreshConnections: () => Promise<ConnectionView[]>;
  bumpGoalsVersion: () => void;
  appendRoomMessages: (roomId: number, messages: readonly ChatMsg[]) => void;

  syncThemeToServer: (change: ThemeChange) => Promise<ThemePage | null>;
  dispose: () => void;
}

export interface CreateWorkspaceStoreOptions {
  fetchImpl?: typeof fetch;
  initialRoute?: DesktopRoute;
  demoMode?: string | null;
  onThemeSync?: (page: ThemePage) => void;
  isOsOnline?: () => boolean;
  probeInternet?: () => Promise<boolean>;
}

export type WorkspaceSet = StoreApi<WorkspaceState>["setState"];
export type WorkspaceGet = StoreApi<WorkspaceState>["getState"];

export interface DesktopDeltaSyncState {
  serverId: string | null;
  lastSeq: number;
  etag: string | null;
  syncSupported: boolean;
  bufferedCount: number;
}

/** Lazily loaded handle to `deltaSyncLazy.ts` so `deltaCoordinator` stays out of Entry JS. */
export interface DesktopDeltaSyncHandle {
  setServer: (serverId: string | null, initial?: { lastSeq?: number; etag?: string | null }) => void;
  getState: () => DesktopDeltaSyncState;
  receiveSseEvent: (event: SyncSseEvent) => void;
  syncOnce: () => Promise<{ kind: "ok" | "not_modified" | "unsupported" | "skipped"; lastSeq: number }>;
  dispose: () => void;
}

export interface WorkspaceRuntime {
  options: CreateWorkspaceStoreOptions;
  liveStore: StoreApi<LiveState>;
  draftsCore: DraftsStore;
  client: OpenSecondApiClient | null;
  failoverCtrl: FailoverController | null;
  netCleanup: (() => void) | null;
  sseAbort: AbortController | null;
  homeSseAbort: AbortController | null;
  homeStreamId: string | null;
  homeStreamSupported: boolean;
  homeStreamClient: OpenSecondApiClient | null;
  homeLastSeq: number;
  homeFocusSyncSeq: number;
  homeFocusRoom: number | null;
  deltaSync: DesktopDeltaSyncHandle | null;
  deltaSyncLoadPromise: Promise<DesktopDeltaSyncHandle | null> | null;
  connSseAbort: AbortController | null;
  reportAbort: AbortController | null;
  prefetchAbort: AbortController | null;
  pollTimer: ReturnType<typeof setInterval> | null;
  previewHistoryPage: number;
  notifiedMsgIds: Set<number>;
  seenNeedTaskIds: Set<number>;
  seenApprovalIds: Set<number>;
  hasBaselineState: boolean;
  connectGeneration: number;
  liveStateArrived: boolean;
  roomRefreshSeq: Map<number, number>;
  reconciledRoomWatermarks: Map<number, string>;
  roomLruOrder: number[];
  nextOptimisticId: number;
  optimisticMeta: Map<number, OptimisticMessageMeta>;
  autoRetryInFlight: boolean;
  lastThemeSyncCallback: ((page: ThemePage) => void) | null;
  lastSeenThemeAt: string | null;
  initialThemeFetchInFlight: boolean;
}

export interface WorkspaceNotifyRoomOptions {
  roomId: number;
  importance: "normal" | "important";
  body: string;
  eventTitle?: string;
  deepLink?: string;
  prefsOverride?: RoomNotificationPrefs | null;
  ignoreQuietHours?: boolean;
}

export interface WorkspaceSyncController {
  notifyRoomOs: (opts: WorkspaceNotifyRoomOptions) => void;
  stopHomeStream: () => void;
  stopRoomStream: () => void;
  stopStreams: () => void;
  startConnectionsStream: (activeClient: OpenSecondApiClient) => void;
  applyServerState: (rawState: OpenSecondState) => void;
  startHomeStream: (activeClient: OpenSecondApiClient) => void;
  startRoomStream: (activeClient: OpenSecondApiClient, room: number) => void;
  startLiveStream: (activeClient: OpenSecondApiClient, room: number) => void;
  focusLiveRoom: (room: number) => void;
  retryPendingFailedSends: () => Promise<void>;
  syncDeltaNow: (initial?: { lastSeq?: number; etag?: string | null } | null) => Promise<void>;
  preloadTopRooms: (options?: { spaceId?: number }) => Promise<void>;
}
