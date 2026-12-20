import { Suspense, lazy, useEffect, useRef, useState, type KeyboardEvent, type PointerEvent, type ReactNode } from "react";
import { Icon, IconButton, cn } from "@/design-system/index.ts";
import { clampFixedPaneWidth } from "@/design-system/primitives/splitPaneMath.ts";
import type { ThemePage } from "@/design-system/theme/types.ts";
import { useLiteTokenForwarding } from "@/features/account/useLiteTokenForwarding.ts";
import { RoomSidebarHostContext, useRoomSidebar } from "@/features/chat/sidebar/roomSidebarStore.ts";
import { FileViewerHost } from "@/features/fileViewer/FileViewerModal.tsx";
import { QuickNoteModal } from "@/features/quickNote/QuickNoteModal.tsx";
import { AgentSpaceSidebar } from "@/features/shell/AgentSpaceSidebar.tsx";
import { SpacesRail } from "@/features/shell/SpacesRail.tsx";
import { SPACES_RAIL_PX, TOP_STRIP_PX, useSpaces, useWorkspaceSpaces } from "@/features/shell/spaces.ts";
import { SpotlightDialog } from "@/features/shell/SpotlightDialog.tsx";
import { TaskLauncherHost } from "@/features/tasks/TaskLauncherHost.tsx";
import { WorkspaceHeader } from "@/features/shell/WorkspaceHeader.tsx";
import { UpdateBanner } from "@/features/shell/UpdateBanner.tsx";
import { WorkspaceSidebar } from "@/features/shell/WorkspaceSidebar.tsx";
import { WorkStrip } from "@/features/workStrip/WorkStrip.tsx";
import { listSidebarRooms } from "@/features/shell/sidebarRooms.ts";
import type { HutStatusSnapshot, PlatformInfo, SessionTokens } from "@/shared/ipc.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { RouteErrorBoundary } from "./RouteErrorBoundary.tsx";
import { RouteOutlet } from "./RouteOutlet.tsx";
import type { DesktopRoute } from "./routes.ts";
import { routeKey, routeTitle } from "./routes.ts";
import { SettingsOverlay } from "./SettingsOverlay.tsx";

// Only Personal on its own folds to an icon rail: it loads on first use, so the entry bundle stays in budget.
// The Import teammate window loads the first time it opens (from a website link or the workspace menu).
const LazyImportTeammateDialog = lazy(() =>
  import("@/features/connections/ImportTeammateDialog.tsx").then((m) => ({ default: m.ImportTeammateDialog })),
);
const WorkspaceRail = lazy(() => import("@/features/shell/WorkspaceRail.tsx").then((m) => ({ default: m.WorkspaceRail })));
const LazyRoomRightSidebarSplit = lazy(() =>
  import("@/features/chat/sidebar/RoomRightSidebar.tsx").then((m) => ({ default: m.RoomRightSidebarSplit })),
);

/**
 * Shell geometry. Beside the 46px Spaces rail the sidebar is 204px and folds away; with Personal alone there is no rail,
 * and the sidebar is 228px and folds to its own 52px icon rail.
 */
export const SHELL_SIDEBAR_PX = 248;
export const SHELL_SIDEBAR_ALONE_PX = 248;
export const SHELL_RAIL_PX = 52;
const SIDEBAR_BOUNDS = { minPx: 200, maxPx: 420, minOtherPx: 420 } as const;

export interface WorkspaceShellProps {
  isMac: boolean;
  platform?: PlatformInfo;
  devToolsEnabled?: boolean;
  onMinimize?: () => void;
  onToggleMaximize?: () => void;
  onClose?: () => void;
  onStartHut: () => Promise<HutStatusSnapshot>;
  onStopHut: () => Promise<HutStatusSnapshot>;
  onMintLocalPairCode: () => Promise<string>;
  onSaveSession: (tokens: SessionTokens) => Promise<void>;
  onOpenExternal: (url: string) => void;
  onSyncServerTheme: (page: ThemePage) => void;
}

/** The page Settings was opened over: it stays drawn under the overlay so closing it lands where you were. */
function pageUnderSettings(history: readonly DesktopRoute[], activeRoom: number): DesktopRoute {
  for (let i = history.length - 1; i >= 0; i -= 1) {
    const entry = history[i]!;
    if (entry.kind !== "settings") return entry;
  }
  return { kind: "room", roomId: activeRoom };
}

/**
 * The desktop workspace. A 36px strip runs along the top of the window: the macOS window buttons, then the room's work
 * tabs. Below it, on the quiet window surface, sit the Spaces rail (once there is an external agent) and the sidebar of
 * the Space you are in; every page lives in one opaque inset card with an 8px frame on the right and bottom, 10px corners,
 * a hairline border and a 46px header. Settings opens as a full-window overlay above it all.
 */
export function WorkspaceShell({
  isMac,
  platform,
  devToolsEnabled = false,
  onMinimize,
  onToggleMaximize,
  onClose,
  onStartHut,
  onStopHut,
  onMintLocalPairCode,
  onSaveSession,
  onOpenExternal,
  onSyncServerTheme,
}: WorkspaceShellProps) {
  const store = useWorkspaceStoreApi();
  const route = useWorkspace((s) => s.route);
  const history = useWorkspace((s) => s.history);
  const activeRoom = useWorkspace((s) => s.activeRoom);
  const teammateImportOpen = useWorkspace((s) => s.teammateImport !== null);
  const state = useWorkspace((s) => s.state);
  const sidebarOpen = useWorkspace((s) => s.sidebarOpen);
  const sidebarWidth = useWorkspace((s) => s.sidebarWidth);
  const roomSidebarOpen = useRoomSidebar((s) => s.open);
  const connectionMode = useWorkspace((s) => s.connectionMode);
  useLiteTokenForwarding();

  const settingsOpen = route.kind === "settings";
  const panelRoute = settingsOpen ? pageUnderSettings(history, activeRoom) : route;
  const showRightSidebar = panelRoute.kind === "room" && roomSidebarOpen && !settingsOpen;
  const isLinuxElectron = Boolean(platform?.isElectron && platform.platform === "linux");
  const linuxWindowControls = isLinuxElectron ? (
    <div className="ml-1 flex items-center gap-0.5 pl-1.5">
      <IconButton
        size="sm"
        variant="ghost"
        aria-label="Minimize window"
        onClick={onMinimize}
        icon={<Icon name="minus" className="h-3.5 w-3.5" />}
      />
      <IconButton
        size="sm"
        variant="ghost"
        aria-label={platform?.isMaximized ? "Restore window" : "Maximize window"}
        onClick={onToggleMaximize}
        icon={<Icon name="square" className="h-3 w-3" />}
      />
      <IconButton size="sm" variant="ghost" aria-label="Close window" onClick={onClose} icon={<Icon name="x" className="h-3.5 w-3.5" />} />
    </div>
  ) : undefined;
  const { spaces, spaceOf } = useSpaces();
  const { sharedSpaces, activeSpaceId } = useWorkspaceSpaces();
  const space = spaceOf(panelRoute);
  const hasRail = spaces.length > 0 || sharedSpaces.length > 0;
  const isWin = Boolean(platform?.isElectron && platform.platform === "win32");

  const handleBackToMain = () => {
    const st = store.getState().state;
    const { mainRoom } = listSidebarRooms(st?.rooms ?? [], st?.agents);
    store.getState().selectRoom(mainRoom?.id ?? 1);
  };

  const outletProps = {
    isMac,
    onStartHut,
    onStopHut,
    onMintLocalPairCode,
    onSaveSession,
    onOpenExternal,
    onSyncServerTheme,
  };

  return (
    <div
      data-testid="workspace-shell"
      data-connection-mode={connectionMode}
      data-sidebar={sidebarOpen ? "open" : "rail"}
      data-space={space?.agent.id ?? (activeSpaceId === 1 ? "personal" : `space-${activeSpaceId}`)}
      className="relative flex min-h-0 flex-1 overflow-hidden bg-[var(--eh-sidebar-bg)]"
    >
      {hasRail && (
        <SpacesRail
          spaces={spaces}
          spaceOf={spaceOf}
          active={space}
          sharedSpaces={sharedSpaces}
          activeSpaceId={activeSpaceId}
          hidden={settingsOpen}
        />
      )}
      <SidebarFrame
        hidden={settingsOpen}
        open={sidebarOpen}
        widthPx={sidebarWidth}
        defaultPx={hasRail ? SHELL_SIDEBAR_PX : SHELL_SIDEBAR_ALONE_PX}
        foldedPx={hasRail ? 0 : SHELL_RAIL_PX}
        besidePx={hasRail ? SPACES_RAIL_PX : 0}
        onWidthChange={(w) => store.getState().setSidebarWidth(w)}
      >
        {sidebarOpen ? (
          space ? (
            <AgentSpaceSidebar key={space.agent.id} isMac={isMac} space={space} />
          ) : (
            <WorkspaceSidebar isMac={isMac} />
          )
        ) : hasRail ? null : (
          <Suspense fallback={null}>
            <WorkspaceRail isMac={isMac} />
          </Suspense>
        )}
      </SidebarFrame>

      {/* The strip's empty ground stays a window drag region; on Windows its end stays clear of the window controls. */}
      {/* Canvas App Shell: flat paper beside the sidebar, one faint hairline between them and under the tab strip. */}
      <div
        className={cn(
          "flex min-w-0 flex-1 flex-col border-l border-[var(--eh-border-subtle)] bg-[var(--eh-bg)]",
          settingsOpen && "invisible",
        )}
      >
        <div
          className={cn(
            "eh-drag-region shrink-0",
            // Framed pages (Tasks, a task, Connections) open straight onto their own header: no rule under the strip.
            !["tasks", "task", "connections"].includes(panelRoute.kind) && "border-b border-[var(--eh-border-subtle)]",
          )}
          style={{ height: TOP_STRIP_PX, paddingRight: isWin ? 132 : 0 }}
        >
          {!settingsOpen && <WorkStrip isMac={isMac} />}
        </div>
        <main
          data-testid="workspace-panel"
          inert={settingsOpen || undefined}
          className="relative flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden bg-[var(--eh-bg)]"
        >
          {(() => {
            const centerColumn = (
              <div className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden">
                <WorkspaceHeader
                  isMac={isMac}
                  platform={platform}
                  hideWindowControls={showRightSidebar}
                  onMinimize={onMinimize}
                  onToggleMaximize={onToggleMaximize}
                  onClose={onClose}
                />
                <UpdateBanner onOpenUpdatesPane={() => store.getState().navigate({ kind: "settings", pane: "updates" })} />
                <FileViewerHost>
                  <RouteErrorBoundary key={routeKey(panelRoute)} routeLabel={routeTitle(panelRoute, state)} onBackToMain={handleBackToMain}>
                    <RouteOutlet route={panelRoute} {...outletProps} />
                  </RouteErrorBoundary>
                </FileViewerHost>
              </div>
            );
            if (panelRoute.kind !== "room") return centerColumn;
            return (
              <RoomSidebarHostContext.Provider value={true}>
                {showRightSidebar ? (
                  <Suspense fallback={centerColumn}>
                    <LazyRoomRightSidebarSplit
                      roomId={panelRoute.roomId}
                      isMac={isMac}
                      onOpenExternal={onOpenExternal}
                      linuxControls={linuxWindowControls}
                    >
                      {centerColumn}
                    </LazyRoomRightSidebarSplit>
                  </Suspense>
                ) : (
                  centerColumn
                )}
              </RoomSidebarHostContext.Provider>
            );
          })()}
        </main>
      </div>

      {!sidebarOpen && !settingsOpen && (
        <div className="eh-no-drag absolute z-20" style={{ left: isMac ? 80 : 9, top: 6 }}>
          <IconButton
            size="sm"
            variant="ghost"
            aria-label="Open sidebar"
            data-testid="strip-open-sidebar"
            tooltip="Open sidebar"
            shortcut={isMac ? "⌘\\" : "Ctrl+\\"}
            onClick={() => store.getState().setSidebarOpen(true)}
            icon={<Icon name="panel-left" className="h-4 w-4" />}
          />
        </div>
      )}

      {settingsOpen && (
        <SettingsOverlay isMac={isMac} onClose={() => store.getState().closeSettings()}>
          <RouteErrorBoundary key={routeKey(route)} routeLabel={routeTitle(route, state)} onBackToMain={handleBackToMain}>
            <RouteOutlet route={route} {...outletProps} />
          </RouteErrorBoundary>
        </SettingsOverlay>
      )}

      <SpotlightDialog isMac={isMac} devToolsEnabled={devToolsEnabled} />
      <QuickNoteModal />
      {teammateImportOpen && (
        <Suspense fallback={null}>
          <LazyImportTeammateDialog />
        </Suspense>
      )}
      <TaskLauncherHost />
    </div>
  );
}

interface SidebarFrameProps {
  /** Hidden (kept mounted) while the Settings overlay covers the window. */
  hidden: boolean;
  open: boolean;
  /** The width you dragged it to; null until then. */
  widthPx: number | null;
  defaultPx: number;
  /** What stays when folded: its icon rail, or nothing beside the Spaces rail. */
  foldedPx: number;
  /** The Spaces rail's width, beside it. */
  besidePx: number;
  onWidthChange: (widthPx: number | null) => void;
  children: ReactNode;
}

/**
 * The sidebar's box: its width eases between open and folded over 200ms. The open sidebar keeps a
 * resize handle on its edge, a 12px hit area that shows a hairline only while hovered or dragged.
 */
function SidebarFrame({ hidden, open, widthPx, defaultPx, foldedPx, besidePx, onWidthChange, children }: SidebarFrameProps) {
  const frameRef = useRef<HTMLElement | null>(null);
  const [dragging, setDragging] = useState(false);
  const [windowWidth, setWindowWidth] = useState(() => (typeof window === "undefined" ? 1440 : window.innerWidth));

  useEffect(() => {
    const onResize = () => setWindowWidth(window.innerWidth);
    window.addEventListener("resize", onResize);
    return () => window.removeEventListener("resize", onResize);
  }, []);

  const clamp = (raw: number) => clampFixedPaneWidth(raw, windowWidth - besidePx, { ...SIDEBAR_BOUNDS, defaultPx });
  const openWidth = clamp(widthPx ?? defaultPx);
  const width = open ? openWidth : foldedPx;

  const fromPointer = (clientX: number) => clamp(clientX - (frameRef.current?.getBoundingClientRect().left ?? 0));

  const onPointerDown = (e: PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;
    e.preventDefault();
    e.currentTarget.setPointerCapture(e.pointerId);
    setDragging(true);
  };
  const onPointerMove = (e: PointerEvent<HTMLDivElement>) => {
    if (dragging) onWidthChange(fromPointer(e.clientX));
  };
  const onPointerUp = (e: PointerEvent<HTMLDivElement>) => {
    if (!dragging) return;
    if (e.currentTarget.hasPointerCapture?.(e.pointerId)) e.currentTarget.releasePointerCapture(e.pointerId);
    setDragging(false);
  };
  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    const step = e.shiftKey ? 48 : 16;
    let next: number | null = null;
    if (e.key === "ArrowRight") next = clamp(openWidth + step);
    else if (e.key === "ArrowLeft") next = clamp(openWidth - step);
    else if (e.key === "Home") next = clamp(SIDEBAR_BOUNDS.minPx);
    else if (e.key === "End") next = clamp(SIDEBAR_BOUNDS.maxPx);
    if (next === null) return;
    e.preventDefault();
    onWidthChange(next);
  };

  return (
    <aside
      ref={frameRef}
      data-testid="workspace-sidebar-frame"
      data-state={open ? "open" : foldedPx > 0 ? "rail" : "folded"}
      inert={hidden || undefined}
      style={{ width: `${width}px` }}
      className={cn(
        "relative z-10 flex h-full shrink-0 flex-col",
        hidden && "invisible",
        dragging ? "select-none" : "transition-[width] duration-200 ease-linear motion-reduce:transition-none",
      )}
    >
      <div className="h-full overflow-hidden" style={{ width: `${width}px` }}>
        <div className="h-full" style={{ width: `${width}px` }}>
          {children}
        </div>
      </div>
      {open && (
        <div
          role="separator"
          tabIndex={0}
          aria-label="Resize workspace sidebar"
          aria-orientation="vertical"
          aria-valuemin={SIDEBAR_BOUNDS.minPx}
          aria-valuemax={SIDEBAR_BOUNDS.maxPx}
          aria-valuenow={openWidth}
          onPointerDown={onPointerDown}
          onPointerMove={onPointerMove}
          onPointerUp={onPointerUp}
          onPointerCancel={onPointerUp}
          onDoubleClick={() => onWidthChange(null)}
          onKeyDown={onKeyDown}
          className="eh-no-drag group absolute top-0 -right-[6px] z-20 flex h-full w-[12px] cursor-col-resize justify-center focus-visible:outline-none"
        >
          <span
            aria-hidden="true"
            className={cn(
              "h-full w-px transition-colors duration-150",
              dragging
                ? "bg-[var(--eh-border-heavy)]"
                : "bg-transparent group-hover:bg-[var(--eh-border)] group-focus-visible:bg-[var(--eh-border-heavy)]",
            )}
          />
        </div>
      )}
    </aside>
  );
}
