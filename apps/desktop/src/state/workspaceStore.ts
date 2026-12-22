import { w1DemoAppsCount } from "@/features/connections/w1AppsDemo.ts";
import { W1_OWNER_NAME, isW1Demo, w1Evening, w1MessagesByRoom, w1Spaces } from "./w1Fixtures.ts";
import { createStore, type StoreApi } from "zustand/vanilla";
import { ApiError, OpenSecondApiClient } from "@/api/client.ts";
import { SessionKeeper } from "@/api/sessionKeeper.ts";
import { FailoverController, type FailoverSnapshot } from "@/api/failover.ts";
import type {
  ScopeView,
  BusySendMode,
  ChatFile,
  ChatMsg,
  ConnectionView,
  OpenSecondState,
  Live,
  MessageTrace,
  OnboardingChangedEvent,
  OnboardingStateResponse,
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
  SpacePatch,
  SpaceView,
  SpaceWrite,
  TalkRequest,
  TaskLiveEvent,
} from "@/api/types.ts";
import { HISTORY_PAGE_SIZE } from "@/api/wire.ts";
import type { ThemeChange, ThemePage } from "@/design-system/theme/types.ts";
import type { HutStatusSnapshot, SessionTokens } from "@/shared/ipc.ts";
import { parseDeepLink, routeKey, sameRoute, teammateImportCode, type DesktopRoute } from "@/app/routes.ts";
import { inferFileMimeType } from "@/features/fileViewer/fileViewerUtils.ts";
import { applyTaskLiveOverlay } from "@/features/tasks/taskHierarchy.ts";
import { applyScopeView } from "@/features/shell/channels.ts";
import { clearHeicPreviewCache, decodeHeicBytesToBlobUrl, isHeicFile } from "@/features/fileViewer/heicClient.ts";
import { clearRoomIconCaches, resolveRoomNotificationIconDataUrl } from "@/features/notifications/roomIconRenderer.ts";
import { getDesktopBridge } from "@/platform/bridge.ts";
import {
  clearServerOfflineCache,
  hydrateWorkspaceFromCache,
  persistRoomSnapshot,
  persistWorkspaceSnapshot,
  reconcileHydratedRoomMessages,
} from "./offlineCache.ts";
import { isWithinQuietHours } from "./quietHours.ts";
import {
  appendReplyTarget,
  hasQuoteComment,
  removeReplyTargetAt,
  queuedPreviewOf,
  replyTargetsToChatQuotes,
  setReplyCommentAt,
  replyTargetsToQuoteInputs,
  type ReplyTarget,
} from "@/features/chat/quoteTargets.ts";
import {
  applyRoomNotificationPatchLocal,
  effectiveNotificationMode,
  evaluateRoomNotification,
  isDefaultRoomNotificationPrefs,
  normalizeRoomNotificationPrefs,
} from "./roomNotifications.ts";
import { createLiveStore, reconcilePolledState, type LiveState } from "./liveStore.ts";
import {
  PREVIEW_FOCUS_PLUGIN,
  PREVIEW_LIVE_TURN,
  PREVIEW_MESSAGES_BY_ROOM,
  PREVIEW_PINNED_BY_ROOM,
  PREVIEW_QUEUED,
  PREVIEW_REPORT_HTML,
  PREVIEW_ROOM_TARGET,
  buildPreviewState,
} from "./previewFixtures.ts";
import { initRoomSidebarForDemo, isRightSidebarDemo } from "@/features/chat/sidebar/roomSidebarStore.ts";
import { PREVIEW_SAMPLE_FILES } from "@/features/phase4PreviewData.ts";

/** `signed_out`: the hut refused this device's refresh token; nothing is polled until it is paired again. */
export type ConnectionMode = "preview" | "live" | "fallback" | "reconnecting" | "offline" | "signed_out";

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

/** Local persistence key for power-user expanded sidebar sections. */
const SIDEBAR_SHOW_ALL_KEY = "opensecond:sidebar-show-all";

function readShowAllSidebarSections(): boolean {
  try {
    if (typeof localStorage === "undefined") return false;
    return localStorage.getItem(SIDEBAR_SHOW_ALL_KEY) === "true";
  } catch {
    return false;
  }
}

function writeShowAllSidebarSections(value: boolean): void {
  try {
    if (typeof localStorage !== "undefined") {
      localStorage.setItem(SIDEBAR_SHOW_ALL_KEY, value ? "true" : "false");
    }
  } catch {
    // Ignore storage unavailability in restricted contexts.
  }
}

/** Local persistence key for Developer Mode (the Lab and its math receipts); off unless turned on. */
const DEVELOPER_MODE_KEY = "opensecond:developer-mode";

/** Whether Developer Mode is on (only an explicit `"true"` turns it on). */
export function readDeveloperMode(): boolean {
  try {
    return typeof localStorage !== "undefined" && localStorage.getItem(DEVELOPER_MODE_KEY) === "true";
  } catch {
    return false;
  }
}

function writeDeveloperMode(value: boolean): void {
  try {
    if (typeof localStorage === "undefined") return;
    if (value) localStorage.setItem(DEVELOPER_MODE_KEY, "true");
    else localStorage.removeItem(DEVELOPER_MODE_KEY);
  } catch {
    // Ignore storage unavailability in restricted contexts.
  }
}

/** Local persistence key for the sidebar's open (260px) or rail (52px) state. */
const SIDEBAR_OPEN_KEY = "opensecond:sidebar-open";

/** Below this window width a fresh window opens with the sidebar as its 52px rail. */
export const SIDEBAR_RAIL_BREAKPOINT_PX = 1024;

/** The stored open/rail choice, else open on wide windows and the rail on narrow ones. */
export function readSidebarOpen(): boolean {
  try {
    const stored = typeof localStorage === "undefined" ? null : localStorage.getItem(SIDEBAR_OPEN_KEY);
    if (stored === "true" || stored === "false") return stored === "true";
  } catch {
    // Fall through to the width default.
  }
  return typeof window === "undefined" || window.innerWidth >= SIDEBAR_RAIL_BREAKPOINT_PX;
}

function writeSidebarOpen(value: boolean): void {
  try {
    if (typeof localStorage !== "undefined") localStorage.setItem(SIDEBAR_OPEN_KEY, value ? "true" : "false");
  } catch {
    // Ignore storage unavailability in restricted contexts.
  }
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
    kind: ChatFile["kind"],
    contentType?: string,
  ) => Promise<void>;
  transcribeAudio: (data: Blob | Uint8Array | ArrayBuffer, name: string, words?: string[]) => Promise<string>;

  sendMessage: (roomId: number, overrideMode?: BusySendMode) => Promise<boolean>;
  sendPrompt: (roomId: number, text: string) => Promise<boolean>;
  /** Hides a reply's one-tap answers at once, as one of them is sent. */
  dropQuickReplies: (roomId: number, messageId: number) => void;
  retryFailedSend: (roomId: number, localId: string) => Promise<boolean>;
  dismissFailedSend: (roomId: number, localId: string) => void;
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

const MAX_PLUGIN_EVENTS = 50;

function mergeMessagesById(older: readonly ChatMsg[], newer: readonly ChatMsg[]): ChatMsg[] {
  const byId = new Map<number, ChatMsg>();
  for (const m of older) byId.set(m.id, m);
  for (const m of newer) byId.set(m.id, m);
  return [...byId.values()].sort((a, b) => a.id - b.id);
}

function syncMessagePinFlags(messages: readonly ChatMsg[], pinned: readonly PinnedMessage[]): ChatMsg[] {
  const pinnedIds = new Set(pinned.map((p) => p.id));
  let changed = false;
  const next = messages.map((m) => {
    const isPinned = pinnedIds.has(m.id);
    if (Boolean(m.pinned) === isPinned) return m;
    changed = true;
    return { ...m, pinned: isPinned };
  });
  return changed ? next : [...messages];
}

export function resolveAttachmentMimeType(data: Blob | Uint8Array | ArrayBuffer, name: string, contentType?: string): string | undefined {
  const explicit = contentType?.trim();
  if (explicit && explicit !== "application/octet-stream") return explicit;
  const blobType = data instanceof Blob ? data.type.trim() : "";
  if (blobType && blobType !== "application/octet-stream") return blobType;
  const inferred = inferFileMimeType(name);
  if (inferred !== "application/octet-stream") return inferred;
  return explicit || blobType || undefined;
}

export function createLocalImagePreviewUrl(data: Blob | Uint8Array | ArrayBuffer, mimeType?: string): string | null {
  if (typeof URL === "undefined" || typeof URL.createObjectURL !== "function") return null;
  try {
    const blob =
      data instanceof Blob
        ? data.type || !mimeType
          ? data
          : new Blob([data], { type: mimeType })
        : data instanceof Uint8Array
          ? new Blob([new Uint8Array(data)], mimeType ? { type: mimeType } : undefined)
          : new Blob([data], mimeType ? { type: mimeType } : undefined);
    return URL.createObjectURL(blob);
  } catch {
    return null;
  }
}

export function revokePreviewUrl(url?: string | null): void {
  if (url && url.startsWith("blob:") && typeof URL !== "undefined" && typeof URL.revokeObjectURL === "function") {
    URL.revokeObjectURL(url);
  }
}

function revokeAttachmentList(list?: readonly ComposerAttachment[]): void {
  if (!list) return;
  for (const att of list) {
    revokePreviewUrl(att.previewUrl);
  }
}

function revokeAllAttachments(byRoom: Record<number, ComposerAttachment[]>): void {
  for (const list of Object.values(byRoom)) {
    revokeAttachmentList(list);
  }
}

async function readBlobArrayBuffer(blob: Blob): Promise<ArrayBuffer> {
  if (typeof blob.arrayBuffer === "function") {
    return blob.arrayBuffer();
  }
  return new Promise<ArrayBuffer>((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      if (reader.result instanceof ArrayBuffer) {
        resolve(reader.result);
      } else {
        reject(new Error("Expected ArrayBuffer from FileReader"));
      }
    };
    reader.onerror = () => reject(reader.error ?? new Error("Failed to read Blob bytes"));
    reader.readAsArrayBuffer(blob);
  });
}

export interface CreateWorkspaceStoreOptions {
  fetchImpl?: typeof fetch;
  initialRoute?: DesktopRoute;
  demoMode?: string | null;
  onThemeSync?: (page: ThemePage) => void;
}

function extractRoomNotificationsMap(state: OpenSecondState | null | undefined): Record<number, RoomNotificationPrefs> {
  const map: Record<number, RoomNotificationPrefs> = {};
  if (!state) return map;
  for (const r of state.rooms ?? []) {
    if (r.notifications) {
      map[r.id] = normalizeRoomNotificationPrefs(r.notifications);
    } else if (r.id === state.room && state.roomNotifications) {
      map[r.id] = normalizeRoomNotificationPrefs(state.roomNotifications);
    } else {
      map[r.id] = normalizeRoomNotificationPrefs(null);
    }
  }
  if (state.roomNotifications && !(state.room in map)) {
    map[state.room] = normalizeRoomNotificationPrefs(state.roomNotifications);
  }
  return map;
}

function applyRoomNotificationPrefsToState(
  prev: WorkspaceState,
  roomId: number,
  prefs: RoomNotificationPrefs,
): Pick<WorkspaceState, "roomNotificationsByRoom" | "state"> {
  const normalized = normalizeRoomNotificationPrefs(prefs);
  const wirePrefs = isDefaultRoomNotificationPrefs(normalized) ? null : normalized;
  const nextByRoom = { ...prev.roomNotificationsByRoom, [roomId]: normalized };
  if (!prev.state) {
    return { roomNotificationsByRoom: nextByRoom, state: prev.state };
  }
  const nextRooms = prev.state.rooms
    ? prev.state.rooms.map((r) => (r.id === roomId ? { ...r, notifications: wirePrefs } : r))
    : prev.state.rooms;
  const nextRoomNotifications = prev.state.room === roomId ? wirePrefs : prev.state.roomNotifications;
  return {
    roomNotificationsByRoom: nextByRoom,
    state: {
      ...prev.state,
      ...(nextRooms !== undefined ? { rooms: nextRooms } : {}),
      ...(prev.state.room === roomId ? { roomNotifications: nextRoomNotifications } : {}),
    },
  };
}

/** The server opened last is the one the app opens first on its next start. */
function rememberLastServer(serverUrl: string): void {
  try {
    getDesktopBridge()
      .credentials.setLastServer?.(serverUrl)
      .catch(() => undefined);
  } catch {
    // A bridge with no credentials (a test's, a preview's) keeps no last server.
  }
}

/** The W1 demo has no earlier pages to load. */
const emptyEarlier = (): Record<number, boolean> => ({});

export function createWorkspaceStore(options: CreateWorkspaceStoreOptions = {}): StoreApi<WorkspaceState> {
  const liveStore = createLiveStore();
  let client: OpenSecondApiClient | null = null;
  let failoverCtrl: FailoverController | null = null;
  let sseAbort: AbortController | null = null;
  let connSseAbort: AbortController | null = null;
  let reportAbort: AbortController | null = null;
  let pollTimer: ReturnType<typeof setInterval> | null = null;
  let previewHistoryPage = 0;
  const notifiedMsgIds = new Set<number>();
  const seenNeedTaskIds = new Set<number>();
  const seenApprovalIds = new Set<number>();
  let hasBaselineState = false;
  let connectGeneration = 0;
  let liveStateArrived = false;
  const roomRefreshSeq = new Map<number, number>();
  const reconciledRoomWatermarks = new Map<number, string>();
  let lastThemeSyncCallback: ((page: ThemePage) => void) | null = options.onThemeSync ?? null;
  let lastSeenThemeAt: string | null = null;
  let initialThemeFetchInFlight = false;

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
    const cur = store.getState();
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

    resolveRoomNotificationIconDataUrl(evaluated.icon, client)
      .then((dataUrl) => dispatch(dataUrl))
      .catch(() => dispatch(null));
  };

  const stopRoomStream = () => {
    sseAbort?.abort();
    sseAbort = null;
    if (pollTimer !== null) {
      clearInterval(pollTimer);
      pollTimer = null;
    }
  };

  const stopStreams = () => {
    stopRoomStream();
    connSseAbort?.abort();
    connSseAbort = null;
  };

  const startConnectionsStream = (store: StoreApi<WorkspaceState>, activeClient: OpenSecondApiClient) => {
    connSseAbort?.abort();
    const controller = new AbortController();
    connSseAbort = controller;
    activeClient
      .followConnectionEvents({
        signal: controller.signal,
        onEvent: (kind, evt) => {
          if (kind === "connection.removed") {
            store.setState((s) => ({
              connectionsCache: s.connectionsCache.filter((c) => c.id !== evt.id),
              connectionsVersion: s.connectionsVersion + 1,
            }));
            return;
          }
          if (evt.connection) {
            const incoming = evt.connection;
            store.setState((s) => {
              const exists = s.connectionsCache.some((c) => c.id === incoming.id);
              const next = exists
                ? s.connectionsCache.map((c) => (c.id === incoming.id ? incoming : c))
                : [...s.connectionsCache, incoming];
              return { connectionsCache: next, connectionsVersion: s.connectionsVersion + 1 };
            });
          } else {
            store
              .getState()
              .refreshConnections()
              .catch(() => undefined);
          }
          if (kind === "connection.auth_expired" || kind === "connection.recovered" || kind === "connection.changed") {
            store
              .getState()
              .refreshRoomState()
              .catch(() => undefined);
          }
        },
      })
      .catch(() => undefined);
  };

  const initialRoomId = options.initialRoute?.kind === "room" ? options.initialRoute.roomId : 1;
  if (isRightSidebarDemo(options.demoMode)) {
    initRoomSidebarForDemo(options.demoMode, initialRoomId);
  }
  const initialPreview = buildPreviewState(initialRoomId, options.demoMode ?? null);

  const applyServerState = (store: StoreApi<WorkspaceState>, rawState: OpenSecondState) => {
    liveStateArrived = true;
    const liveState = store.getState().liveState;
    const reconciled = reconcilePolledState(liveState, rawState.room, rawState);
    const prev = store.getState();
    const room = reconciled.room;
    const existing = prev.roomMessages[room] ?? [];
    const mergedChat = existing.length === 0 ? reconciled.chat : reconcileHydratedRoomMessages(existing, reconciled.chat);
    const serverPinned = reconciled.pinned ?? [];
    const syncedChat = syncMessagePinFlags(mergedChat, serverPinned);

    const nextNeedRows = (reconciled.working ?? []).filter((w) => w.kind === "task" && (w.state === "needs_you" || Boolean(w.need)));
    const nextApprovals = (reconciled.approvals ?? []).filter((a) => a.state === "pending");
    if (hasBaselineState && prev.connectionMode !== "preview") {
      for (const row of nextNeedRows) {
        const tid = row.task ?? 0;
        if (tid > 0 && !seenNeedTaskIds.has(tid)) {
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
        if (!seenApprovalIds.has(appr.id)) {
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
    hasBaselineState = true;
    for (const row of nextNeedRows) {
      if (row.task && row.task > 0) seenNeedTaskIds.add(row.task);
    }
    for (const appr of nextApprovals) {
      seenApprovalIds.add(appr.id);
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

    store.setState({
      state: nextState,
      busySendMode: busyMode,
      showContextIndicator,
      roomContextByRoom: { ...prev.roomContextByRoom, [room]: roomContext },
      roomMessages: { ...prev.roomMessages, [room]: syncedChat },
      roomHasEarlier: {
        ...prev.roomHasEarlier,
        [room]: existing.length > reconciled.chat.length ? (prev.roomHasEarlier[room] ?? reconciled.earlier) : reconciled.earlier,
      },
      pinnedByRoom: { ...prev.pinnedByRoom, [room]: serverPinned },
      queuedByRoom: { ...prev.queuedByRoom, [room]: nextQueued },
      roomNotificationsByRoom: { ...prev.roomNotificationsByRoom, ...nextRoomNotifications },
      liveTurn: liveStore.getState().byRoom[prev.activeRoom] ?? null,
    });

    if (prev.connectionMode !== "preview" && prev.primaryUrl) {
      if (matchesActiveRoom) persistWorkspaceSnapshot(prev.primaryUrl, room, nextState);
      persistRoomSnapshot(prev.primaryUrl, room, syncedChat, serverPinned);
    }

    if (!matchesActiveRoom && client && prev.connectionMode !== "preview") {
      const activeRow = reconciled.rooms?.find((r) => r.id === prev.activeRoom);
      if (activeRow) {
        const activeMsgs = store.getState().roomMessages[prev.activeRoom] ?? [];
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
        if (activeStale && reconciledRoomWatermarks.get(prev.activeRoom) !== watermark) {
          reconciledRoomWatermarks.set(prev.activeRoom, watermark);
          store
            .getState()
            .refreshRoomState(prev.activeRoom)
            .catch(() => undefined);
        }
      }
    }

    const nextThemeAt = reconciled.theme?.at ?? null;
    if (prev.connectionMode !== "preview" && client && !initialThemeFetchInFlight && nextThemeAt && nextThemeAt !== lastSeenThemeAt) {
      lastSeenThemeAt = nextThemeAt;
      client
        .getTheme()
        .then((nextPage) => {
          if (!nextPage?.choice) return;
          lastSeenThemeAt = nextPage.choice.at ?? nextThemeAt;
          lastThemeSyncCallback?.(nextPage);
        })
        .catch(() => undefined);
    }
  };

  const startRoomStream = (store: StoreApi<WorkspaceState>, activeClient: OpenSecondApiClient, room: number) => {
    stopRoomStream();
    const controller = new AbortController();
    sseAbort = controller;

    activeClient
      .followRoomLive({
        room,
        signal: controller.signal,
        onConnection: (following) => {
          liveStore.getState().setFollowing(room, following);
          store.setState((s) => ({
            sseConnected: following,
            connectionMode:
              s.connectionMode === "preview"
                ? "preview"
                : following
                  ? s.failover?.role === "fallback"
                    ? "fallback"
                    : "live"
                  : "reconnecting",
          }));
        },
        onLegacyLive: (live) => {
          liveStore.getState().set(room, live);
        },
        onStreamEvent: (evt) => {
          const ls = liveStore.getState();
          switch (evt.kind) {
            case "snapshot":
              ls.applySnapshot(room, evt.payload);
              if (evt.payload.live?.context !== undefined) {
                const liveContext = evt.payload.live.context ?? null;
                store.setState((prev) => ({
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
            case "queue": {
              const nextQueued = evt.payload.queued;
              store.setState((prev) => ({
                queuedByRoom: { ...prev.queuedByRoom, [room]: nextQueued },
                state: prev.state && prev.state.room === room ? { ...prev.state, queued: nextQueued } : prev.state,
              }));
              break;
            }
            case "chat_message": {
              const msg = evt.payload.message;
              ls.handOff(room, evt.payload.turn, msg.id, evt.payload.agentId);
              const cur = store.getState();
              const isInactiveWindow = typeof document !== "undefined" && (document.hidden || !document.hasFocus());
              const isOtherRoom = cur.route.kind !== "room" || cur.activeRoom !== room;
              if (!msg.mine && cur.connectionMode !== "preview" && (isInactiveWindow || isOtherRoom) && !notifiedMsgIds.has(msg.id)) {
                notifiedMsgIds.add(msg.id);
                const excerpt = msg.text.replace(/\s+/g, " ").trim().slice(0, 200);
                notifyRoomOs({
                  roomId: room,
                  importance: "normal",
                  body: excerpt || "New message",
                  deepLink: `opensecond://room/${room}`,
                });
              }
              store.setState((prev) => {
                const list = prev.roomMessages[room] ?? [];
                const merged = mergeMessagesById(list, [msg]);
                if (prev.connectionMode !== "preview" && prev.primaryUrl) {
                  persistRoomSnapshot(prev.primaryUrl, room, merged, prev.pinnedByRoom[room]);
                }
                return {
                  roomMessages: { ...prev.roomMessages, [room]: merged },
                  state:
                    prev.state && prev.state.room === room
                      ? { ...prev.state, chat: mergeMessagesById(prev.state.chat, [msg]) }
                      : prev.state,
                };
              });
              break;
            }
            case "turn_end":
              ls.endTurn(room, evt.payload.turn, evt.payload.agentId);
              store
                .getState()
                .refreshRoomState(room)
                .catch(() => undefined);
              break;
          }
        },
        onApprovals: () => {
          store
            .getState()
            .refreshRoomState(room)
            .catch(() => undefined);
        },
        onRoomNotifications: (evt) => {
          activeClient.resetStateCache();
          store.getState().applyRoomNotificationsEvent(evt);
        },
        onRoomContext: (evt) => {
          activeClient.resetStateCache();
          store.getState().applyRoomContextEvent(evt);
        },
        onRooms: (evt) => {
          activeClient.resetStateCache();
          if (evt.kind === "deleted") {
            store.getState().removeRoomLocally(evt.room);
          }
          store
            .getState()
            .refreshRoomState()
            .catch(() => undefined);
        },
        onTaskLive: (evt) => {
          activeClient.resetStateCache();
          const curState = store.getState();
          const prevEvt = curState.taskLiveById[evt.taskId];
          const seenInStore = Boolean(curState.state?.issues?.some((iss) => iss.id === evt.taskId));
          const seenInExecutions = Boolean(curState.state?.executions?.some((e) => e.task === evt.taskId));
          const prevRunning = prevEvt ? prevEvt.state === "running" || prevEvt.state === "queued" : false;
          const nextRunning = evt.state === "running" || evt.state === "queued";
          store.getState().applyTaskLiveEvent(evt);
          if (!seenInStore || prevRunning !== nextRunning || (nextRunning && !seenInExecutions)) {
            store
              .getState()
              .refreshRoomState(room)
              .catch(() => undefined);
          }
        },
        onOnboardingChanged: (evt) => {
          store.getState().applyOnboardingChanged(evt);
        },
        onGoals: () => {
          store.getState().bumpGoalsVersion();
        },
        onPluginEvent: (evt) => {
          store.getState().applyPluginEvent(evt);
        },
      })
      .catch(() => undefined);

    pollTimer = setInterval(() => {
      store
        .getState()
        .refreshRoomState(room)
        .catch(() => undefined);
    }, 10_000);
  };

  const initialReportPane: OpenReportState | null =
    options.demoMode === "report"
      ? {
          title: "Electron + Rust Hut Runtime Profile",
          url: "preview://runtime-profile.html",
          html: PREVIEW_REPORT_HTML,
          loading: false,
          error: null,
          widthPx: 480,
          expanded: false,
        }
      : null;

  const store = createStore<WorkspaceState>((set, get) => {
    const initialPinned: Record<number, PinnedMessage[]> = {};
    for (const [k, v] of Object.entries(PREVIEW_PINNED_BY_ROOM)) {
      initialPinned[Number(k)] = [...v];
    }
    const initialMsgs: Record<number, ChatMsg[]> = {};
    for (const [k, v] of Object.entries(PREVIEW_MESSAGES_BY_ROOM)) {
      initialMsgs[Number(k)] = [...v];
    }
    const w1 = isW1Demo(options.demoMode);
    if (w1) {
      for (const key of Object.keys(initialPinned)) delete initialPinned[Number(key)];
      for (const key of Object.keys(initialMsgs)) delete initialMsgs[Number(key)];
      Object.assign(initialMsgs, w1MessagesByRoom());
    }
    initialMsgs[initialRoomId] = [...initialPreview.chat];

    return {
      connectionMode: "preview",
      sseConnected: false,
      primaryUrl: null,
      fallbackUrl: null,
      activeUrl: null,
      session: null,
      failover: null,
      hutStatus: null,
      lastError: null,

      state: initialPreview,
      activeRoom: initialRoomId,
      route: options.initialRoute ?? { kind: "room", roomId: 1 },
      history: [],
      sidebarOpen: readSidebarOpen(),
      sidebarWidth: null,
      showAllSidebarSections: readShowAllSidebarSections(),
      developerMode: readDeveloperMode(),
      spotlightOpen: options.demoMode === "spotlight",
      runtimePopoverOpen: false,

      roomMessages: initialMsgs,
      roomHasEarlier: w1 ? emptyEarlier() : { 1: true },
      loadingEarlier: {},
      pinnedByRoom: initialPinned,
      queuedByRoom: options.demoMode === "queue" ? { [initialRoomId]: [...PREVIEW_QUEUED] } : {},
      busySendMode: "queue",
      showContextIndicator: initialPreview.showContextIndicator ?? true,
      roomContextByRoom: initialPreview.roomContext ? { [initialRoomId]: initialPreview.roomContext } : {},
      roomNotificationsByRoom: extractRoomNotificationsMap(initialPreview),
      roomNotificationsLoading: {},

      drafts: {},
      replyTargets: {},
      attachments: {},
      failedSends: {},
      sendingRooms: {},
      jumpRequest: null,

      reportPane: initialReportPane,
      traceDrawer: null,
      fileViewer: options.demoMode === "fileviewer" ? { file: PREVIEW_SAMPLE_FILES[0]!, mode: "modal" } : null,
      quickNoteOpen: options.demoMode === "quicknote",
      teammateImport: null,
      taskLauncher: null,
      runtime: {
        target: PREVIEW_ROOM_TARGET,
        loading: false,
        error: null,
      },

      liveState: liveStore.getState(),
      liveTurn: options.demoMode === "live" || options.demoMode === "queue" ? PREVIEW_LIVE_TURN : null,
      taskLiveById: {},
      taskLiveSeq: 0,
      plugins: options.demoMode === "focus" ? [PREVIEW_FOCUS_PLUGIN] : [],
      pluginsLoaded: false,
      pluginEvents: [],
      onboardingState: null,
      onboardingVersion: 0,
      lastOnboardingEvent: null,
      ownerName: w1 ? W1_OWNER_NAME : null,
      previewEvening: w1 ? w1Evening() : null,
      previewAppsCount: w1 ? w1DemoAppsCount() : null,
      spaces: w1 ? w1Spaces() : [],
      spacesLoaded: w1,
      activeSpaceId: 1,
      goalsVersion: 0,
      connectionsCache: [],
      connectionsVersion: 0,
      deepLinkSeq: 0,

      getClient: () => client,
      openFileViewer: (file, mode = "modal") => set({ fileViewer: { file, mode } }),
      closeFileViewer: () => set({ fileViewer: null }),
      setFileViewerMode: (mode) => set((s) => (s.fileViewer ? { fileViewer: { ...s.fileViewer, mode } } : s)),
      setQuickNoteOpen: (quickNoteOpen) => set({ quickNoteOpen }),
      openTeammateImport: (code = "") => set({ teammateImport: { code } }),
      closeTeammateImport: () => set({ teammateImport: null }),
      openTaskLauncher: (taskLauncher) => set({ taskLauncher }),

      setHutStatus: (hutStatus) => set({ hutStatus }),
      setSidebarOpen: (sidebarOpen) => {
        writeSidebarOpen(sidebarOpen);
        set({ sidebarOpen });
      },
      toggleSidebar: () =>
        set((s) => {
          writeSidebarOpen(!s.sidebarOpen);
          return { sidebarOpen: !s.sidebarOpen };
        }),
      setSidebarWidth: (sidebarWidth) => set({ sidebarWidth }),
      setShowAllSidebarSections: (showAllSidebarSections) => {
        writeShowAllSidebarSections(showAllSidebarSections);
        set({ showAllSidebarSections });
      },
      setDeveloperMode: (developerMode) => {
        writeDeveloperMode(developerMode);
        set((s) => ({
          developerMode,
          // Leaving Developer Mode leaves the Lab too.
          ...(!developerMode && s.route.kind === "lab" ? { route: { kind: "room" as const, roomId: s.activeRoom } } : {}),
        }));
      },
      setSpotlightOpen: (spotlightOpen) => set({ spotlightOpen }),
      setRuntimePopoverOpen: (runtimePopoverOpen) => set({ runtimePopoverOpen }),

      navigate: (nextRoute) => {
        const cur = get().route;
        if (sameRoute(cur, nextRoute)) return;
        const nextHistory = [...get().history.filter((h) => routeKey(h) !== routeKey(nextRoute)), cur].slice(-25);
        if (nextRoute.kind === "room") {
          set({ history: nextHistory });
          get().selectRoom(nextRoute.roomId);
        } else {
          set({ route: nextRoute, history: nextHistory });
        }
      },

      replaceRoute: (nextRoute) => {
        if (nextRoute.kind === "room") get().navigate(nextRoute);
        else set({ route: nextRoute });
      },

      goBack: () => {
        const { history } = get();
        if (history.length === 0) return;
        const prev = history[history.length - 1]!;
        const rest = history.slice(0, -1);
        if (prev.kind === "room") {
          set({ history: rest });
          get().selectRoom(prev.roomId);
        } else {
          set({ route: prev, history: rest });
        }
      },

      closeSettings: () => {
        const { route, history, activeRoom } = get();
        if (route.kind !== "settings") return;
        let idx = history.length - 1;
        while (idx >= 0 && history[idx]!.kind === "settings") idx -= 1;
        const prev = idx >= 0 ? history[idx]! : ({ kind: "room", roomId: activeRoom } as const);
        const rest = idx >= 0 ? history.slice(0, idx) : history.filter((h) => h.kind !== "settings");
        if (prev.kind === "room") {
          set({ history: rest });
          get().selectRoom(prev.roomId);
        } else {
          set({ route: prev, history: rest });
        }
      },

      handleDeepLink: (rawUrl) => {
        const parsed = parseDeepLink(rawUrl);
        if (!parsed) return false;
        set((s) => ({ deepLinkSeq: s.deepLinkSeq + 1 }));
        if (parsed.importTeammate) {
          // An Import from the website opens over wherever you are; nothing navigates.
          get().openTeammateImport(teammateImportCode(parsed.importTeammate));
          return true;
        }
        if (parsed.route.kind === "room" && sameRoute(get().route, parsed.route)) {
          get()
            .refreshRoomState(parsed.route.roomId)
            .catch(() => undefined);
        } else {
          get().navigate(parsed.route);
        }
        if (parsed.route.kind === "room" && parsed.draftText) {
          get().setDraft(parsed.route.roomId, parsed.draftText);
        }
        return true;
      },

      selectRoom: (roomId) => {
        const prev = get();
        const switching = prev.activeRoom !== roomId || prev.route.kind !== "room";
        const targetRoom = prev.state?.rooms?.find((r) => r.id === roomId);
        const roomSpace = targetRoom?.space;
        const syncSpace = roomSpace != null && prev.spaces.some((s) => s.id === roomSpace && s.kind !== "agent") ? roomSpace : undefined;
        set({
          activeRoom: roomId,
          route: { kind: "room", roomId },
          liveTurn: liveStore.getState().byRoom[roomId] ?? null,
          ...(syncSpace !== undefined ? { activeSpaceId: syncSpace } : {}),
        });

        if (prev.connectionMode === "preview") {
          set((s) => {
            const current = s.state;
            if (!current) return s;
            const rooms = (current.rooms ?? []).map((r) => (r.id === roomId ? { ...r, unread: 0 } : r));
            const messages = s.roomMessages[roomId] ?? [...(PREVIEW_MESSAGES_BY_ROOM[roomId] ?? [])];
            const pinned = s.pinnedByRoom[roomId] ?? [...(PREVIEW_PINNED_BY_ROOM[roomId] ?? [])];
            return {
              roomMessages: { ...s.roomMessages, [roomId]: messages },
              pinnedByRoom: { ...s.pinnedByRoom, [roomId]: pinned },
              state: { ...current, room: roomId, rooms, chat: messages, pinned },
            };
          });
          return;
        }

        if (client && switching) {
          const primaryForCache = get().primaryUrl;
          if (primaryForCache && !get().roomMessages[roomId]?.length) {
            getDesktopBridge()
              .cache.readRoom(primaryForCache, roomId)
              .then((cachedRoom) => {
                if (!cachedRoom || !Array.isArray(cachedRoom.messages)) return;
                const cur = get();
                if (cur.primaryUrl !== primaryForCache || (cur.roomMessages[roomId]?.length ?? 0) > 0) return;
                const msgs = cachedRoom.messages as ChatMsg[];
                if (msgs.length === 0) return;
                set((s) => ({
                  roomMessages: { ...s.roomMessages, [roomId]: msgs },
                  ...(Array.isArray(cachedRoom.pinned)
                    ? { pinnedByRoom: { ...s.pinnedByRoom, [roomId]: cachedRoom.pinned as PinnedMessage[] } }
                    : {}),
                }));
              })
              .catch(() => undefined);
          }
          client.markSeen(roomId).catch(() => undefined);
          get()
            .refreshRoomState(roomId)
            .catch(() => undefined);
          startRoomStream(store, client, roomId);
        }
      },

      enablePreviewDemo: (demoMode = null) => {
        stopStreams();
        failoverCtrl?.stop();
        failoverCtrl = null;
        client = null;
        previewHistoryPage = 0;
        revokeAllAttachments(get().attachments);
        if (isRightSidebarDemo(demoMode)) {
          initRoomSidebarForDemo(demoMode, 1);
        }
        const preview = buildPreviewState(1, demoMode);
        if (demoMode === "live" || demoMode === "queue") {
          liveStore.getState().set(1, PREVIEW_LIVE_TURN);
        } else {
          liveStore.getState().set(1, null);
        }
        const initialPinned: Record<number, PinnedMessage[]> = {};
        for (const [k, v] of Object.entries(PREVIEW_PINNED_BY_ROOM)) {
          initialPinned[Number(k)] = [...v];
        }
        const initialMsgs: Record<number, ChatMsg[]> = {};
        for (const [k, v] of Object.entries(PREVIEW_MESSAGES_BY_ROOM)) {
          initialMsgs[Number(k)] = [...v];
        }
        const w1 = isW1Demo(demoMode);
        if (w1) {
          for (const key of Object.keys(initialPinned)) delete initialPinned[Number(key)];
          for (const key of Object.keys(initialMsgs)) delete initialMsgs[Number(key)];
          Object.assign(initialMsgs, w1MessagesByRoom());
        }
        initialMsgs[1] = [...preview.chat];
        set({
          connectionMode: "preview",
          sseConnected: false,
          primaryUrl: null,
          activeUrl: null,
          session: null,
          state: preview,
          activeRoom: 1,
          route: { kind: "room", roomId: 1 },
          roomMessages: initialMsgs,
          roomHasEarlier: w1 ? emptyEarlier() : { 1: true },
          pinnedByRoom: initialPinned,
          queuedByRoom: demoMode === "queue" ? { 1: [...PREVIEW_QUEUED] } : {},
          attachments: {},
          showContextIndicator: preview.showContextIndicator ?? true,
          roomContextByRoom: preview.roomContext ? { 1: preview.roomContext } : {},
          roomNotificationsByRoom: extractRoomNotificationsMap(preview),
          roomNotificationsLoading: {},
          liveTurn: demoMode === "live" || demoMode === "queue" ? PREVIEW_LIVE_TURN : null,
          taskLiveById: {},
          taskLiveSeq: 0,
          plugins: [],
          pluginsLoaded: false,
          pluginEvents: [],
          onboardingState: null,
          onboardingVersion: 0,
          lastOnboardingEvent: null,
          reportPane:
            demoMode === "report"
              ? {
                  title: "Electron + Rust Hut Runtime Profile",
                  url: "preview://runtime-profile.html",
                  html: PREVIEW_REPORT_HTML,
                  loading: false,
                  error: null,
                  widthPx: 480,
                  expanded: false,
                }
              : null,
        });
      },

      connect: async ({ primaryUrl, accessToken = null, session = null, fallbackUrl = null, fallbackToken = null, onThemePage }) => {
        stopStreams();
        failoverCtrl?.stop();
        const prevPrimary = get().primaryUrl;
        const normalizedNext = primaryUrl.trim().replace(/\/+$/, "");
        if (prevPrimary && prevPrimary.trim().replace(/\/+$/, "") !== normalizedNext) {
          clearServerOfflineCache(prevPrimary).catch(() => undefined);
          clearHeicPreviewCache();
          clearRoomIconCaches();
        }
        connectGeneration += 1;
        const myConnectGen = connectGeneration;
        liveStateArrived = false;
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
              fetchImpl: options.fetchImpl,
              onRenewed: (tokens) => {
                if (myConnectGen !== connectGeneration) return;
                const next: SessionTokens = { ...(get().session ?? { serverUrl: sessionUrl }), ...tokens };
                set({ session: next });
                getDesktopBridge()
                  .credentials.setSession(next)
                  .catch(() => undefined);
              },
              onSignedOut: () => {
                if (myConnectGen !== connectGeneration) return;
                stopStreams();
                failoverCtrl?.stop();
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
          fetchImpl: options.fetchImpl,
          onChange: (snapshot) => {
            if (keeper?.isSignedOut()) return;
            const active = ctrl.getActiveClient();
            const changedClient = client !== active;
            client = active;
            set({
              failover: snapshot,
              activeUrl: snapshot.activeUrl,
              connectionMode: snapshot.health === "offline" ? "offline" : snapshot.role === "fallback" ? "fallback" : "live",
            });
            if (changedClient) {
              const room = get().activeRoom;
              startRoomStream(store, active, room);
              get()
                .refreshRoomState(room)
                .catch(() => undefined);
            }
          },
        });
        failoverCtrl = ctrl;
        client = ctrl.getActiveClient();
        hasBaselineState = false;
        seenNeedTaskIds.clear();
        seenApprovalIds.clear();
        notifiedMsgIds.clear();
        revokeAllAttachments(get().attachments);
        set({
          primaryUrl: ctrl.getPrimaryClient().getBaseUrl(),
          fallbackUrl,
          activeUrl: client.getBaseUrl(),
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
            if (myConnectGen !== connectGeneration || liveStateArrived) return;
            if (!hydrated.workspace && !hydrated.room) return;
            set((prev) => {
              if (myConnectGen !== connectGeneration || liveStateArrived) return prev;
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

        lastThemeSyncCallback = onThemePage ?? options.onThemeSync ?? lastThemeSyncCallback;
        lastSeenThemeAt = null;
        initialThemeFetchInFlight = true;
        const [stateResult, themeResult, pluginsResult] = await Promise.allSettled([
          client.getStateCached(room, true),
          client.getTheme(),
          client.getPlugins(),
        ]);
        if (themeResult.status === "fulfilled" && themeResult.value?.choice) {
          lastSeenThemeAt = themeResult.value.choice.at ?? null;
          lastThemeSyncCallback?.(themeResult.value);
        }
        if (stateResult.status === "fulfilled") {
          applyServerState(store, stateResult.value);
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
        initialThemeFetchInFlight = false;

        // Signed out while connecting (the refresh token was refused): nothing to follow or poll.
        if (keeper?.isSignedOut() || myConnectGen !== connectGeneration) return;
        ctrl.start();
        startRoomStream(store, client, room);
        startConnectionsStream(store, client);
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
        connectGeneration += 1;
        liveStateArrived = false;
        lastSeenThemeAt = null;
        initialThemeFetchInFlight = false;
        const prevPrimary = get().primaryUrl;
        if (prevPrimary) {
          clearServerOfflineCache(prevPrimary).catch(() => undefined);
        }
        clearHeicPreviewCache();
        clearRoomIconCaches();
        stopStreams();
        failoverCtrl?.stop();
        failoverCtrl = null;
        client = null;
        get().enablePreviewDemo(null);
      },

      tryPrimary: async () => {
        if (!failoverCtrl) return false;
        const res = await failoverCtrl.tryPrimary();
        set({ failover: res.snapshot });
        if (res.switched) {
          client = failoverCtrl.getActiveClient();
          const room = get().activeRoom;
          startRoomStream(store, client, room);
          await get().refreshRoomState(room);
        }
        return res.switched;
      },

      refreshRoomState: async (targetRoom) => {
        if (!client || get().connectionMode === "signed_out") return;
        const room = targetRoom ?? get().activeRoom;
        const seq = (roomRefreshSeq.get(room) ?? 0) + 1;
        roomRefreshSeq.set(room, seq);
        try {
          const fresh = await client.getStateCached(room, true);
          if (roomRefreshSeq.get(room) !== seq) return;
          applyServerState(store, fresh);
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
            removed.has(cur.activeRoom) ||
            ((cur.route.kind === "room" || cur.route.kind === "nodeDetails") && removed.has(cur.route.roomId));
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
        if (switchToMain !== null && client && get().connectionMode !== "preview") {
          startRoomStream(store, client, switchToMain);
          get()
            .refreshRoomState(switchToMain)
            .catch(() => undefined);
        }
      },

      loadEarlier: async (roomId) => {
        if (get().loadingEarlier[roomId]) return;
        const current = get().roomMessages[roomId] ?? [];
        const oldestId = current[0]?.id ?? 0;

        if (!client || get().connectionMode === "preview") {
          if (!get().roomHasEarlier[roomId]) return;
          set((s) => ({ loadingEarlier: { ...s.loadingEarlier, [roomId]: true } }));
          previewHistoryPage += 1;
          const olderId = Math.max(1, (oldestId || 100) - 20);
          const older: ChatMsg[] = [
            {
              id: olderId,
              mine: true,
              time: "09:10",
              at: "2026-12-03T06:10:00Z",
              text: `Loaded earlier preview page #${previewHistoryPage}: initial architecture notes pinned here.`,
            },
            {
              id: olderId + 1,
              mine: false,
              time: "09:12",
              at: "2026-12-03T06:12:00Z",
              text: "Design tokens and accessibility contrast checks recorded before Phase 2.",
            },
          ];
          set((s) => ({
            roomMessages: { ...s.roomMessages, [roomId]: mergeMessagesById(older, s.roomMessages[roomId] ?? []) },
            roomHasEarlier: { ...s.roomHasEarlier, [roomId]: previewHistoryPage < 2 },
            loadingEarlier: { ...s.loadingEarlier, [roomId]: false },
          }));
          return;
        }

        if (oldestId <= 0) return;
        set((s) => ({ loadingEarlier: { ...s.loadingEarlier, [roomId]: true } }));
        try {
          const page = await client.history(roomId, { before: oldestId });
          set((s) => ({
            roomMessages: { ...s.roomMessages, [roomId]: mergeMessagesById(page.chat, s.roomMessages[roomId] ?? []) },
            roomHasEarlier: { ...s.roomHasEarlier, [roomId]: page.chat.length >= HISTORY_PAGE_SIZE },
            loadingEarlier: { ...s.loadingEarlier, [roomId]: false },
          }));
        } catch {
          set((s) => ({ loadingEarlier: { ...s.loadingEarlier, [roomId]: false } }));
        }
      },

      jumpToMessage: async (roomId, messageId) => {
        if (get().activeRoom !== roomId || get().route.kind !== "room") {
          get().selectRoom(roomId);
        }
        let safety = 0;
        while (!(get().roomMessages[roomId] ?? []).some((m) => m.id === messageId) && get().roomHasEarlier[roomId] && safety < 10) {
          await get().loadEarlier(roomId);
          safety += 1;
        }
        const found = (get().roomMessages[roomId] ?? []).some((m) => m.id === messageId);
        if (!found) return false;
        const seq = (get().jumpRequest?.seq ?? 0) + 1;
        set({ jumpRequest: { room: roomId, messageId, seq } });
        return true;
      },

      clearJumpRequest: () => set({ jumpRequest: null }),

      setDraft: (roomId, text) =>
        set((s) => ({
          drafts: { ...s.drafts, [roomId]: text },
        })),

      addReplyTarget: (roomId, target) =>
        set((s) => ({
          replyTargets: {
            ...s.replyTargets,
            [roomId]: appendReplyTarget(s.replyTargets[roomId] ?? [], target),
          },
        })),

      removeReplyTarget: (roomId, index) =>
        set((s) => ({
          replyTargets: {
            ...s.replyTargets,
            [roomId]: removeReplyTargetAt(s.replyTargets[roomId] ?? [], index),
          },
        })),

      setReplyComment: (roomId, index, comment) =>
        set((s) => ({
          replyTargets: {
            ...s.replyTargets,
            [roomId]: setReplyCommentAt(s.replyTargets[roomId] ?? [], index, comment),
          },
        })),

      clearReplyTargets: (roomId) =>
        set((s) => ({
          replyTargets: { ...s.replyTargets, [roomId]: [] },
        })),

      addAttachment: (roomId, attachment) =>
        set((s) => ({
          attachments: {
            ...s.attachments,
            [roomId]: [...(s.attachments[roomId] ?? []), attachment],
          },
        })),

      updateAttachment: (roomId, id, patch) => {
        if ("previewUrl" in patch) {
          const existing = (get().attachments[roomId] ?? []).find((a) => a.id === id);
          if (existing?.previewUrl && existing.previewUrl !== patch.previewUrl) {
            revokePreviewUrl(existing.previewUrl);
          }
        }
        set((s) => ({
          attachments: {
            ...s.attachments,
            [roomId]: (s.attachments[roomId] ?? []).map((a) => (a.id === id ? { ...a, ...patch } : a)),
          },
        }));
      },

      removeAttachment: (roomId, id) => {
        const removed = (get().attachments[roomId] ?? []).filter((a) => a.id === id);
        revokeAttachmentList(removed);
        set((s) => ({
          attachments: {
            ...s.attachments,
            [roomId]: (s.attachments[roomId] ?? []).filter((a) => a.id !== id),
          },
        }));
      },

      uploadAndAttach: async (roomId, data, name, kind, contentType) => {
        const localId = `att-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`;
        const mimeType = resolveAttachmentMimeType(data, name, contentType);
        const isHeic = kind === "image" && isHeicFile(name, mimeType);
        const previewUrl = kind === "image" && !isHeic ? createLocalImagePreviewUrl(data, mimeType) : null;

        get().addAttachment(roomId, {
          id: localId,
          name,
          kind,
          mimeType,
          previewUrl,
          uploading: true,
          progress: 0.25,
        });

        const decodeHeicPreview = async () => {
          if (!isHeic) return;
          try {
            const rawBytes = data instanceof Blob ? await readBlobArrayBuffer(data) : data;
            const decoded = await decodeHeicBytesToBlobUrl(`composer:${localId}`, rawBytes);
            if (!decoded.ok) return;
            const stillAttached = (get().attachments[roomId] ?? []).some((a) => a.id === localId);
            if (stillAttached) {
              get().updateAttachment(roomId, localId, { previewUrl: decoded.url });
            } else {
              revokePreviewUrl(decoded.url);
            }
          } catch {
            // Fall back to standard file chip if HEIC decoding fails.
          }
        };

        const activeClient = client;
        if (!activeClient || get().connectionMode === "preview") {
          await decodeHeicPreview();
          get().updateAttachment(roomId, localId, {
            uploading: false,
            progress: 1,
            uploaded: { name, kind, url: `/uploads/${encodeURIComponent(name)}`, path: `uploads/${name}` },
          });
          return;
        }

        const uploadTask = async () => {
          try {
            const uploaded = await activeClient.uploadFile(data, name, mimeType ?? contentType);
            get().updateAttachment(roomId, localId, { uploading: false, progress: 1, uploaded });
          } catch (err) {
            get().updateAttachment(roomId, localId, {
              uploading: false,
              error: err instanceof Error ? err.message : "Upload failed",
            });
          }
        };

        await Promise.all([decodeHeicPreview(), uploadTask()]);
      },

      transcribeAudio: async (data, name, words = []) => {
        if (!client || get().connectionMode === "preview") {
          return "Captured voice dictation note.";
        }
        return client.transcribeAudio(data, name, words);
      },

      sendMessage: async (roomId, overrideMode) => {
        const s = get();
        const text = (s.drafts[roomId] ?? "").trim();
        const roomAttachments = s.attachments[roomId] ?? [];
        const readyFiles = roomAttachments.filter((a) => a.uploaded).map((a) => a.uploaded!);
        const targets = s.replyTargets[roomId] ?? [];
        if (!text && readyFiles.length === 0 && !hasQuoteComment(targets)) return false;
        if (s.sendingRooms[roomId]) return false;

        const wireQuotes = replyTargetsToQuoteInputs(targets);
        const firstQuote = wireQuotes[0];
        const isWorkingNow = Boolean(liveStore.getState().byRoom[roomId] || (s.state?.room === roomId && s.state.busy));
        const mode: BusySendMode | undefined = overrideMode ?? (isWorkingNow ? s.busySendMode : undefined);

        const req: TalkRequest = {
          room: roomId,
          text,
          files: readyFiles,
          ...(firstQuote ? { replyTo: firstQuote.messageId } : {}),
          ...(firstQuote?.excerpt ? { replyQuote: firstQuote.excerpt } : {}),
          ...(wireQuotes.length > 0 ? { quotes: wireQuotes } : {}),
          ...(mode ? { mode } : {}),
        };

        set((cur) => ({
          sendingRooms: { ...cur.sendingRooms, [roomId]: true },
          drafts: { ...cur.drafts, [roomId]: "" },
          replyTargets: { ...cur.replyTargets, [roomId]: [] },
          attachments: { ...cur.attachments, [roomId]: [] },
        }));
        revokeAttachmentList(roomAttachments);

        if (!client || s.connectionMode === "preview") {
          const newId = Date.now();
          const chatQuotes = replyTargetsToChatQuotes(targets);
          const newMsg: ChatMsg = {
            id: newId,
            mine: true,
            time: "Now",
            at: new Date().toISOString(),
            text,
            files: readyFiles.length > 0 ? readyFiles : undefined,
            reply: chatQuotes[0],
            quotes: chatQuotes.length > 0 ? chatQuotes : undefined,
          };
          set((cur) => {
            const existing = cur.roomMessages[roomId] ?? [];
            const queueBehind = isWorkingNow && (mode ?? "queue") === "queue";
            // Queued, it waits in the tray only: it joins the chat when its turn starts.
            const nextMsgs = queueBehind ? existing : mergeMessagesById(existing, [newMsg]);
            const queuedText = queuedPreviewOf(text, chatQuotes, readyFiles);
            const nextQueued = queueBehind
              ? [...(cur.queuedByRoom[roomId] ?? []), { id: newId, text: queuedText, fullText: text, at: new Date().toISOString() }]
              : [];
            if (isWorkingNow && mode === "interrupt") {
              liveStore.getState().set(roomId, null);
            }
            return {
              sendingRooms: { ...cur.sendingRooms, [roomId]: false },
              roomMessages: { ...cur.roomMessages, [roomId]: nextMsgs },
              queuedByRoom: { ...cur.queuedByRoom, [roomId]: nextQueued },
              state: cur.state ? { ...cur.state, chat: nextMsgs, queued: nextQueued, busy: queueBehind } : cur.state,
            };
          });
          return true;
        }

        try {
          // One way in for every room, Task Scopes included: the server answers a Task's own chat like any Channel's
          // (and an older server still hands a thread's message to its run).
          await client.postTalk(req);
          await get().refreshRoomState(roomId);
          set((cur) => ({ sendingRooms: { ...cur.sendingRooms, [roomId]: false } }));
          return true;
        } catch (err) {
          const errMsg = err instanceof Error ? err.message : "Failed to send message";
          const failedItem: FailedOutgoing = {
            localId: `fail-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`,
            room: roomId,
            text,
            files: readyFiles,
            replyTo: firstQuote?.messageId,
            replyQuote: firstQuote?.excerpt,
            quotes: wireQuotes.length > 0 ? wireQuotes : undefined,
            replyTargets: targets.length > 0 ? [...targets] : undefined,
            mode,
            error: errMsg,
            at: new Date().toISOString(),
          };
          set((cur) => ({
            sendingRooms: { ...cur.sendingRooms, [roomId]: false },
            failedSends: { ...cur.failedSends, [roomId]: [...(cur.failedSends[roomId] ?? []), failedItem] },
          }));
          return false;
        }
      },

      sendPrompt: async (roomId, rawText) => {
        const text = rawText.trim();
        if (!text) return false;
        const s = get();
        if (!client || s.connectionMode === "preview") {
          const newId = Date.now();
          const newMsg: ChatMsg = {
            id: newId,
            mine: true,
            time: "Now",
            at: new Date().toISOString(),
            text,
          };
          set((cur) => {
            const existing = cur.roomMessages[roomId] ?? [];
            const nextMsgs = mergeMessagesById(existing, [newMsg]);
            return {
              roomMessages: { ...cur.roomMessages, [roomId]: nextMsgs },
              state: cur.state && cur.state.room === roomId ? { ...cur.state, chat: nextMsgs } : cur.state,
            };
          });
          return true;
        }
        const mode = liveStore.getState().byRoom[roomId] || (s.state?.room === roomId && s.state.busy) ? s.busySendMode : undefined;
        if (s.state?.thread?.room === roomId && mode !== "interrupt") {
          await client.steerThread(roomId, { text, files: [] });
        } else {
          await client.postTalk({ room: roomId, text, files: [], ...(mode ? { mode } : {}) });
        }
        await get().refreshRoomState(roomId);
        return true;
      },

      dropQuickReplies: (roomId, messageId) =>
        set((cur) => {
          const drop = (msgs: ChatMsg[]) => msgs.map((m) => (m.id === messageId ? { ...m, suggestedReplies: null } : m));
          return {
            roomMessages: { ...cur.roomMessages, [roomId]: drop(cur.roomMessages[roomId] ?? []) },
            state: cur.state && cur.state.room === roomId ? { ...cur.state, chat: drop(cur.state.chat) } : cur.state,
          };
        }),

      retryFailedSend: async (roomId, localId) => {
        const failed = (get().failedSends[roomId] ?? []).find((f) => f.localId === localId);
        if (!failed) return false;
        get().dismissFailedSend(roomId, localId);
        if (!client) {
          get().setDraft(roomId, failed.text);
          if (failed.replyTargets && failed.replyTargets.length > 0) {
            for (const target of failed.replyTargets) {
              get().addReplyTarget(roomId, target);
            }
          }
          return get().sendMessage(roomId, failed.mode);
        }
        try {
          const legacyQuote = failed.replyQuote ?? failed.quotes?.[0]?.excerpt;
          const legacyReplyTo = failed.replyTo ?? failed.quotes?.[0]?.messageId;
          if (get().state?.thread?.room === roomId && failed.mode !== "interrupt") {
            await client.steerThread(roomId, {
              text: failed.text,
              files: failed.files,
              ...(legacyReplyTo !== undefined ? { replyTo: legacyReplyTo } : {}),
              ...(legacyQuote !== undefined ? { replyQuote: legacyQuote } : {}),
              ...(failed.quotes && failed.quotes.length > 0 ? { quotes: failed.quotes } : {}),
            });
          } else {
            await client.postTalk({
              room: roomId,
              text: failed.text,
              files: failed.files,
              ...(legacyReplyTo !== undefined ? { replyTo: legacyReplyTo } : {}),
              ...(legacyQuote !== undefined ? { replyQuote: legacyQuote } : {}),
              ...(failed.quotes && failed.quotes.length > 0 ? { quotes: failed.quotes } : {}),
              ...(failed.mode !== undefined ? { mode: failed.mode } : {}),
            });
          }
          await get().refreshRoomState(roomId);
          return true;
        } catch (err) {
          const errMsg = err instanceof Error ? err.message : "Retry failed";
          set((cur) => ({
            failedSends: {
              ...cur.failedSends,
              [roomId]: [...(cur.failedSends[roomId] ?? []), { ...failed, error: errMsg }],
            },
          }));
          return false;
        }
      },

      dismissFailedSend: (roomId, localId) =>
        set((s) => ({
          failedSends: {
            ...s.failedSends,
            [roomId]: (s.failedSends[roomId] ?? []).filter((f) => f.localId !== localId),
          },
        })),

      interruptTurn: async (roomId) => {
        if (!client || get().connectionMode === "preview") {
          liveStore.getState().set(roomId, null);
          set((s) => ({
            liveTurn: null,
            state: s.state ? { ...s.state, busy: false, live: null } : s.state,
          }));
          return;
        }
        const reply = await client.applySettings({ room: roomId, interrupt: true });
        applyServerState(store, reply);
      },

      pinMessage: async (roomId, messageId) => {
        const s = get();
        const prevPinned = s.pinnedByRoom[roomId] ?? [];
        const prevMsgs = s.roomMessages[roomId] ?? [];
        const msg = prevMsgs.find((m) => m.id === messageId);
        if (!msg || msg.event) return;

        const optimisticEntry: PinnedMessage = {
          id: msg.id,
          mine: msg.mine,
          at: msg.at ?? new Date().toISOString(),
          pinnedAt: new Date().toISOString(),
          text: msg.text.replace(/\s+/g, " ").trim().slice(0, 160),
          file: msg.files?.[0] ?? null,
        };
        const nextPinned = [optimisticEntry, ...prevPinned.filter((p) => p.id !== messageId)];
        set((cur) => ({
          pinnedByRoom: { ...cur.pinnedByRoom, [roomId]: nextPinned },
          roomMessages: { ...cur.roomMessages, [roomId]: syncMessagePinFlags(cur.roomMessages[roomId] ?? [], nextPinned) },
        }));

        if (!client || s.connectionMode === "preview") return;
        try {
          const res = await client.pinMessage(messageId);
          set((cur) => ({
            pinnedByRoom: { ...cur.pinnedByRoom, [res.room]: res.pinned },
            roomMessages: {
              ...cur.roomMessages,
              [res.room]: syncMessagePinFlags(cur.roomMessages[res.room] ?? [], res.pinned),
            },
          }));
        } catch (err) {
          set((cur) => ({
            pinnedByRoom: { ...cur.pinnedByRoom, [roomId]: prevPinned },
            roomMessages: { ...cur.roomMessages, [roomId]: syncMessagePinFlags(cur.roomMessages[roomId] ?? [], prevPinned) },
          }));
          throw err;
        }
      },

      unpinMessage: async (roomId, messageId) => {
        const s = get();
        const prevPinned = s.pinnedByRoom[roomId] ?? [];
        const nextPinned = prevPinned.filter((p) => p.id !== messageId);
        set((cur) => ({
          pinnedByRoom: { ...cur.pinnedByRoom, [roomId]: nextPinned },
          roomMessages: { ...cur.roomMessages, [roomId]: syncMessagePinFlags(cur.roomMessages[roomId] ?? [], nextPinned) },
        }));

        if (!client || s.connectionMode === "preview") return;
        try {
          const res = await client.unpinMessage(messageId);
          set((cur) => ({
            pinnedByRoom: { ...cur.pinnedByRoom, [res.room]: res.pinned },
            roomMessages: {
              ...cur.roomMessages,
              [res.room]: syncMessagePinFlags(cur.roomMessages[res.room] ?? [], res.pinned),
            },
          }));
        } catch (err) {
          set((cur) => ({
            pinnedByRoom: { ...cur.pinnedByRoom, [roomId]: prevPinned },
            roomMessages: { ...cur.roomMessages, [roomId]: syncMessagePinFlags(cur.roomMessages[roomId] ?? [], prevPinned) },
          }));
          throw err;
        }
      },

      setBusySendMode: async (mode) => {
        const prev = get().busySendMode;
        set({ busySendMode: mode });
        if (!client || get().connectionMode === "preview") {
          set((s) => ({ state: s.state ? { ...s.state, busySendMode: mode } : s.state }));
          return;
        }
        try {
          const reply = await client.applySettings({ room: get().activeRoom, busySendMode: mode });
          applyServerState(store, reply);
        } catch (err) {
          set({ busySendMode: prev });
          throw err;
        }
      },

      setShowContextIndicator: async (show) => {
        const prev = get().showContextIndicator;
        set((s) => ({
          showContextIndicator: show,
          state: s.state ? { ...s.state, showContextIndicator: show } : s.state,
        }));
        if (!client || get().connectionMode === "preview") return;
        try {
          const reply = await client.applySettings({ room: get().activeRoom, showContextIndicator: show });
          applyServerState(store, reply);
        } catch (err) {
          set((s) => ({
            showContextIndicator: prev,
            state: s.state ? { ...s.state, showContextIndicator: prev } : s.state,
          }));
          throw err;
        }
      },

      applyRoomContextEvent: (event) => {
        const nextContext = event.context ?? null;
        set((s) => ({
          roomContextByRoom: { ...s.roomContextByRoom, [event.room]: nextContext },
          state: s.state && s.state.room === event.room ? { ...s.state, roomContext: nextContext } : s.state,
        }));
        const next = get();
        if (next.connectionMode !== "preview" && next.primaryUrl && next.state) {
          persistWorkspaceSnapshot(next.primaryUrl, next.state.room, next.state);
        }
      },

      cancelQueued: async (roomId, messageId) => {
        const prevQueued = get().queuedByRoom[roomId] ?? [];
        const nextQueued = prevQueued.filter((q) => q.id !== messageId);
        set((s) => ({
          queuedByRoom: { ...s.queuedByRoom, [roomId]: nextQueued },
        }));
        if (!client || get().connectionMode === "preview") return;
        try {
          const reply = await client.applySettings({ queueCancel: { room: roomId, message: messageId } });
          applyServerState(store, reply);
        } catch (err) {
          set((s) => ({ queuedByRoom: { ...s.queuedByRoom, [roomId]: prevQueued } }));
          throw err;
        }
      },

      editQueued: async (roomId, messageId, text) => {
        const prevQueued = get().queuedByRoom[roomId] ?? [];
        const nextQueued = prevQueued.map((q) =>
          q.id === messageId ? { ...q, text: queuedPreviewOf(text, [], []) || q.text, fullText: text } : q,
        );
        set((s) => ({ queuedByRoom: { ...s.queuedByRoom, [roomId]: nextQueued } }));
        if (!client || get().connectionMode === "preview") return;
        try {
          const reply = await client.applySettings({ queueEdit: { room: roomId, message: messageId, text } });
          applyServerState(store, reply);
        } catch (err) {
          set((s) => ({ queuedByRoom: { ...s.queuedByRoom, [roomId]: prevQueued } }));
          throw err;
        }
      },

      runQueuedNow: async (roomId, messageId) => {
        const prevQueued = get().queuedByRoom[roomId] ?? [];
        const item = prevQueued.find((q) => q.id === messageId);
        const nextQueued = prevQueued.filter((q) => q.id !== messageId);
        set((s) => ({
          queuedByRoom: { ...s.queuedByRoom, [roomId]: nextQueued },
        }));
        if (!client || get().connectionMode === "preview") {
          if (item) {
            liveStore.getState().set(roomId, {
              ...PREVIEW_LIVE_TURN,
              turn: (PREVIEW_LIVE_TURN.turn ?? 14) + 1,
              doing: `Running "${item.text.slice(0, 48)}" now`,
              text: `Switched immediately to your queued request: **${item.text}**`,
            });
          }
          return;
        }
        try {
          const reply = await client.applySettings({ queueRunNow: { room: roomId, message: messageId } });
          applyServerState(store, reply);
        } catch (err) {
          set((s) => ({ queuedByRoom: { ...s.queuedByRoom, [roomId]: prevQueued } }));
          throw err;
        }
      },

      openReport: async (title, url) => {
        reportAbort?.abort();
        const prevPane = get().reportPane;
        const widthPx = prevPane?.widthPx ?? 520;
        const expanded = prevPane?.expanded ?? false;

        if (url.startsWith("preview://")) {
          set({
            reportPane: {
              title,
              url,
              html: PREVIEW_REPORT_HTML,
              loading: false,
              error: null,
              widthPx,
              expanded,
            },
          });
          return;
        }

        const controller = new AbortController();
        reportAbort = controller;
        set({
          reportPane: { title, url, html: null, loading: true, error: null, widthPx, expanded },
        });
        try {
          const html = client
            ? await client.fetchText(url, controller.signal)
            : await (await fetch(url, { signal: controller.signal })).text();
          if (controller.signal.aborted) return;
          set((s) => (s.reportPane ? { reportPane: { ...s.reportPane, html, loading: false, error: null } } : s));
        } catch (err) {
          if (controller.signal.aborted) return;
          set((s) =>
            s.reportPane
              ? {
                  reportPane: {
                    ...s.reportPane,
                    loading: false,
                    error: err instanceof Error ? err.message : "Failed to load report",
                  },
                }
              : s,
          );
        }
      },

      closeReport: () => {
        reportAbort?.abort();
        reportAbort = null;
        set({ reportPane: null });
      },

      toggleReportExpanded: () => set((s) => (s.reportPane ? { reportPane: { ...s.reportPane, expanded: !s.reportPane.expanded } } : s)),

      setReportWidth: (widthPx) => set((s) => (s.reportPane ? { reportPane: { ...s.reportPane, widthPx } } : s)),

      openTrace: async (messageId) => {
        set({ traceDrawer: { messageId, trace: null, loading: true, error: null } });
        if (!client || get().connectionMode === "preview") {
          set({
            traceDrawer: {
              messageId,
              loading: false,
              error: null,
              trace: {
                message: messageId,
                summary: { steps: 3, files: 2, added: 64, removed: 8, commands: 1 },
                steps: [
                  {
                    id: "t1",
                    kind: "tool",
                    label: "Read src/api/client.ts",
                    status: "done",
                    detail: { files: [{ path: "src/api/client.ts", added: 42, removed: 4 }] },
                  },
                  {
                    id: "t2",
                    kind: "tool",
                    label: "Run pnpm test",
                    status: "done",
                    detail: { command: "pnpm --filter @opensecond/desktop test", exit: 0, output: "All tests passed." },
                  },
                ],
              },
            },
          });
          return;
        }
        try {
          const trace = await client.messageTrace(messageId);
          set({ traceDrawer: { messageId, trace, loading: false, error: null } });
        } catch (err) {
          set({
            traceDrawer: {
              messageId,
              trace: null,
              loading: false,
              error: err instanceof Error ? err.message : "Failed to load trace",
            },
          });
        }
      },

      closeTrace: () => set({ traceDrawer: null }),

      loadRuntimeDetails: async (roomId) => {
        if (!client || get().connectionMode === "preview") {
          set({ runtime: { target: PREVIEW_ROOM_TARGET, loading: false, error: null } });
          return;
        }
        set((s) => ({ runtime: { ...s.runtime, loading: true, error: null } }));
        try {
          set({ runtime: { target: await client.getRoomTarget(roomId), loading: false, error: null } });
        } catch (err) {
          set((s) => ({
            runtime: { ...s.runtime, loading: false, error: err instanceof Error ? err.message : "Failed to load runtime config" },
          }));
        }
      },

      setRoomTarget: async (roomId, change) => {
        if (!client || get().connectionMode === "preview") {
          const prevTarget = get().runtime.target ?? PREVIEW_ROOM_TARGET;
          const nextBadge =
            change.target === "auto" || change.target === null
              ? { label: "Server (auto)", online: true, own: false, machine: null, folder: null }
              : change.target
                ? {
                    label: change.target.machine,
                    machine: change.target.machine,
                    folder: change.target.cwd,
                    online: true,
                    own: true,
                  }
                : prevTarget.current;
          set((s) => ({
            runtime: {
              ...s.runtime,
              target: { ...prevTarget, target: change.target ?? "auto", current: nextBadge },
            },
            state: s.state ? { ...s.state, roomTarget: nextBadge } : s.state,
          }));
          return;
        }
        const target = await client.setRoomTarget(roomId, change);
        set((s) => ({ runtime: { ...s.runtime, target } }));
        await get().refreshRoomState(roomId);
      },

      loadRoomNotifications: async (roomId) => {
        const cur = get();
        const existing = cur.roomNotificationsByRoom[roomId] ?? cur.state?.rooms?.find((r) => r.id === roomId)?.notifications ?? null;
        if (!client || cur.connectionMode === "preview") {
          const normalized = normalizeRoomNotificationPrefs(existing);
          return {
            room: roomId,
            notifications: normalized,
            effectiveMode: effectiveNotificationMode(normalized),
            updatedAt: null,
          };
        }
        set((s) => ({ roomNotificationsLoading: { ...s.roomNotificationsLoading, [roomId]: true } }));
        try {
          const page = await client.getRoomNotifications(roomId);
          set((s) => applyRoomNotificationPrefsToState(s, roomId, page.notifications));
          return page;
        } finally {
          set((s) => ({ roomNotificationsLoading: { ...s.roomNotificationsLoading, [roomId]: false } }));
        }
      },

      updateRoomNotifications: async (roomId, patch) => {
        const cur = get();
        const existing = cur.roomNotificationsByRoom[roomId] ?? cur.state?.rooms?.find((r) => r.id === roomId)?.notifications ?? null;
        if (!client || cur.connectionMode === "preview") {
          const page = applyRoomNotificationPatchLocal(roomId, existing, patch);
          set((s) => applyRoomNotificationPrefsToState(s, roomId, page.notifications));
          return page;
        }
        const page = await client.patchRoomNotifications(roomId, patch);
        client.resetStateCache();
        set((s) => applyRoomNotificationPrefsToState(s, roomId, page.notifications));
        const next = get();
        if (next.primaryUrl && next.state) {
          persistWorkspaceSnapshot(next.primaryUrl, next.state.room, next.state);
        }
        return page;
      },

      applyRoomNotificationsEvent: (event) => {
        set((s) => applyRoomNotificationPrefsToState(s, event.room, event.notifications));
        const next = get();
        if (next.connectionMode !== "preview" && next.primaryUrl && next.state) {
          persistWorkspaceSnapshot(next.primaryUrl, next.state.room, next.state);
        }
      },

      applyTaskLiveEvent: (event) => {
        set((s) => {
          const nextById = { ...s.taskLiveById, [event.taskId]: event };
          const issues = s.state?.issues;
          if (!issues || !s.state) {
            return { taskLiveById: nextById, taskLiveSeq: s.taskLiveSeq + 1 };
          }
          const idx = issues.findIndex((iss) => iss.id === event.taskId);
          if (idx === -1) {
            return { taskLiveById: nextById, taskLiveSeq: s.taskLiveSeq + 1 };
          }
          const nextIssues = [...issues];
          nextIssues[idx] = applyTaskLiveOverlay(issues[idx]!, event);
          return {
            taskLiveById: nextById,
            taskLiveSeq: s.taskLiveSeq + 1,
            state: { ...s.state, issues: nextIssues },
          };
        });
        const next = get();
        if (next.connectionMode !== "preview" && next.primaryUrl && next.state) {
          persistWorkspaceSnapshot(next.primaryUrl, next.state.room, next.state);
        }
      },

      refreshPlugins: async () => {
        if (!client || get().connectionMode === "preview") return;
        const page = await client.getPlugins();
        set({ plugins: page.plugins, pluginsLoaded: true });
      },

      applyPluginEvent: (event) => {
        set((s) => {
          const next = [...s.pluginEvents, event];
          return {
            pluginEvents: next.length > MAX_PLUGIN_EVENTS ? next.slice(next.length - MAX_PLUGIN_EVENTS) : next,
          };
        });
      },

      setOnboardingState: (onboardingState) => set({ onboardingState }),

      setSpaces: (spaces) =>
        set((s) => ({
          spaces,
          spacesLoaded: true,
          activeSpaceId: s.activeSpaceId === 1 || spaces.some((sp) => sp.id === s.activeSpaceId) ? s.activeSpaceId : 1,
        })),

      setActiveSpaceId: (activeSpaceId) => set({ activeSpaceId }),

      refreshSpaces: async () => {
        if (!client || get().connectionMode === "preview") return get().spaces;
        try {
          const page = await client.listSpaces();
          if (!Array.isArray(page?.spaces)) return get().spaces;
          get().setSpaces(page.spaces);
          return page.spaces;
        } catch (err) {
          if (err instanceof ApiError && (err.status === 404 || err.status === 405)) {
            set({ spacesLoaded: true });
          }
          return get().spaces;
        }
      },

      createSpace: async (request) => {
        let created: SpaceView;
        if (!client || get().connectionMode === "preview") {
          const existing = get().spaces;
          const id = Math.max(1, ...existing.map((s) => s.id)) + 1;
          created = {
            id,
            name: request.name,
            kind: "shared",
            personal: false,
            slug: request.slug ?? null,
            description: request.description ?? null,
            accent: request.accent ?? null,
            defaultModel: request.defaultModel ?? null,
            home: null,
            createdAt: new Date().toISOString(),
          };
        } else {
          created = await client.createSpace(request);
        }
        set((s) => {
          const base = s.spaces.some((sp) => sp.personal)
            ? s.spaces
            : [
                {
                  id: 1,
                  name: "Personal",
                  kind: "personal",
                  personal: true,
                  createdAt: new Date().toISOString(),
                },
                ...s.spaces,
              ];
          return {
            spaces: [...base.filter((sp) => sp.id !== created.id), created],
            spacesLoaded: true,
            activeSpaceId: created.id,
          };
        });
        return created;
      },

      updateSpace: async (id, patch) => {
        let updated: SpaceView;
        if (!client || get().connectionMode === "preview") {
          const cur = get().spaces.find((s) => s.id === id);
          if (!cur) throw new Error("Space not found");
          updated = {
            ...cur,
            ...(patch.name != null ? { name: patch.name } : {}),
            ...(patch.slug !== undefined ? { slug: patch.slug || null } : {}),
            ...(patch.description !== undefined ? { description: patch.description || null } : {}),
            ...(patch.accent !== undefined ? { accent: patch.accent || null } : {}),
            ...(patch.defaultModel !== undefined ? { defaultModel: patch.defaultModel || null } : {}),
          };
        } else {
          updated = await client.patchSpace(id, patch);
        }
        set((s) => ({ spaces: s.spaces.map((sp) => (sp.id === id ? updated : sp)) }));
        return updated;
      },

      deleteSpace: async (id) => {
        if (client && get().connectionMode !== "preview") {
          await client.deleteSpace(id);
        }
        set((s) => ({
          spaces: s.spaces.filter((sp) => sp.id !== id),
          activeSpaceId: s.activeSpaceId === id ? 1 : s.activeSpaceId,
        }));
      },

      refreshConnections: async () => {
        if (!client || get().connectionMode === "preview") return get().connectionsCache;
        try {
          const page = await client.listConnections();
          if (!Array.isArray(page?.connections)) return get().connectionsCache;
          set((s) => ({ connectionsCache: page.connections, connectionsVersion: s.connectionsVersion + 1 }));
          return page.connections;
        } catch {
          return get().connectionsCache;
        }
      },

      bumpGoalsVersion: () => set((s) => ({ goalsVersion: s.goalsVersion + 1 })),

      applyOnboardingChanged: (event) => {
        set((s) => ({
          onboardingVersion: s.onboardingVersion + 1,
          lastOnboardingEvent: event,
          onboardingState: s.onboardingState
            ? {
                ...s.onboardingState,
                stage: event.stage,
                doneCount: event.doneCount,
                totalCount: event.totalCount,
                requiredDoneCount: event.requiredDoneCount,
                requiredTotalCount: event.requiredTotalCount,
                nextStepId: event.nextStepId ?? null,
                dismissed: event.dismissed,
                completed: event.completed,
              }
            : null,
        }));
      },

      appendRoomMessages: (roomId, messages) => {
        if (messages.length === 0) return;
        set((s) => {
          const merged = mergeMessagesById(s.roomMessages[roomId] ?? [], messages);
          return {
            roomMessages: { ...s.roomMessages, [roomId]: merged },
            state: s.state && s.state.room === roomId ? { ...s.state, chat: mergeMessagesById(s.state.chat, messages) } : s.state,
          };
        });
      },

      syncThemeToServer: async (change) => {
        if (!client || get().connectionMode === "preview") return null;
        const nextPage = await client.postTheme(change);
        if (nextPage?.choice) {
          lastSeenThemeAt = nextPage.choice.at ?? null;
          lastThemeSyncCallback?.(nextPage);
        }
        return nextPage;
      },

      dispose: () => {
        stopStreams();
        reportAbort?.abort();
        reportAbort = null;
        failoverCtrl?.stop();
        failoverCtrl = null;
        revokeAllAttachments(get().attachments);
        set({ attachments: {} });
      },
    };
  });

  liveStore.subscribe((nextLiveState) => {
    const room = store.getState().activeRoom;
    store.setState({
      liveState: nextLiveState,
      liveTurn: nextLiveState.byRoom[room] ?? null,
    });
  });

  if (options.demoMode === "live" || options.demoMode === "queue") {
    liveStore.getState().set(initialRoomId, PREVIEW_LIVE_TURN);
  }

  return store;
}
