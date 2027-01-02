import {
  Suspense,
  lazy,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent,
  type PointerEvent,
  type ReactNode,
} from "react";
import type { Issue, RunnerSession, ThreadSummary } from "@/api/types.ts";
import { Icon, IconButton, cn } from "@/design-system/index.ts";
import { clampFixedPaneWidth } from "@/design-system/primitives/splitPaneMath.ts";
import { isDirectDmRoom, roomAgent } from "@/features/shell/sidebarRooms.ts";
import { useWorkspaceSpaces } from "@/features/shell/spaces.ts";
import { PluginErrorBoundary } from "@/plugins/PluginErrorBoundary.tsx";
import { safeContributionCall, safeContributionMatch, useRoomInspectorPanels } from "@/plugins/contributionSockets.tsx";
import { useTasksState } from "@/plugins/tasks/tasksStateStore.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { ContextTabView } from "./ContextTabView.tsx";
import { demoThreadsForRoom } from "./demoData.ts";
import {
  SIDEBAR_LIST_DEFAULT_PX,
  SIDEBAR_MIN_CHAT_PX,
  SIDEBAR_MIN_PX,
  SIDEBAR_THREAD_DEFAULT_PX,
  clearRoomSidebarInspectAgent,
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
import { ThreadPane } from "./ThreadPane.tsx";
import { TeamRoutinesPanel } from "./TeamRoutinesPanel.tsx";
import { ThreadsListView } from "./ThreadsListView.tsx";
import { tryThreadRoute } from "./sendToThread.ts";
import { collectChannelThreads, collectSpaceIssues, filterAndGroupThreads, synthesizeActiveThread } from "./threadModel.ts";

const LazyGroupInfoInspector = lazy(() => import("./GroupInfoInspector.tsx").then((m) => ({ default: m.GroupInfoInspector })));

const EMPTY_ISSUES: readonly Issue[] = [];
const EMPTY_SESSIONS: readonly RunnerSession[] = [];
const TAB_BTN_CLS = "inline-flex h-7 items-center gap-1.5 rounded-[var(--eh-radius-md)] px-2.5 text-caption font-medium transition-colors";
const tabBtnCls = (active: boolean) =>
  cn(
    TAB_BTN_CLS,
    active
      ? "border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] text-[var(--eh-text)]"
      : "border border-transparent text-[var(--eh-text-muted)] hover:bg-[var(--eh-hover)] hover:text-[var(--eh-text)]",
  );

function useRoomCollectedThreads(
  roomId: number,
  extraTasks?: readonly Issue[],
  extraSessions?: readonly RunnerSession[],
  canonicalThreads?: readonly ThreadSummary[] | null,
  edits?: ReturnType<typeof useRoomPreviewEdits>,
) {
  const state = useWorkspace((s) => s.state);
  const taskLiveById = useTasksState((s) => s.taskLiveById);
  const roomMessages = useWorkspace((s) => s.roomMessages[roomId]);
  const threads = useMemo(
    () =>
      collectChannelThreads({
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
        canonicalThreads,
        edits,
      }),
    [canonicalThreads, edits, extraSessions, extraTasks, roomId, roomMessages, state, taskLiveById],
  );
  return { state, threads };
}

export interface RoomRightSidebarSplitProps {
  roomId: number;
  isMac: boolean;
  onOpenExternal: (url: string) => void;
  /** Optional Linux Electron window buttons rendered at the far right of the sidebar header when open. */
  linuxControls?: ReactNode;
  /**
   * The W1 layout: the room's header, given apart from the chat (`children` is then the chat below it). The header runs
   * across the chat and the sidebar (Context, routines, the threads list); with a thread open the list takes the chat's
   * place under it and the thread is its own pane with its own header (W1.2). Left out: the header stays in `children`
   * and the sidebar keeps its own tab bar.
   */
  header?: ReactNode;
  children: ReactNode;
}

/** W1.5's routines panel is a touch narrower than the threads list and Context. */
const TEAM_PANEL_PX = 432;

/**
 * Resizable right sidebar split pane (`440px` for Threads list / Context, gliding smoothly to `600px` when drilling
 * into an open thread, plus draggable seam grip, expand toggle `↗`, and collapse button).
 */
export function RoomRightSidebarSplit({ roomId, onOpenExternal, linuxControls, header, children }: RoomRightSidebarSplitProps) {
  const w1 = header !== undefined;
  const store = useWorkspaceStoreApi();
  const connectionMode = useWorkspace((s) => s.connectionMode);

  const expanded = useRoomSidebar((s) => s.expanded);
  const listWidthPx = useRoomSidebar((s) => s.listWidthPx);
  const threadWidthPx = useRoomSidebar((s) => s.threadWidthPx);
  const demoVariant = useRoomSidebar((s) => s.demoVariant);
  const roomState = useRoomSidebarRoom(roomId);
  const edits = useRoomPreviewEdits(roomId);

  const containerRef = useRef<HTMLDivElement | null>(null);
  const [containerNode, setContainerNode] = useState<HTMLDivElement | null>(null);
  const setContainerRef = useCallback((node: HTMLDivElement | null) => {
    containerRef.current = node;
    setContainerNode(node);
  }, []);
  const [containerWidth, setContainerWidth] = useState(1280);
  const [dragging, setDragging] = useState(false);
  const [creatingThread, setCreatingThread] = useState(false);
  const [extraTasks, setExtraTasks] = useState<Issue[]>([]);
  const [extraSessions, setExtraSessions] = useState<RunnerSession[]>([]);
  const [canonicalThreads, setCanonicalThreads] = useState<ThreadSummary[] | null>(null);
  const [refreshTick, setRefreshTick] = useState(0);
  const [scopeOverride, setScopeOverride] = useState<"room" | "issues" | null>(null);
  const taskLiveById = useTasksState((s) => s.taskLiveById);
  const { sharedSpaces, activeSpaceId } = useWorkspaceSpaces();

  const isPreview = connectionMode === "preview";
  const isDemo = isPreview && isRightSidebarDemo(demoVariant);
  const { state, threads: collectedThreads } = useRoomCollectedThreads(roomId, extraTasks, extraSessions, canonicalThreads, edits);
  const currentRoom = state?.rooms?.find((r) => r.id === roomId);
  const isIssuesRoom = Boolean(
    currentRoom && currentRoom.task == null && currentRoom.kind !== "direct" && currentRoom.name.trim().toLowerCase() === "issues",
  );
  const effectiveScope: "room" | "issues" = isIssuesRoom ? "issues" : (scopeOverride ?? "room");
  const spaceIssues = useMemo(
    () =>
      collectSpaceIssues({
        spaceId: activeSpaceId,
        hasSharedSpaces: sharedSpaces.length > 0,
        issues: state?.issues ?? EMPTY_ISSUES,
        rooms: state?.rooms ?? [],
        agents: state?.agents,
        executions: state?.executions,
        approvals: state?.approvals,
        taskLiveById,
      }),
    [activeSpaceId, sharedSpaces.length, state?.agents, state?.approvals, state?.executions, state?.issues, state?.rooms, taskLiveById],
  );
  const isDirectDm = isDirectDmRoom(currentRoom, state?.agents);
  const dmAgent = roomAgent(roomId, state?.rooms ?? [], state?.agents);
  const roomName = currentRoom?.name ?? (roomId === 1 ? "OpenSecond" : `Channel ${roomId}`);
  const inspectorPanels = useRoomInspectorPanels();

  const inspectorCtx = useMemo(
    () => ({
      roomId,
      agentId: roomState.inspectAgentId ?? (isDirectDm && dmAgent ? dmAgent.id : null),
      isDirectDm,
      canReturnToGroup: !isDirectDm && roomState.inspectAgentId !== null,
    }),
    [dmAgent, isDirectDm, roomId, roomState.inspectAgentId],
  );
  const matchedInspector = useMemo(
    () => inspectorPanels.find((entry) => safeContributionMatch(entry.value, inspectorCtx)) ?? null,
    [inspectorCtx, inspectorPanels],
  );
  const inspectorNode = useMemo(() => {
    if (!matchedInspector) return null;
    const res = safeContributionCall(() => matchedInspector.value.render(inspectorCtx));
    return res === false ? null : res;
  }, [inspectorCtx, matchedInspector]);

  const infoPanel =
    matchedInspector && inspectorNode !== null ? (
      <PluginErrorBoundary
        pluginId={matchedInspector.pluginId}
        pluginName={matchedInspector.pluginId}
        slotId={`room-inspector:${matchedInspector.value.id}`}
      >
        {inspectorNode}
      </PluginErrorBoundary>
    ) : roomState.inspectAgentId || (isDirectDm && dmAgent) ? (
      <div data-testid="agent-info-unavailable" className="flex flex-col gap-2 p-5 text-caption text-[var(--eh-text-muted)]">
        <div className="flex items-center justify-between">
          <span className="text-list font-semibold text-[var(--eh-text)]">{dmAgent?.name ?? roomName}</span>
          {!isDirectDm && roomState.inspectAgentId !== null && (
            <button
              type="button"
              onClick={() => clearRoomSidebarInspectAgent(roomId)}
              className="text-caption font-medium text-[var(--eh-text)] hover:underline"
            >
              Back to group
            </button>
          )}
        </div>
        <p>Enable Bots &amp; Teammates in Settings &gt; Extensions to inspect teammate profiles.</p>
      </div>
    ) : (
      <Suspense fallback={<div className="p-5 text-caption text-[var(--eh-text-faint)]">Loading…</div>}>
        <LazyGroupInfoInspector roomId={roomId} roomName={roomName} />
      </Suspense>
    );

  useEffect(() => {
    const node = containerNode;
    if (!node || typeof ResizeObserver === "undefined") return undefined;
    const measure = () => {
      if (node.clientWidth > 0) setContainerWidth(node.clientWidth);
    };
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(node);
    return () => ro.disconnect();
  }, [containerNode]);

  // Hydrate room threads via canonical `/api/threads`, falling back cleanly on older servers.
  useEffect(() => {
    const client = store.getState().getClient();
    if (!client || isPreview) return undefined;
    let cancelled = false;
    tryThreadRoute(
      "list",
      client.listThreads &&
        (() =>
          client.listThreads({ channelId: roomId, includeArchived: true }).then((page) => {
            if (!cancelled && Array.isArray(page.threads)) setCanonicalThreads(page.threads);
          })),
      () =>
        Promise.all([
          client.listTasks({ channelId: roomId, closed: true }).catch(() => null),
          client.listSessions({ room: roomId }).catch(() => null),
        ]).then(([tasks, sessions]) => {
          if (cancelled) return;
          if (Array.isArray(tasks)) setExtraTasks(tasks);
          if (Array.isArray(sessions)) setExtraSessions(sessions);
        }),
    ).catch(() => undefined);
    return () => {
      cancelled = true;
    };
  }, [isPreview, refreshTick, roomId, store]);

  const threads = useMemo(
    () => (isDemo ? demoThreadsForRoom(roomId, demoVariant, edits) : effectiveScope === "issues" ? spaceIssues : collectedThreads),
    [collectedThreads, demoVariant, edits, effectiveScope, isDemo, roomId, spaceIssues],
  );

  const activeThread = useMemo(() => {
    if (!roomState.activeThreadId) return null;
    return threads.find((t) => t.id === roomState.activeThreadId) ?? synthesizeActiveThread(roomState.activeThreadId, roomId, state);
  }, [roomId, roomState.activeThreadId, state, threads]);

  const grouped = useMemo(() => filterAndGroupThreads(threads, "", "all"), [threads]);

  const isThreadMode = activeThread != null;
  const maxWidthPx = Math.max(SIDEBAR_MIN_PX, Math.min(900, containerWidth - SIDEBAR_MIN_CHAT_PX));
  const defaultWidthPx = isThreadMode ? SIDEBAR_THREAD_DEFAULT_PX : SIDEBAR_LIST_DEFAULT_PX;
  const rawTargetWidth = expanded
    ? isThreadMode
      ? containerWidth
      : Math.max(SIDEBAR_THREAD_DEFAULT_PX, Math.min(820, containerWidth - SIDEBAR_MIN_CHAT_PX))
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

  const clampedWidth =
    expanded && isThreadMode
      ? containerWidth
      : clampWidth(w1 && roomState.tab === "team" && !isThreadMode ? TEAM_PANEL_PX : rawTargetWidth);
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

  const threadDetail = activeThread ? (
    <ThreadPane
      roomId={roomId}
      parentRoomName={roomName}
      thread={activeThread}
      expanded={expanded}
      onToggleExpand={() => setRoomSidebarExpanded(!expanded)}
      onBack={() => {
        closeRoomSidebarThread(roomId);
        if (w1) setRoomSidebarOpen(false);
      }}
      onCloseSidebar={() => setRoomSidebarOpen(false)}
      onOpenExternal={onOpenExternal}
      onRefreshThreads={() => setRefreshTick((t) => t + 1)}
      linuxControls={linuxControls}
      layout={w1 ? "w1" : "panel"}
    />
  ) : null;

  const threadsList = (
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
      activeThreadId={activeThread?.id ?? null}
      onStartCreate={w1 ? () => setCreatingThread(true) : undefined}
      issuesMode={effectiveScope === "issues"}
      scopeMode={effectiveScope}
      onScopeChange={(next) => setScopeOverride(next)}
      hideScopeToggle={isIssuesRoom}
    />
  );

  const resizer = (showGrip = false) => (
    <div
      key="resizer"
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
      className={cn(
        "group relative z-20 -mx-[6px] flex w-[12px] shrink-0 cursor-col-resize select-none justify-center focus-visible:outline-none",
        showGrip && "items-center",
      )}
    >
      <div
        className={cn(
          "h-full w-px transition-colors duration-150",
          dragging
            ? "bg-[var(--eh-border-heavy)]"
            : "bg-[var(--eh-border-subtle)] group-hover:bg-[var(--eh-border)] group-focus-visible:bg-[var(--eh-border-heavy)]",
        )}
      />
      {showGrip && (
        <span
          aria-hidden="true"
          className={cn(
            "pointer-events-none absolute h-9 w-[3px] rounded-full transition-colors duration-150",
            dragging ? "bg-[var(--eh-text-muted)]" : "bg-[var(--eh-border)]/80 group-hover:bg-[var(--eh-border-heavy)]",
          )}
        />
      )}
    </div>
  );

  if (w1 && activeThread) {
    // Version 1 ("the same chat, one level in"): thread opens beside the main chat and can expand wide.
    return (
      <div ref={setContainerRef} data-layout="w1" className="flex min-h-0 min-w-0 flex-1 overflow-hidden">
        <div key="w1-chat-col" className={cn("flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden", expanded && "hidden")}>
          {header}
          <div className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden">{children}</div>
        </div>
        {!expanded && resizer()}
        <aside
          data-testid="room-right-sidebar"
          data-mode="thread"
          data-width-px={expanded ? containerWidth : clampedWidth}
          style={expanded ? undefined : { width: clampedWidth }}
          aria-label="Thread"
          className={cn(
            "flex h-full min-h-0 flex-col overflow-hidden bg-[var(--eh-bg)]",
            expanded ? "min-w-0 flex-1" : "shrink-0 border-l border-[var(--eh-border-subtle)]",
          )}
        >
          {threadDetail}
        </aside>
      </div>
    );
  }

  if (w1) {
    // W1.3 / W1.5: one header across the chat and the sidebar; the sidebar under it has no tab bar of its own.
    return (
      <div ref={setContainerRef} data-layout="w1" className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden">
        {header}
        <div key="w1-body" className="flex min-h-0 min-w-0 flex-1 overflow-hidden">
          <div className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden">{children}</div>
          {resizer()}
          <aside
            data-testid="room-right-sidebar"
            data-mode={roomState.tab}
            data-width-px={clampedWidth}
            aria-label={
              roomState.tab === "info"
                ? isDirectDm || roomState.inspectAgentId
                  ? "Agent info"
                  : "Group info"
                : roomState.tab === "team"
                  ? "What they own and routines"
                  : roomState.tab === "context"
                    ? "Context"
                    : "Threads"
            }
            style={{ width: `${clampedWidth}px` }}
            className={cn(
              "flex h-full min-h-0 shrink-0 flex-col overflow-hidden bg-[var(--eh-bg)]",
              !dragging && "transition-[width] duration-200 ease-[var(--eh-ease)]",
            )}
          >
            {roomState.tab === "info" ? (
              infoPanel
            ) : roomState.tab === "context" ? (
              <ContextTabView roomId={roomId} roomName={roomName} threads={threads} onOpenExternal={onOpenExternal} layout="w1" />
            ) : roomState.tab === "team" ? (
              <TeamRoutinesPanel roomId={roomId} onClose={() => setRoomSidebarOpen(false)} />
            ) : (
              threadsList
            )}
          </aside>
        </div>
      </div>
    );
  }

  return (
    <div ref={setContainerRef} className="flex min-h-0 min-w-0 flex-1 overflow-hidden">
      <div className={cn("flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden", expanded && isThreadMode && "hidden")}>{children}</div>

      {/* Subtle draggable seam grip */}
      {!(expanded && isThreadMode) && resizer(true)}

      {/* Right sidebar pane */}
      <aside
        data-testid="room-right-sidebar"
        data-mode={activeThread ? "thread" : roomState.tab}
        data-width-px={clampedWidth}
        aria-label="Threads and context"
        style={expanded && isThreadMode ? undefined : { width: `${clampedWidth}px` }}
        className={cn(
          "flex h-full min-h-0 flex-col overflow-hidden bg-[var(--eh-bg)]",
          expanded && isThreadMode ? "min-w-0 flex-1 basis-0" : "shrink-0",
          !dragging && "transition-[width] duration-200 ease-[var(--eh-ease)]",
        )}
      >
        {activeThread ? (
          threadDetail
        ) : (
          <>
            <header className="flex h-[46px] shrink-0 items-center justify-between gap-2 border-b border-[var(--eh-border-subtle)] px-3">
              <div className="flex min-w-0 items-center gap-1">
                <button
                  type="button"
                  data-testid="sidebar-tab-threads"
                  aria-pressed={roomState.tab === "threads"}
                  onClick={() => setRoomSidebarTab(roomId, "threads")}
                  className={tabBtnCls(roomState.tab === "threads")}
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
                  className={tabBtnCls(roomState.tab === "context")}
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

            {roomState.tab === "info" ? (
              infoPanel
            ) : roomState.tab === "context" ? (
              <ContextTabView roomId={roomId} roomName={roomName} threads={threads} onOpenExternal={onOpenExternal} />
            ) : roomState.tab === "team" ? (
              <TeamRoutinesPanel roomId={roomId} onClose={() => setRoomSidebarOpen(false)} />
            ) : (
              threadsList
            )}
          </>
        )}
      </aside>
    </div>
  );
}

/** Lazy-loaded wrapper used by `TaskSplitPane` so `threadModel` and `ThreadPane` stay inside the sidebar chunk. */
export function TaskSplitThreadPane({
  roomId,
  taskId,
  onToggleExpand,
  onClose,
  onOpenExternal,
}: {
  roomId: number;
  taskId: number;
  onToggleExpand: () => void;
  onClose: () => void;
  onOpenExternal: (url: string) => void;
}) {
  const { state, threads } = useRoomCollectedThreads(roomId);
  const parentRoomName = state?.rooms?.find((r) => r.id === roomId)?.name ?? (roomId === 1 ? "OpenSecond" : `Channel ${roomId}`);
  const thread = threads.find((t) => t.id === `task:${taskId}`) ?? synthesizeActiveThread(`task:${taskId}`, roomId, state)!;

  return (
    <ThreadPane
      roomId={roomId}
      parentRoomName={parentRoomName}
      thread={thread}
      expanded={false}
      onToggleExpand={onToggleExpand}
      onBack={onClose}
      onCloseSidebar={onClose}
      onOpenExternal={onOpenExternal}
      closeTestId="task-split-close"
      titleTestId="task-split-title"
    />
  );
}
