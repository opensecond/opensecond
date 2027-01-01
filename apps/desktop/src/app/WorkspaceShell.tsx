import {
  Suspense,
  lazy,
  useEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
  type KeyboardEvent,
  type PointerEvent,
  type ReactNode,
} from "react";
import { checkCompatibility } from "@/api/compat.ts";
import { Icon, IconButton, SplitPane, cn } from "@/design-system/index.ts";
import { clampFixedPaneWidth } from "@/design-system/primitives/splitPaneMath.ts";
import type { ThemePage } from "@/design-system/theme/types.ts";
import { useLiteTokenForwarding } from "@/features/account/useLiteTokenForwarding.ts";
import { RoomSidebarHostContext, useRoomSidebar } from "@/features/chat/sidebar/roomSidebarStore.ts";
import { UnifiedSidebar } from "@/features/shell/UnifiedSidebar.tsx";
import { useSpaces, useWorkspaceSpaces } from "@/features/shell/spaces.ts";
import { WorkspaceHeader } from "@/features/shell/WorkspaceHeader.tsx";
import { CompatibilityBanner } from "@/features/shell/CompatibilityBanner.tsx";
import { UpdateBanner } from "@/features/shell/UpdateBanner.tsx";
import { listSidebarRooms } from "@/features/shell/sidebarRooms.ts";
import { isDiaryPluginEnabled } from "@/plugins/diary/index.ts";
import { getDesktopKernelVersion, subscribeDesktopKernel } from "@/plugins/kernelRef.ts";
import type { HutStatusSnapshot, PlatformInfo, SessionTokens } from "@/shared/ipc.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { RouteErrorBoundary } from "./RouteErrorBoundary.tsx";
import { RouteOutlet } from "./RouteOutlet.tsx";
import { useEscapeLeavesSettings } from "./useEscapeLeavesSettings.ts";
import { routeKey, routeTitle } from "./routes.ts";

// The Import teammate window loads the first time it opens (from a website link or the workspace menu).
const LazyImportTeammateDialog = lazy(() =>
  import("@/features/teammates/ImportTeammateDialog.tsx").then((m) => ({ default: m.ImportTeammateDialog })),
);
// The folded sidebar's rail and its Peek (W5.2) load the first time the sidebar folds away.
const LazyCollapsedSidebarRail = lazy(() =>
  import("@/features/shell/CollapsedSidebarRail.tsx").then((m) => ({ default: m.CollapsedSidebarRail })),
);
// Search & Recall and the quick note load the first time they open, then stay mounted so they close smoothly.
const LazySpotlightDialog = lazy(() => import("@/features/shell/SpotlightDialog.tsx").then((m) => ({ default: m.SpotlightDialog })));
const LazyQuickNoteModal = lazy(() => import("@/plugins/diary/DesktopQuickNote.tsx").then((m) => ({ default: m.DesktopQuickNoteModal })));

/** Mounts `children` from the first time `open` is true, so a dialog's code waits until someone opens it. */
function MountOnFirstOpen({ open, children }: { open: boolean; children: ReactNode }) {
  const [opened, setOpened] = useState(open);
  if (open && !opened) setOpened(true);
  return opened ? <Suspense fallback={null}>{children}</Suspense> : null;
}

const LazyRoomRightSidebarSplit = lazy(() =>
  import("@/features/chat/sidebar/RoomRightSidebar.tsx").then((m) => ({ default: m.RoomRightSidebarSplit })),
);
const LazyAnswerPeekBanner = lazy(() => import("@/features/chat/AnswerPeekBanner.tsx").then((m) => ({ default: m.AnswerPeekBanner })));
const LazyFileViewerPanel = lazy(() => import("@/features/fileViewer/FileViewerModal.tsx").then((m) => ({ default: m.FileViewerPanel })));

function WorkspaceFileViewerHost({ children }: { children: ReactNode }) {
  const fileViewer = useWorkspace((s) => s.fileViewer);
  const [splitWidth, setSplitWidth] = useState(500);
  const pane = (
    <Suspense fallback={null}>
      <LazyFileViewerPanel />
    </Suspense>
  );
  if (fileViewer?.mode === "split") {
    return (
      <SplitPane
        side="right"
        widthPx={splitWidth}
        onWidthChange={setSplitWidth}
        minPx={360}
        maxPx={820}
        defaultPx={500}
        minOtherPx={360}
        paneLabel="Resize file viewer pane"
        pane={pane}
        className="min-w-0 flex-1"
      >
        {children}
      </SplitPane>
    );
  }
  return (
    <>
      {children}
      {fileViewer ? (
        <div className="eh-no-drag fixed inset-0 z-50 flex items-center justify-center bg-[var(--eh-overlay)] p-4 backdrop-blur-[2px]">
          {pane}
        </div>
      ) : null}
    </>
  );
}

/** Shell geometry (W1): one 272px sidebar for every Space; it folds away entirely. */
export const SHELL_SIDEBAR_PX = 272;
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

/**
 * The desktop workspace (W1): the 272px sidebar with the Space pills, Search, everyone you work with and the footer; then
 * the page on flat paper under its 60px header. A room can open the Threads and Context sidebar on its right. Settings is
 * a page like any other, so the sidebar stays beside it.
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
  useEscapeLeavesSettings(route.kind === "settings");
  const teammateImportOpen = useWorkspace((s) => s.teammateImport !== null);
  const state = useWorkspace((s) => s.state);
  const sidebarOpen = useWorkspace((s) => s.sidebarOpen);
  const sidebarWidth = useWorkspace((s) => s.sidebarWidth);
  const roomSidebarOpen = useRoomSidebar((s) => s.open);
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const spotlightOpen = useWorkspace((s) => s.spotlightOpen);
  const quickNoteOpen = useWorkspace((s) => s.quickNoteOpen);
  const kernelVersion = useSyncExternalStore(subscribeDesktopKernel, getDesktopKernelVersion, getDesktopKernelVersion);
  const diaryEnabled = useMemo(() => {
    void kernelVersion;
    return isDiaryPluginEnabled();
  }, [kernelVersion]);
  useLiteTokenForwarding();

  useEffect(() => {
    let disposed = false;
    let cleanup: (() => void) | undefined;
    import("@/plugins/kernel.ts")
      .then(({ bindDesktopKernelLifecycle }) => {
        if (!disposed) cleanup = bindDesktopKernelLifecycle(store);
      })
      .catch(() => undefined);
    return () => {
      disposed = true;
      cleanup?.();
    };
  }, [store]);

  const panelRoute = route;
  const showRightSidebar = panelRoute.kind === "room" && roomSidebarOpen;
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
  const { activeSpaceId } = useWorkspaceSpaces();
  // The page alone says which Space you are in, so deep links and Back land in the right one.
  const agentSpace = useSpaces().spaceOf(panelRoute);

  const handleBackToMain = () => {
    const st = store.getState().state;
    const { mainRoom } = listSidebarRooms(st?.rooms ?? [], st?.agents);
    store.getState().selectRoom(mainRoom?.id ?? 1);
  };

  const openUpdatesPane = () => store.getState().navigate({ kind: "settings", pane: "updates" });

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
      data-space={agentSpace?.agent.id ?? (activeSpaceId === 1 ? "personal" : `space-${activeSpaceId}`)}
      className="relative flex min-h-0 flex-1 overflow-hidden bg-[var(--eh-sidebar-bg)]"
    >
      <SidebarFrame
        open={sidebarOpen}
        widthPx={sidebarWidth}
        defaultPx={SHELL_SIDEBAR_PX}
        onWidthChange={(w) => store.getState().setSidebarWidth(w)}
      >
        {sidebarOpen ? <UnifiedSidebar isMac={isMac} /> : null}
      </SidebarFrame>
      {!sidebarOpen && (
        <Suspense
          fallback={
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
          }
        >
          <LazyCollapsedSidebarRail isMac={isMac} />
        </Suspense>
      )}

      {/* Flat paper beside the sidebar; the page's own 60px header is the window's drag region. */}
      <div className="flex min-w-0 flex-1 flex-col bg-[var(--eh-bg)]">
        <main data-testid="workspace-panel" className="relative flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden bg-[var(--eh-bg)]">
          {(() => {
            const header = (
              <WorkspaceHeader
                isMac={isMac}
                platform={platform}
                hideWindowControls={showRightSidebar}
                onMinimize={onMinimize}
                onToggleMaximize={onToggleMaximize}
                onClose={onClose}
              />
            );
            const page = (
              <>
                <CompatibilityBanner compatibility={checkCompatibility(state)} onOpenUpdatesPane={openUpdatesPane} />
                <UpdateBanner onOpenUpdatesPane={openUpdatesPane} />
                <WorkspaceFileViewerHost>
                  <RouteErrorBoundary key={routeKey(panelRoute)} routeLabel={routeTitle(panelRoute, state)} onBackToMain={handleBackToMain}>
                    <RouteOutlet route={panelRoute} {...outletProps} />
                  </RouteErrorBoundary>
                </WorkspaceFileViewerHost>
              </>
            );
            const centerColumn = (
              <div className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden">
                {header}
                {page}
              </div>
            );
            if (panelRoute.kind !== "room") return centerColumn;
            return (
              <RoomSidebarHostContext.Provider value={true}>
                {showRightSidebar ? (
                  <Suspense fallback={centerColumn}>
                    {/* W1: one header runs across the chat and the right sidebar; the sidebar lays out the rest. */}
                    <LazyRoomRightSidebarSplit
                      roomId={panelRoute.roomId}
                      isMac={isMac}
                      onOpenExternal={onOpenExternal}
                      linuxControls={linuxWindowControls}
                      header={header}
                    >
                      <div className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden">{page}</div>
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

      <MountOnFirstOpen open={spotlightOpen}>
        <LazySpotlightDialog isMac={isMac} devToolsEnabled={devToolsEnabled} />
      </MountOnFirstOpen>
      <MountOnFirstOpen open={quickNoteOpen && diaryEnabled}>
        <LazyQuickNoteModal />
      </MountOnFirstOpen>
      {teammateImportOpen && (
        <Suspense fallback={null}>
          <LazyImportTeammateDialog />
        </Suspense>
      )}
      <Suspense fallback={null}>
        <LazyAnswerPeekBanner />
      </Suspense>
    </div>
  );
}

interface SidebarFrameProps {
  open: boolean;
  /** The width you dragged it to; null until then. */
  widthPx: number | null;
  defaultPx: number;
  onWidthChange: (widthPx: number | null) => void;
  children: ReactNode;
}

/**
 * The sidebar's box: its width eases between open and folded over 200ms. The open sidebar keeps a
 * resize handle on its edge, a 12px hit area that shows a hairline only while hovered or dragged.
 */
function SidebarFrame({ open, widthPx, defaultPx, onWidthChange, children }: SidebarFrameProps) {
  const frameRef = useRef<HTMLElement | null>(null);
  const [dragging, setDragging] = useState(false);
  const [windowWidth, setWindowWidth] = useState(() => (typeof window === "undefined" ? 1440 : window.innerWidth));

  useEffect(() => {
    const onResize = () => setWindowWidth(window.innerWidth);
    window.addEventListener("resize", onResize);
    return () => window.removeEventListener("resize", onResize);
  }, []);

  const clamp = (raw: number) => clampFixedPaneWidth(raw, windowWidth, { ...SIDEBAR_BOUNDS, defaultPx });
  const openWidth = clamp(widthPx ?? defaultPx);
  const width = open ? openWidth : 0;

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
      data-state={open ? "open" : "folded"}
      style={{ width: `${width}px` }}
      className={cn(
        "relative z-10 flex h-full shrink-0 flex-col",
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
