import { useCallback, useEffect, useMemo, useRef, useState, type KeyboardEvent, type PointerEvent, type ReactNode } from "react";
import type { Issue, RunnerSession } from "@/api/types.ts";
import { Icon, IconButton, cn } from "@/design-system/index.ts";
import { clampFixedPaneWidth } from "@/design-system/primitives/splitPaneMath.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { ContextTabView } from "./ContextTabView.tsx";
import { demoThreadsForRoom } from "./demoData.ts";
import {
  SIDEBAR_LIST_DEFAULT_PX,
  SIDEBAR_MIN_CHAT_PX,
  SIDEBAR_MIN_PX,
  SIDEBAR_THREAD_DEFAULT_PX,
  closeRoomSidebarThread,
  isRightSidebarDemo,
  openRoomSidebarThread,
  setRoomSidebarExpanded,
  setRoomSidebarOpen,
  setRoomSidebarTab,
  setRoomSidebarWidth,
  useRoomPreviewEdits,
  useRoomSidebar,
  useRoomSidebarRoom,
} from "./roomSidebarStore.ts";
import { ThreadDetailView } from "./ThreadDetailView.tsx";
import { ThreadsListView } from "./ThreadsListView.tsx";
import { collectChannelThreads, filterAndGroupThreads } from "./threadModel.ts";

const EMPTY_ISSUES: readonly Issue[] = [];
const EMPTY_SESSIONS: readonly RunnerSession[] = [];

export interface RoomRightSidebarSplitProps {
  roomId: number;
  isMac: boolean;
  onOpenExternal: (url: string) => void;
  /** Optional Linux Electron window buttons rendered at the far right of the sidebar header when open. */
  linuxControls?: ReactNode;
  children: ReactNode;
}

/**
 * Resizable right sidebar split pane (`440px` for Threads list / Context, gliding smoothly to `600px` when drilling
 * into an open thread, plus draggable seam grip, expand toggle `↗`, and collapse button).
 */
export function RoomRightSidebarSplit({ roomId, onOpenExternal, linuxControls, children }: RoomRightSidebarSplitProps) {
  const store = useWorkspaceStoreApi();
  const state = useWorkspace((s) => s.state);
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const taskLiveById = useWorkspace((s) => s.taskLiveById);
  const roomMessages = useWorkspace((s) => s.roomMessages[roomId]);

  const expanded = useRoomSidebar((s) => s.expanded);
  const listWidthPx = useRoomSidebar((s) => s.listWidthPx);
  const threadWidthPx = useRoomSidebar((s) => s.threadWidthPx);
  const demoVariant = useRoomSidebar((s) => s.demoVariant);
  const roomState = useRoomSidebarRoom(roomId);
  const edits = useRoomPreviewEdits(roomId);

  const containerRef = useRef<HTMLDivElement | null>(null);
  const [containerWidth, setContainerWidth] = useState(1280);
  const [dragging, setDragging] = useState(false);
  const [creatingThread, setCreatingThread] = useState(false);
  const [extraTasks, setExtraTasks] = useState<Issue[]>([]);
  const [extraSessions, setExtraSessions] = useState<RunnerSession[]>([]);
  const [refreshTick, setRefreshTick] = useState(0);

  const isPreview = connectionMode === "preview";
  const isDemo = isPreview && isRightSidebarDemo(demoVariant);

  const roomName = state?.rooms?.find((r) => r.id === roomId)?.name ?? (roomId === 1 ? "OpenSecond" : `Channel ${roomId}`);

  useEffect(() => {
    const node = containerRef.current;
    if (!node || typeof ResizeObserver === "undefined") return undefined;
    const measure = () => {
      if (node.clientWidth > 0) setContainerWidth(node.clientWidth);
    };
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(node);
    return () => ro.disconnect();
  }, []);

  // Hydrate room tasks and coding sessions when live.
  useEffect(() => {
    const client = store.getState().getClient();
    if (!client || isPreview) return undefined;
    let cancelled = false;
    Promise.all([
      client.listTasks({ channelId: roomId, closed: true }).catch(() => null),
      client.listSessions({ room: roomId }).catch(() => null),
    ])
      .then(([tasks, sessions]) => {
        if (cancelled) return;
        if (Array.isArray(tasks)) setExtraTasks(tasks);
        if (Array.isArray(sessions)) setExtraSessions(sessions);
      })
      .catch(() => undefined);
    return () => {
      cancelled = true;
    };
  }, [isPreview, refreshTick, roomId, store]);

  const threads = useMemo(() => {
    if (isDemo) return demoThreadsForRoom(roomId, demoVariant, edits);
    return collectChannelThreads({
      roomId,
      issues: state?.issues ?? EMPTY_ISSUES,
      rooms: state?.rooms ?? [],
      sessions: [...(state?.sessions ?? EMPTY_SESSIONS), ...(state?.mySessions ?? EMPTY_SESSIONS)],
      executions: state?.executions ?? null,
      taskThreads: state?.taskThreads ?? null,
      roomMessages: roomMessages ?? [],
      taskLiveById,
      extraTasks,
      extraSessions,
      edits,
    });
  }, [
    demoVariant,
    edits,
    extraSessions,
    extraTasks,
    isDemo,
    roomId,
    roomMessages,
    state?.executions,
    state?.issues,
    state?.mySessions,
    state?.rooms,
    state?.sessions,
    state?.taskThreads,
    taskLiveById,
  ]);

  const activeThread = useMemo(
    () => (roomState.activeThreadId ? (threads.find((t) => t.id === roomState.activeThreadId) ?? null) : null),
    [roomState.activeThreadId, threads],
  );

  const grouped = useMemo(() => filterAndGroupThreads(threads, "", "all"), [threads]);

  const isThreadMode = activeThread != null;
  const maxWidthPx = Math.max(SIDEBAR_MIN_PX, Math.min(900, containerWidth - SIDEBAR_MIN_CHAT_PX));
  const defaultWidthPx = isThreadMode ? SIDEBAR_THREAD_DEFAULT_PX : SIDEBAR_LIST_DEFAULT_PX;
  const rawTargetWidth = expanded
    ? Math.max(SIDEBAR_THREAD_DEFAULT_PX, Math.min(820, containerWidth - SIDEBAR_MIN_CHAT_PX))
    : isThreadMode
      ? threadWidthPx
      : listWidthPx;

  const clampWidth = useCallback(
    (raw: number) =>
      clampFixedPaneWidth(raw, containerWidth, {
        minPx: SIDEBAR_MIN_PX,
        maxPx: maxWidthPx,
        defaultPx: defaultWidthPx,
        minOtherPx: SIDEBAR_MIN_CHAT_PX,
      }),
    [containerWidth, defaultWidthPx, maxWidthPx],
  );

  const clampedWidth = clampWidth(rawTargetWidth);
  const widthMode: "list" | "thread" = isThreadMode ? "thread" : "list";

  const widthFromPointer = (clientX: number) => {
    const rect = containerRef.current?.getBoundingClientRect();
    if (!rect || rect.width <= 0) return clampedWidth;
    return clampWidth(rect.right - clientX);
  };

  const handlePointerDown = (e: PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;
    e.preventDefault();
    e.currentTarget.setPointerCapture(e.pointerId);
    setDragging(true);
    setRoomSidebarExpanded(false);
    setRoomSidebarWidth(widthMode, widthFromPointer(e.clientX));
  };

  const handlePointerMove = (e: PointerEvent<HTMLDivElement>) => {
    if (!dragging) return;
    setRoomSidebarWidth(widthMode, widthFromPointer(e.clientX));
  };

  const handlePointerUp = (e: PointerEvent<HTMLDivElement>) => {
    if (!dragging) return;
    if (e.currentTarget.hasPointerCapture?.(e.pointerId)) {
      e.currentTarget.releasePointerCapture(e.pointerId);
    }
    setDragging(false);
  };

  const handleKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    const step = e.shiftKey ? 48 : 16;
    let next: number | null = null;
    if (e.key === "ArrowLeft") next = clampWidth(clampedWidth + step);
    else if (e.key === "ArrowRight") next = clampWidth(clampedWidth - step);
    else if (e.key === "Home") next = clampWidth(SIDEBAR_MIN_PX);
    else if (e.key === "End") next = clampWidth(maxWidthPx);
    if (next == null) return;
    e.preventDefault();
    setRoomSidebarExpanded(false);
    setRoomSidebarWidth(widthMode, next);
  };

  return (
    <div ref={containerRef} className="flex min-h-0 min-w-0 flex-1 overflow-hidden">
      <div className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden">{children}</div>

      {/* Subtle draggable seam grip */}
      <div
        role="separator"
        tabIndex={0}
        data-testid="room-right-sidebar-resizer"
        aria-label="Resize threads and context sidebar"
        aria-orientation="vertical"
        aria-valuemin={SIDEBAR_MIN_PX}
        aria-valuemax={maxWidthPx}
        aria-valuenow={clampedWidth}
        onPointerDown={handlePointerDown}
        onPointerMove={handlePointerMove}
        onPointerUp={handlePointerUp}
        onPointerCancel={handlePointerUp}
        onDoubleClick={() => {
          setRoomSidebarExpanded(false);
          setRoomSidebarWidth(widthMode, defaultWidthPx);
        }}
        onKeyDown={handleKeyDown}
        className="group relative z-20 -mx-[6px] flex w-[12px] shrink-0 cursor-col-resize select-none items-center justify-center focus-visible:outline-none"
      >
        <div
          className={cn(
            "h-full w-px transition-colors duration-150",
            dragging
              ? "bg-[var(--eh-border-heavy)]"
              : "bg-[var(--eh-border-subtle)] group-hover:bg-[var(--eh-border)] group-focus-visible:bg-[var(--eh-border-heavy)]",
          )}
        />
        <span
          aria-hidden="true"
          className={cn(
            "pointer-events-none absolute h-9 w-[3px] rounded-full transition-colors duration-150",
            dragging ? "bg-[var(--eh-text-muted)]" : "bg-[var(--eh-border)]/80 group-hover:bg-[var(--eh-border-heavy)]",
          )}
        />
      </div>

      {/* Right sidebar pane */}
      <aside
        data-testid="room-right-sidebar"
        data-mode={activeThread ? "thread" : roomState.tab}
        data-width-px={clampedWidth}
        aria-label="Threads and context"
        style={{ width: `${clampedWidth}px` }}
        className={cn(
          "flex h-full min-h-0 shrink-0 flex-col overflow-hidden bg-[var(--eh-bg)]",
          !dragging && "transition-[width] duration-200 ease-[var(--eh-ease)]",
        )}
      >
        {activeThread ? (
          <ThreadDetailView
            roomId={roomId}
            parentRoomName={roomName}
            thread={activeThread}
            expanded={expanded}
            onToggleExpand={() => setRoomSidebarExpanded(!expanded)}
            onBack={() => closeRoomSidebarThread(roomId)}
            onCloseSidebar={() => setRoomSidebarOpen(false)}
            onOpenExternal={onOpenExternal}
            onRefreshThreads={() => setRefreshTick((t) => t + 1)}
            linuxControls={linuxControls}
          />
        ) : (
          <>
            <header className="flex h-[46px] shrink-0 items-center justify-between gap-2 border-b border-[var(--eh-border-subtle)] px-3">
              <div className="flex min-w-0 items-center gap-1">
                <button
                  type="button"
                  data-testid="sidebar-tab-threads"
                  aria-pressed={roomState.tab === "threads"}
                  onClick={() => setRoomSidebarTab(roomId, "threads")}
                  className={cn(
                    "inline-flex h-7 items-center gap-1.5 rounded-[var(--eh-radius-md)] px-2.5 text-caption font-medium transition-colors",
                    roomState.tab === "threads"
                      ? "border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] text-[var(--eh-text)]"
                      : "border border-transparent text-[var(--eh-text-muted)] hover:bg-[var(--eh-hover)] hover:text-[var(--eh-text)]",
                  )}
                >
                  <Icon name="message-text" className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
                  <span>Threads</span>
                  {grouped.activeCount > 0 && (
                    <span className="inline-flex h-4 min-w-4 items-center justify-center rounded-full bg-[var(--eh-text)] px-1 text-micro font-semibold tabular-nums text-[var(--eh-cta-fg)]">
                      {grouped.activeCount}
                    </span>
                  )}
                </button>

                <button
                  type="button"
                  data-testid="sidebar-tab-context"
                  aria-pressed={roomState.tab === "context"}
                  onClick={() => {
                    setCreatingThread(false);
                    setRoomSidebarTab(roomId, "context");
                  }}
                  className={cn(
                    "inline-flex h-7 items-center gap-1.5 rounded-[var(--eh-radius-md)] px-2.5 text-caption font-medium transition-colors",
                    roomState.tab === "context"
                      ? "border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] text-[var(--eh-text)]"
                      : "border border-transparent text-[var(--eh-text-muted)] hover:bg-[var(--eh-hover)] hover:text-[var(--eh-text)]",
                  )}
                >
                  <Icon name="layers" className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
                  <span>Context</span>
                </button>

                <IconButton
                  size="sm"
                  variant="ghost"
                  data-testid="sidebar-new-thread-btn"
                  aria-label="New thread"
                  tooltip="New thread"
                  icon={<Icon name="plus" className="h-3.5 w-3.5" />}
                  onClick={() => {
                    setRoomSidebarTab(roomId, "threads");
                    setCreatingThread(true);
                  }}
                />
              </div>

              <div className="flex shrink-0 items-center gap-0.5">
                <IconButton
                  size="sm"
                  variant="ghost"
                  data-testid="sidebar-expand-toggle"
                  aria-label={expanded ? "Restore sidebar width" : "Expand sidebar"}
                  tooltip={expanded ? "Restore width" : "Expand"}
                  icon={<Icon name={expanded ? "minimize" : "maximize"} className="h-3.5 w-3.5" />}
                  onClick={() => setRoomSidebarExpanded(!expanded)}
                />
                <IconButton
                  size="sm"
                  variant="ghost"
                  data-testid="sidebar-collapse-btn"
                  aria-label="Collapse sidebar"
                  tooltip="Close sidebar"
                  icon={<Icon name="panel-left" className="h-3.5 w-3.5 rotate-180" />}
                  onClick={() => setRoomSidebarOpen(false)}
                />
                {linuxControls}
              </div>
            </header>

            {roomState.tab === "context" ? (
              <ContextTabView roomId={roomId} roomName={roomName} threads={threads} onOpenExternal={onOpenExternal} />
            ) : (
              <ThreadsListView
                roomId={roomId}
                threads={threads}
                searchQuery={roomState.searchQuery}
                filterMode={roomState.filterMode}
                creating={creatingThread}
                onCancelCreate={() => setCreatingThread(false)}
                onOpenThread={(threadId) => openRoomSidebarThread(roomId, threadId)}
                onOpenExternal={onOpenExternal}
                onCreated={() => setRefreshTick((t) => t + 1)}
              />
            )}
          </>
        )}
      </aside>
    </div>
  );
}
