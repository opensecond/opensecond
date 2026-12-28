import { parseDeepLink, routeKey, sameRoute, teammateImportCode } from "@/app/routes.ts";
import type { ChatMsg, PinnedMessage } from "@/api/types.ts";
import { initRoomSidebarForDemo, isRightSidebarDemo } from "@/features/chat/sidebar/roomSidebarStore.ts";
import { desktopPerf } from "../clientPerf.ts";
import { readRoomFromMirrorOrCache } from "../offlineCache.ts";
import {
  PREVIEW_LIVE_TURN,
  PREVIEW_MESSAGES_BY_ROOM,
  PREVIEW_PINNED_BY_ROOM,
  PREVIEW_QUEUED,
  PREVIEW_REPORT_HTML,
  buildPreviewState,
} from "../previewFixtures.ts";
import { isW1Demo, w1MessagesByRoom } from "../w1Fixtures.ts";
import { emptyEarlier, extractRoomNotificationsMap, revokeAllAttachments } from "./helpers.ts";
import { writeDeveloperMode, writeShowAllSidebarSections, writeSidebarOpen } from "./preferences.ts";
import { pruneStoreRooms } from "./roomMemoryLru.ts";
import type { WorkspaceGet, WorkspaceRuntime, WorkspaceSet, WorkspaceState, WorkspaceSyncController } from "./types.ts";

type NavigationSlice = Pick<
  WorkspaceState,
  | "openFileViewer"
  | "closeFileViewer"
  | "setFileViewerMode"
  | "setQuickNoteOpen"
  | "openTeammateImport"
  | "closeTeammateImport"
  | "openTaskLauncher"
  | "setHutStatus"
  | "setSidebarOpen"
  | "toggleSidebar"
  | "setSidebarWidth"
  | "setShowAllSidebarSections"
  | "setDeveloperMode"
  | "setSpotlightOpen"
  | "setRuntimePopoverOpen"
  | "navigate"
  | "replaceRoute"
  | "goBack"
  | "closeSettings"
  | "handleDeepLink"
  | "selectRoom"
  | "enablePreviewDemo"
>;

export function createNavigationSlice(
  rt: WorkspaceRuntime,
  set: WorkspaceSet,
  get: WorkspaceGet,
  sync: WorkspaceSyncController,
): NavigationSlice {
  return {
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
      const enteringCount = switching ? (targetRoom?.unread ?? 0) : 0;
      const roomSpace = targetRoom?.space;
      const syncSpace = roomSpace != null && prev.spaces.some((s) => s.id === roomSpace && s.kind !== "agent") ? roomSpace : undefined;
      set((s) => {
        const liveState = rt.liveStore.getState();
        const pruned =
          prev.connectionMode === "preview"
            ? null
            : pruneStoreRooms(rt, s, s.roomMessages, s.roomHasEarlier, s.pinnedByRoom, roomId, roomId);
        const clearedUnreadState =
          prev.connectionMode !== "preview" && s.state?.rooms?.some((r) => r.id === roomId && (r.unread ?? 0) > 0)
            ? { ...s.state, rooms: s.state.rooms.map((r) => (r.id === roomId ? { ...r, unread: 0 } : r)) }
            : s.state;
        return {
          activeRoom: roomId,
          ...(switching ? { enteringRoomUnread: enteringCount > 0 ? { roomId, count: enteringCount } : null } : {}),
          route: { kind: "room", roomId },
          liveTurn: liveState.byRoom[roomId] ?? null,
          ...(clearedUnreadState !== s.state ? { state: clearedUnreadState } : {}),
          ...(syncSpace !== undefined ? { activeSpaceId: syncSpace } : {}),
          ...pruned,
        };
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

      if (rt.client && switching) {
        const primaryForCache = get().primaryUrl;
        const hasCachedMessages = (get().roomMessages[roomId]?.length ?? 0) > 0;
        if (syncSpace !== undefined && syncSpace !== prev.activeSpaceId) {
          sync.preloadTopRooms({ spaceId: syncSpace }).catch(() => undefined);
        }
        rt.client.markSeen(roomId).catch(() => undefined);
        const startedAt = Date.now();
        const refreshDone = get().refreshRoomState(roomId);
        const recordNet = () =>
          refreshDone.then(
            () => {
              desktopPerf.recordSpan("room_switch_network", Date.now() - startedAt, { roomId });
            },
            () => {
              desktopPerf.recordSpan("room_switch_network", Date.now() - startedAt, { roomId, ok: false });
            },
          );
        if (hasCachedMessages) {
          desktopPerf.recordSpan("room_switch_mirror", 0, { roomId, hit: "memory" });
          refreshDone.catch(() => undefined);
        } else if (primaryForCache) {
          const myConnectGen = rt.connectGeneration;
          readRoomFromMirrorOrCache(primaryForCache, roomId)
            .then((cachedRoom) => {
              if (cachedRoom.messages.length > 0) {
                desktopPerf.recordSpan("room_switch_mirror", Date.now() - startedAt, { roomId, hit: cachedRoom.source });
                if (myConnectGen !== rt.connectGeneration) return undefined;
                const cur = get();
                if (cur.primaryUrl !== primaryForCache || (cur.roomMessages[roomId]?.length ?? 0) > 0) return undefined;
                set((s) =>
                  pruneStoreRooms(
                    rt,
                    s,
                    { ...s.roomMessages, [roomId]: cachedRoom.messages },
                    cachedRoom.hasEarlier !== undefined ? { ...s.roomHasEarlier, [roomId]: cachedRoom.hasEarlier } : s.roomHasEarlier,
                    cachedRoom.pinned ? { ...s.pinnedByRoom, [roomId]: cachedRoom.pinned } : s.pinnedByRoom,
                    roomId,
                  ),
                );
                return undefined;
              }
              return recordNet();
            })
            .catch(() => recordNet())
            .catch(() => undefined);
          refreshDone.catch(() => undefined);
        } else {
          recordNet().catch(() => undefined);
        }
        sync.focusLiveRoom(roomId);
      }
    },

    enablePreviewDemo: (demoMode = null) => {
      sync.stopStreams();
      rt.netCleanup?.();
      rt.netCleanup = null;
      rt.failoverCtrl?.stop();
      rt.failoverCtrl = null;
      rt.client = null;
      rt.previewHistoryPage = 0;
      rt.roomLruOrder = [];
      revokeAllAttachments(get().attachments);
      if (isRightSidebarDemo(demoMode)) {
        initRoomSidebarForDemo(demoMode, 1);
      }
      const preview = buildPreviewState(1, demoMode);
      if (demoMode === "live" || demoMode === "queue") {
        rt.liveStore.getState().set(1, PREVIEW_LIVE_TURN);
      } else {
        rt.liveStore.getState().set(1, null);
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
        enteringRoomUnread: null,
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
                title: "Electron + Rust Runtime Profile",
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
  };
}
