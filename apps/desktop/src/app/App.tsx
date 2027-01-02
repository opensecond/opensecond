import { Suspense, lazy, useCallback, useEffect, useMemo, useState } from "react";
import { OpenSecondApiClient } from "@/api/client.ts";
import { ThemeProvider, ToastProvider, useTheme, type Appearance, type ColorScheme } from "@/design-system/index.ts";
import { AppLockOverlay } from "@/features/lock/LockScreen.tsx";
import { PREVIEW_SAMPLE_FILES } from "@/features/phase4PreviewData.ts";
import { listSidebarRooms } from "@/features/shell/sidebarRooms.ts";
import { getDesktopBridge } from "@/platform/bridge.ts";
import type { PlatformInfo, SessionTokens } from "@/shared/ipc.ts";
import { WorkspaceStoreProvider, useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { CALENDAR_PAGE_ROUTE_ID, isCalendarPluginEnabled, navigateToCalendarRoute } from "@/plugins/calendar/index.ts";
import { DIARY_PAGE_ROUTE_ID, isDiaryPluginEnabled, navigateToDiaryRoute } from "@/plugins/diary/index.ts";
import { isOnboardingExtensionRoute, navigateToOnboardingRoute } from "@/plugins/onboarding/onboardingRouteIds.ts";
import { navigateToTasksRoute, TASKS_ROUTE_IDS } from "@/plugins/tasks/tasksRouteIds.ts";
import { parseDeepLink, type DesktopRoute } from "./routes.ts";
import { startupServerOrder } from "./startupServers.ts";
import { TitleBar, type AppRoute } from "./TitleBar.tsx";
import { WorkspaceShell } from "./WorkspaceShell.tsx";

// Dev-only: production builds drop the gallery chunk entirely.
const LazyDesignSystemGallery = import.meta.env.DEV
  ? lazy(() => import("@/features/gallery/DesignSystemGallery.tsx").then((m) => ({ default: m.DesignSystemGallery })))
  : null;
const LazyConnectScreen = lazy(() => import("./ConnectScreen.tsx").then((m) => ({ default: m.ConnectScreen })));
const LazyPluginRouteView = lazy(() => import("@/plugins/PluginRouteView.tsx").then((m) => ({ default: m.PluginRouteView })));

const ONBOARDING_DEMO_STAGES = ["welcome", "home", "think", "teammates", "apps"] as const;

interface StartupParams {
  view: AppRoute;
  roomId: number;
  appearance?: Appearance;
  reducedMotion: boolean | null;
  demoMode: string | null;
  routeOverride?: DesktopRoute;
  pendingRouteDeepLink?: string;
  openFileViewer: boolean;
}

function readStartupParams(): StartupParams {
  if (typeof window === "undefined") {
    return { view: "workspace", roomId: 1, reducedMotion: null, demoMode: null, openFileViewer: false };
  }
  const params = new URLSearchParams(window.location.search);
  const rawView = params.get("view");
  const view: AppRoute = rawView === "gallery" || rawView === "connect" || rawView === "workspace" ? rawView : "workspace";

  const rawRoom = params.get("room");
  const parsedRoom = rawRoom ? Number.parseInt(rawRoom, 10) : 1;
  const roomId = Number.isFinite(parsedRoom) && parsedRoom > 0 ? parsedRoom : 1;

  const rawTheme = params.get("theme");
  const appearance: Appearance | undefined = rawTheme === "dark" || rawTheme === "light" || rawTheme === "system" ? rawTheme : undefined;

  const rawMotion = params.get("reducedMotion");
  const reducedMotion = rawMotion === "1" || rawMotion === "true" ? true : rawMotion === "0" || rawMotion === "false" ? false : null;
  const demoMode = params.get("demo");

  const rawRoute = params.get("route")?.trim() ?? "";
  const idParam = params.get("id")?.trim() ?? "";
  const paneParam = params.get("pane")?.trim() ?? "";
  const openFileViewer = rawRoute === "fileviewer" || demoMode === "fileviewer";
  let routeOverride: DesktopRoute | undefined;
  let pendingRouteDeepLink: string | undefined;
  if (rawRoute && rawRoute !== "fileviewer") {
    const host = rawRoute === "room" ? "chat" : rawRoute;
    const suffix = idParam ? `/${encodeURIComponent(idParam)}` : paneParam ? `/${encodeURIComponent(paneParam)}` : "";
    const url = `opensecond://${encodeURIComponent(host)}${suffix}`;
    routeOverride = parseDeepLink(url)?.route;
    if (!routeOverride) pendingRouteDeepLink = url;
  }

  return { view, roomId, appearance, reducedMotion, demoMode, routeOverride, pendingRouteDeepLink, openFileViewer };
}

function topRouteFromDesktopRoute(route: DesktopRoute): AppRoute {
  if (route.kind === "gallery") return "gallery";
  if (route.kind === "connect") return "connect";
  return "workspace";
}

function AppInner({ startup }: { startup: StartupParams }) {
  const bridge = useMemo(() => getDesktopBridge(), []);
  const { applyServerThemePage } = useTheme();
  const store = useWorkspaceStoreApi();

  const route = useWorkspace((s) => s.route);
  const state = useWorkspace((s) => s.state);
  const emberName = state?.emberName?.name ?? null;
  const sidebarOpen = useWorkspace((s) => s.sidebarOpen);
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const hutStatus = useWorkspace((s) => s.hutStatus);

  const [platform, setPlatform] = useState<PlatformInfo>({
    platform: "linux",
    arch: "x64",
    isElectron: false,
    appVersion: "0.1.0",
    isMaximized: false,
    devToolsEnabled: false,
  });
  const [platformResolved, setPlatformResolved] = useState(false);

  const devToolsEnabled = LazyDesignSystemGallery !== null && Boolean(platform.devToolsEnabled || !platform.isElectron);

  useEffect(() => {
    let active = true;
    let handledDeepLink = false;

    const pendingDeepLinkPromise = bridge.deepLink
      .getPending()
      .then((pending) => {
        if (pending && active && store.getState().handleDeepLink(pending)) {
          handledDeepLink = true;
        }
      })
      .catch(() => undefined);

    const bootstrapSession = async (info: PlatformInfo) => {
      let hut = null;
      try {
        hut = await bridge.hut.status();
        if (active) store.getState().setHutStatus(hut);
      } catch {
        hut = null;
      }

      if (
        !active ||
        startup.demoMode ||
        startup.openFileViewer ||
        startup.routeOverride ||
        startup.pendingRouteDeepLink ||
        startup.view !== "workspace"
      ) {
        return;
      }

      // Allow Playwright / browser live verification harness to provide session credentials via sessionStorage.
      if (!info.isElectron && typeof window !== "undefined") {
        try {
          const seeded = window.sessionStorage.getItem("opensecond.e2e.session");
          if (seeded) {
            const parsed = JSON.parse(seeded) as SessionTokens;
            if (parsed.serverUrl && parsed.accessToken) {
              await store.getState().connect({
                primaryUrl: parsed.serverUrl,
                accessToken: parsed.accessToken,
                session: parsed,
                onThemePage: applyServerThemePage,
              });
              return;
            }
          }
        } catch {
          // Ignore malformed browser session seed
        }
        return;
      }

      try {
        const savedUrls = await bridge.credentials.listServers();
        const lastServer = await (bridge.credentials.getLastServer?.() ?? Promise.resolve(null)).catch(() => null);
        const candidateUrls = startupServerOrder(lastServer, hut?.url, savedUrls);
        for (const url of candidateUrls) {
          const saved = await bridge.credentials.getSession(url).catch(() => null);
          if (saved && saved.accessToken) {
            await store.getState().connect({
              primaryUrl: saved.serverUrl,
              accessToken: saved.accessToken,
              session: saved,
              onThemePage: applyServerThemePage,
            });
            return;
          }
        }
      } catch {
        // Fall through to hut auto-pair or onboarding
      }

      if (hut?.running && hut.url) {
        try {
          const pair = await bridge.hut.pairCode();
          const tempClient = new OpenSecondApiClient({ baseUrl: hut.url });
          const paired = await tempClient.pair({ code: pair.code, name: "OpenSecond Desktop" });
          if (!paired.access) throw new Error("Pairing did not return an access token.");
          const session: SessionTokens = {
            serverUrl: hut.url,
            accessToken: paired.access,
            ...(paired.refresh ? { refreshToken: paired.refresh } : {}),
            ...(paired.device ? { deviceId: paired.device } : {}),
          };
          await bridge.credentials.setSession(session);
          await store.getState().connect({
            primaryUrl: hut.url,
            accessToken: session.accessToken,
            session,
            onThemePage: applyServerThemePage,
          });
          return;
        } catch {
          // Fall through to onboarding when auto-pairing is unavailable
        }
      }

      await pendingDeepLinkPromise;
      if (active && !handledDeepLink) {
        await import("@/plugins/kernel.ts").catch(() => undefined);
        if (!active) return;
        if (!navigateToOnboardingRoute(store.getState().navigate)) {
          store.getState().navigate({ kind: "connect" });
        }
      }
    };

    bridge.platform
      .getInfo()
      .then((info) => {
        if (!active) return;
        setPlatform(info);
        setPlatformResolved(true);
        bootstrapSession(info).catch(() => undefined);
      })
      .catch(() => {
        if (active) setPlatformResolved(true);
      });

    if (startup.pendingRouteDeepLink) {
      import("@/plugins/kernel.ts")
        .then(() => {
          if (active && startup.pendingRouteDeepLink) {
            store.getState().handleDeepLink(startup.pendingRouteDeepLink);
          }
        })
        .catch(() => undefined);
    }

    if (startup.openFileViewer && PREVIEW_SAMPLE_FILES[0]) {
      store.getState().openFileViewer(PREVIEW_SAMPLE_FILES[0], "modal");
    }

    const unsubMax = bridge.window.onMaximizedChange((isMaximized) => {
      setPlatform((prev) => ({ ...prev, isMaximized }));
    });
    const unsubDeepLink = bridge.deepLink.onOpen((url) => {
      if (store.getState().handleDeepLink(url)) {
        handledDeepLink = true;
      }
    });
    const unsubMenu = bridge.menu.onAction((action) => {
      const st = store.getState();
      switch (action.kind) {
        case "about":
          st.navigate({ kind: "settings", pane: "updates" });
          break;
        case "checkUpdates":
          st.navigate({ kind: "settings", pane: "updates" });
          bridge.updater.checkNow().catch(() => undefined);
          break;
        case "settings":
          st.navigate({ kind: "settings" });
          break;
        case "lockApp":
          bridge.lock.lockNow().catch(() => undefined);
          break;
        case "newWindow":
          st.selectRoom(1);
          break;
        case "quickNote":
          if (isDiaryPluginEnabled()) st.setQuickNoteOpen(true);
          break;
        case "diary":
          navigateToDiaryRoute(st.navigate, DIARY_PAGE_ROUTE_ID);
          break;
        case "calendar":
          navigateToCalendarRoute(st.navigate, CALENDAR_PAGE_ROUTE_ID);
          break;
        case "toggleSidebar":
          st.toggleSidebar();
          break;
        case "room0":
          st.selectRoom(1);
          break;
        case "needs":
          navigateToTasksRoute(st.navigate, TASKS_ROUTE_IDS.needsYou);
          break;
        case "tasks":
          navigateToTasksRoute(st.navigate, TASKS_ROUTE_IDS.tasks);
          break;
        case "machines":
          st.navigate({ kind: "machines" });
          break;
        case "back":
          st.goBack();
          break;
        case "spotlight":
          st.setSpotlightOpen(true);
          break;
        case "taskMainAction":
        case "taskNotNow":
        case "taskArchive":
          window.dispatchEvent(new CustomEvent("opensecond:task-shortcut", { detail: { kind: action.kind } }));
          break;
        case "closeTab":
          bridge.window.close().catch(() => undefined);
          break;
        default:
          break;
      }
    });
    return () => {
      active = false;
      unsubMax();
      unsubDeepLink();
      unsubMenu();
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps -- root startup executes once on mount
  }, [bridge, startup.demoMode, startup.openFileViewer, startup.routeOverride, startup.view, store]);

  // Synchronize native Dock / Taskbar badge count with waiting items and unread rooms.
  useEffect(() => {
    if (connectionMode === "preview") {
      bridge.shell.setBadge(0).catch(() => undefined);
      return;
    }
    const unreadRooms = (state?.rooms ?? []).reduce((sum, r) => sum + (r.unread ?? 0), 0);
    const pendingApprovals = (state?.approvals ?? []).filter((a) => a.state === "pending").length;
    const total = Math.max(state?.needs?.total ?? 0, pendingApprovals) + unreadRooms;
    bridge.shell.setBadge(total).catch(() => undefined);
  }, [bridge, connectionMode, state?.approvals, state?.needs, state?.rooms]);

  useEffect(() => {
    bridge.menu.syncState({ sidebarOpen, emberName }).catch(() => undefined);
  }, [bridge, emberName, sidebarOpen]);

  // Never expose Design System Gallery outside explicit dev-tools / Vite dev sessions.
  useEffect(() => {
    if (platformResolved && !devToolsEnabled && route.kind === "gallery") {
      store.getState().navigate({ kind: "room", roomId: store.getState().activeRoom });
    }
  }, [devToolsEnabled, platformResolved, route.kind, store]);

  const isMac = platform.platform === "darwin";

  // Global desktop keyboard shortcuts.
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      const mod = isMac ? e.metaKey && !e.ctrlKey : e.ctrlKey && !e.metaKey;
      const lower = e.key.toLowerCase();

      // Sidebar open / 52px rail: Cmd/Ctrl+\ (primary), Cmd/Ctrl+B fallback, plus earlier Ctrl+Cmd+S / Ctrl+Shift+S
      const toggleSidebar =
        (mod && !e.shiftKey && !e.altKey && (e.key === "\\" || e.code === "Backslash" || lower === "b")) ||
        (isMac ? e.ctrlKey && e.metaKey && lower === "s" : e.ctrlKey && e.shiftKey && lower === "s");
      if (toggleSidebar) {
        e.preventDefault();
        store.getState().toggleSidebar();
        return;
      }

      // Spotlight: Cmd/Ctrl+K
      if (mod && !e.shiftKey && lower === "k") {
        e.preventDefault();
        const cur = store.getState().spotlightOpen;
        store.getState().setSpotlightOpen(!cur);
        return;
      }

      // Expand/Restore HTML report panel: Cmd/Ctrl+Shift+Enter
      if (mod && e.shiftKey && e.key === "Enter" && store.getState().reportPane) {
        e.preventDefault();
        store.getState().toggleReportExpanded();
        return;
      }

      // Runtime popover: Cmd/Ctrl+.
      if (mod && e.key === ".") {
        e.preventDefault();
        store.getState().setRuntimePopoverOpen(!store.getState().runtimePopoverOpen);
        return;
      }

      // Settings: Cmd/Ctrl+,
      if (mod && e.key === ",") {
        e.preventDefault();
        store.getState().navigate({ kind: "settings" });
        return;
      }

      // Back: Cmd/Ctrl+[
      if (mod && e.key === "[") {
        e.preventDefault();
        store.getState().goBack();
        return;
      }

      // Quick Capture & Workspace shortcuts
      if (mod && e.shiftKey && !e.altKey) {
        if (lower === "n") {
          if (isDiaryPluginEnabled()) {
            e.preventDefault();
            store.getState().setQuickNoteOpen(!store.getState().quickNoteOpen);
          }
          return;
        }
        if (lower === "d") {
          if (isDiaryPluginEnabled()) {
            e.preventDefault();
            navigateToDiaryRoute(store.getState().navigate, DIARY_PAGE_ROUTE_ID);
          }
          return;
        }
        if (lower === "y") {
          if (isCalendarPluginEnabled()) {
            e.preventDefault();
            navigateToCalendarRoute(store.getState().navigate, CALENDAR_PAGE_ROUTE_ID);
          }
          return;
        }
        if (lower === "t") {
          e.preventDefault();
          navigateToTasksRoute(store.getState().navigate, TASKS_ROUTE_IDS.tasks);
          return;
        }
      }

      // Windows/Linux fullscreen toggle: F11
      if (!isMac && e.key === "F11") {
        e.preventDefault();
        if (typeof document !== "undefined") {
          if (document.fullscreenElement) {
            document.exitFullscreen().catch(() => undefined);
          } else {
            document.documentElement.requestFullscreen().catch(() => undefined);
          }
        }
        return;
      }

      // Room quick-switch: Cmd/Ctrl+0 (OpenSecond Main) or Cmd/Ctrl+1..9 (regular rooms, excluding external agents)
      if (mod && !e.shiftKey && !e.altKey && /^[0-9]$/.test(e.key)) {
        e.preventDefault();
        const digit = Number.parseInt(e.key, 10);
        const st = store.getState().state;
        const { mainRoom, regularRooms } = listSidebarRooms(st?.rooms ?? [], st?.agents);
        if (digit === 0) {
          store.getState().selectRoom(mainRoom?.id ?? 1);
          return;
        }
        const picked = regularRooms[digit - 1];
        if (picked) store.getState().selectRoom(picked.id);
        return;
      }

      // Layered Escape: Quick Note -> File Viewer -> Spotlight -> Runtime Popover -> Trace Drawer -> Expanded Report -> Report Panel
      if (e.key === "Escape") {
        const st = store.getState();
        if (st.quickNoteOpen) {
          st.setQuickNoteOpen(false);
        } else if (st.fileViewer) {
          st.closeFileViewer();
        } else if (st.spotlightOpen) {
          st.setSpotlightOpen(false);
        } else if (st.runtimePopoverOpen) {
          st.setRuntimePopoverOpen(false);
        } else if (st.traceDrawer) {
          st.closeTrace();
        } else if (st.reportPane?.expanded) {
          st.toggleReportExpanded();
        } else if (st.reportPane) {
          st.closeReport();
        }
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [isMac, store]);

  const topRoute: AppRoute = topRouteFromDesktopRoute(route);

  const handleTopRouteChange = (next: AppRoute) => {
    if (next === "gallery") store.getState().navigate({ kind: "gallery" });
    else if (next === "connect") store.getState().navigate({ kind: "connect" });
    else store.getState().navigate({ kind: "room", roomId: store.getState().activeRoom });
  };

  const handleStartHut = async () => {
    const next = await bridge.hut.start();
    store.getState().setHutStatus(next);
    return next;
  };

  const handleStopHut = async () => {
    const next = await bridge.hut.stop();
    store.getState().setHutStatus(next);
    return next;
  };

  const handleSaveSession = (tokens: SessionTokens) => bridge.credentials.setSession(tokens);
  const handleMintCode = async () => (await bridge.hut.pairCode()).code;
  const handleOpenExternal = (href: string) => {
    bridge.shell.openExternal(href).catch(() => undefined);
  };

  const isOnboarding = isOnboardingExtensionRoute(route);

  // Onboarding fills the window: no workspace (or its preview rooms) behind Day-0.
  const isStandaloneRoute = route.kind === "connect" || isOnboarding || (route.kind === "gallery" && devToolsEnabled);

  // On macOS the setup header is the window's top bar (the traffic lights sit in its inset), as on the canvas.
  const onboardingOwnsChrome = isOnboarding && platform.isElectron && platform.platform === "darwin";
  // The browser preview can open setup on a later step: `?route=onboarding&demo=setup-teammates`.
  const onboardingDemoStage = ONBOARDING_DEMO_STAGES.find((s) => startup.demoMode === `setup-${s}`);
  const onboardingParams = useMemo(() => {
    const base = route.kind === "extension" ? route.params : undefined;
    const merged: Record<string, string> = {
      ...(base ?? {}),
      ...(onboardingOwnsChrome ? { windowChrome: "1" } : {}),
      ...(onboardingDemoStage ? { stage: onboardingDemoStage } : {}),
    };
    return Object.keys(merged).length > 0 ? merged : undefined;
  }, [onboardingDemoStage, onboardingOwnsChrome, route]);

  useEffect(() => {
    if (!isOnboarding) return;
    import("@/plugins/kernel.ts").catch(() => undefined);
  }, [isOnboarding]);

  useEffect(() => {
    if (!platform.isElectron || platform.platform !== "darwin") return;
    // The setup header is 72px tall; everywhere else the window's own 36px strip holds the traffic lights.
    bridge.window.setTitleBarHeight(onboardingOwnsChrome ? 72 : 36).catch(() => undefined);
  }, [bridge, onboardingOwnsChrome, platform.isElectron, platform.platform]);

  return (
    <div
      data-windows-overlay={platform.isElectron && platform.platform === "win32" ? "" : undefined}
      className="flex h-screen w-screen flex-col overflow-hidden bg-[var(--eh-bg)] text-[var(--eh-text)]"
    >
      {isStandaloneRoute && !onboardingOwnsChrome && (
        <TitleBar
          route={topRoute}
          onRouteChange={handleTopRouteChange}
          canGoBack={!isOnboarding}
          onThemeChange={(appearance) => {
            store
              .getState()
              .syncThemeToServer({ appearance })
              .catch(() => undefined);
          }}
          platform={platform}
          onMinimize={() => {
            bridge.window.minimize().catch(() => undefined);
          }}
          onToggleMaximize={() => {
            bridge.window.toggleMaximize().catch(() => undefined);
          }}
          onClose={() => {
            bridge.window.close().catch(() => undefined);
          }}
        />
      )}

      {isStandaloneRoute && (
        <Suspense
          fallback={
            <div className="flex flex-1 items-center justify-center bg-[var(--eh-bg)] p-8 text-list text-[var(--eh-text-muted)]">
              Loading…
            </div>
          }
        >
          {route.kind === "gallery" && devToolsEnabled && LazyDesignSystemGallery && <LazyDesignSystemGallery />}
          {isOnboarding && route.kind === "extension" && <LazyPluginRouteView routeId={route.routeId} params={onboardingParams} />}
          {route.kind === "connect" && (
            <LazyConnectScreen
              initialServerUrl={hutStatus?.url ?? "http://127.0.0.1:18990"}
              hutStatus={hutStatus}
              onStartHut={handleStartHut}
              onStopHut={handleStopHut}
              onMintLocalPairCode={handleMintCode}
              onSaveSession={handleSaveSession}
              onStartOnboarding={() => {
                import("@/plugins/kernel.ts")
                  .then(() => {
                    if (!navigateToOnboardingRoute(store.getState().navigate)) {
                      store.getState().navigate({ kind: "room", roomId: 1 });
                    }
                  })
                  .catch(() => undefined);
              }}
              onConnected={(url, nextSession) => {
                store
                  .getState()
                  .connect({
                    primaryUrl: url,
                    accessToken: nextSession?.accessToken ?? null,
                    session: nextSession,
                    onThemePage: applyServerThemePage,
                  })
                  .catch(() => undefined);
                store.getState().navigate({ kind: "room", roomId: 1 });
              }}
              onNavigateRoute={handleTopRouteChange}
            />
          )}
        </Suspense>
      )}

      {!isStandaloneRoute && (
        <WorkspaceShell
          isMac={isMac}
          platform={platform}
          devToolsEnabled={devToolsEnabled}
          onMinimize={() => {
            bridge.window.minimize().catch(() => undefined);
          }}
          onToggleMaximize={() => {
            bridge.window.toggleMaximize().catch(() => undefined);
          }}
          onClose={() => {
            bridge.window.close().catch(() => undefined);
          }}
          onStartHut={handleStartHut}
          onStopHut={handleStopHut}
          onMintLocalPairCode={handleMintCode}
          onSaveSession={handleSaveSession}
          onOpenExternal={handleOpenExternal}
          onSyncServerTheme={applyServerThemePage}
        />
      )}

      {startup.demoMode && (
        <span className="sr-only" data-testid="demo-mode-active">
          {startup.demoMode}
        </span>
      )}

      <AppLockOverlay />
    </div>
  );
}

/** Root application mounting ThemeProvider, ToastProvider, WorkspaceStoreProvider, and Electron chrome sync. */
export function App() {
  const startup = useMemo(() => readStartupParams(), []);
  const bridge = useMemo(() => getDesktopBridge(), []);
  const initialRoute: DesktopRoute =
    startup.routeOverride ??
    (startup.demoMode === "apps-by-space" || startup.demoMode === "apps-by-app" || startup.demoMode === "multi-account"
      ? { kind: "connections" }
      : startup.view === "gallery"
        ? { kind: "gallery" }
        : startup.view === "connect"
          ? { kind: "connect" }
          : { kind: "room", roomId: startup.roomId });

  const store = useMemo(
    () => createWorkspaceStore({ initialRoute, demoMode: startup.demoMode }),
    // eslint-disable-next-line react-hooks/exhaustive-deps -- initialized once per root mount from startup URL params
    [],
  );

  useEffect(() => () => store.getState().dispose(), [store]);

  const syncChrome = useCallback(
    (scheme: ColorScheme, bgHex: string) => {
      bridge.window.syncTheme(scheme, bgHex).catch(() => undefined);
    },
    [bridge],
  );

  return (
    <ThemeProvider initialAppearance={startup.appearance} initialReducedMotion={startup.reducedMotion} onSyncChrome={syncChrome}>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>
          <AppInner startup={startup} />
        </WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>
  );
}
