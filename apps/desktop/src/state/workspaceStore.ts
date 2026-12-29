import { createDraftsStore } from "@opensecond/client-sync/draftsStore";
import { createStore, type StoreApi } from "zustand/vanilla";
import { w1DemoAppsCount } from "@/features/connections/w1AppsDemo.ts";
import { initRoomSidebarForDemo, isRightSidebarDemo } from "@/features/chat/sidebar/roomSidebarStore.ts";
import { PREVIEW_SAMPLE_FILES } from "@/features/phase4PreviewData.ts";
import { createLiveStore } from "./liveStore.ts";
import {
  PREVIEW_FOCUS_PLUGIN,
  PREVIEW_LIVE_TURN,
  PREVIEW_QUEUED,
  PREVIEW_REPORT_HTML,
  PREVIEW_ROOM_TARGET,
  buildPreviewState,
} from "./previewFixtures.ts";
import { W1_OWNER_NAME, w1Evening, w1Spaces } from "./w1Fixtures.ts";
import { createChatActionsSlice } from "./workspaceStore/chatActionsSlice.ts";
import { createComposerSlice } from "./workspaceStore/composerSlice.ts";
import { createConnectionSlice } from "./workspaceStore/connectionSlice.ts";
import { createDomainsSlice } from "./workspaceStore/domainsSlice.ts";
import { buildInitialPreviewRooms, emptyEarlier, extractRoomNotificationsMap } from "./workspaceStore/helpers.ts";
import { createInspectorsSlice } from "./workspaceStore/inspectorsSlice.ts";
import { createNavigationSlice } from "./workspaceStore/navigationSlice.ts";
import { readDeveloperMode, readShowAllSidebarSections, readSidebarOpen } from "./workspaceStore/preferences.ts";
import { createSyncController } from "./workspaceStore/sync.ts";
import type { CreateWorkspaceStoreOptions, OpenReportState, WorkspaceRuntime, WorkspaceState } from "./workspaceStore/types.ts";

export { createLocalImagePreviewUrl, resolveAttachmentMimeType, revokePreviewUrl } from "./workspaceStore/helpers.ts";
export { SIDEBAR_RAIL_BREAKPOINT_PX, readDeveloperMode, readSidebarOpen } from "./workspaceStore/preferences.ts";
export type {
  ComposerAttachment,
  ConnectionMode,
  CreateWorkspaceStoreOptions,
  FailedOutgoing,
  OpenFileViewerState,
  OpenReportState,
  ReplyTarget,
  TaskLauncherState,
  TraceDrawerState,
  WorkspaceRuntimeData,
  WorkspaceState,
} from "./workspaceStore/types.ts";

export function createWorkspaceStore(options: CreateWorkspaceStoreOptions = {}): StoreApi<WorkspaceState> {
  const liveStore = createLiveStore();
  const draftsCore = createDraftsStore();
  const rt: WorkspaceRuntime = {
    options,
    liveStore,
    draftsCore,
    client: null,
    failoverCtrl: null,
    netCleanup: null,
    sseAbort: null,
    homeSseAbort: null,
    homeStreamId: null,
    homeStreamSupported: true,
    homeStreamClient: null,
    homeLastSeq: 0,
    homeFocusSyncSeq: 0,
    homeFocusRoom: null,
    deltaSync: null,
    deltaSyncLoadPromise: null,
    connSseAbort: null,
    reportAbort: null,
    prefetchAbort: null,
    pollTimer: null,
    previewHistoryPage: 0,
    notifiedMsgIds: new Set<number>(),
    seenNeedTaskIds: new Set<number>(),
    seenApprovalIds: new Set<number>(),
    hasBaselineState: false,
    connectGeneration: 0,
    liveStateArrived: false,
    roomRefreshSeq: new Map<number, number>(),
    reconciledRoomWatermarks: new Map<number, string>(),
    roomLruOrder: [],
    nextOptimisticId: -1,
    optimisticMeta: new Map(),
    autoRetryInFlight: false,
    lastThemeSyncCallback: options.onThemeSync ?? null,
    lastSeenThemeAt: null,
    initialThemeFetchInFlight: false,
  };

  const initialRoomId = options.initialRoute?.kind === "room" ? options.initialRoute.roomId : 1;
  if (isRightSidebarDemo(options.demoMode)) {
    initRoomSidebarForDemo(options.demoMode, initialRoomId);
  }
  const initialPreview = buildPreviewState(initialRoomId, options.demoMode ?? null);

  const initialReportPane: OpenReportState | null =
    options.demoMode === "report"
      ? {
          title: "Electron + Rust Runtime Profile",
          url: "preview://runtime-profile.html",
          html: PREVIEW_REPORT_HTML,
          loading: false,
          error: null,
          widthPx: 480,
          expanded: false,
        }
      : null;

  const store = createStore<WorkspaceState>((set, get) => {
    const sync = createSyncController(rt, set, get);
    const { initialPinned, initialMsgs, w1 } = buildInitialPreviewRooms(options.demoMode, initialRoomId, initialPreview.chat);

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
      enteringRoomUnread: null,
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
      opsOutboxByMessage: {},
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

      ...createNavigationSlice(rt, set, get, sync),
      ...createConnectionSlice(rt, set, get, sync),
      ...createComposerSlice(rt, set, get),
      ...createChatActionsSlice(rt, set, get, sync),
      ...createInspectorsSlice(rt, set, get),
      ...createDomainsSlice(rt, set, get, sync),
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
