import { Suspense, lazy, useMemo, useState, type ReactNode } from "react";
import type { ChatMsg, OpenSecondState } from "@/api/types.ts";
import { routeTitle } from "@/app/routes.ts";
import { OWN_HEADER_ROUTES } from "./ownHeaderRoutes.ts";
import {
  Badge,
  Button,
  CastTile,
  Dialog,
  DropdownMenu,
  IconButton,
  Input,
  cn,
  Icon,
  type MenuEntry,
  type TeammateRole,
  useToast,
} from "@/design-system/index.ts";
import { AgentRosterPopover } from "@/features/chat/AgentRosterPopover.tsx";
import { ThreadRing } from "@/features/chat/RoomIsland.tsx";
import { showIsland, useRoomIsland } from "@/features/chat/roomIslandStore.ts";
import { openOrCreateAgentDm } from "@/features/teammates/openAgentDm.ts";
import { useWorkStripState } from "@/features/workStrip/workStripStore.ts";
import type { PlatformInfo } from "@/shared/ipc.ts";
import { effectiveNotificationMode } from "@/state/roomNotifications.ts";
import { fireAndForget } from "@/features/phase3Data.ts";

// Icon & notifications opens rarely: it loads the first time it does.
const RoomNotificationModal = lazy(() =>
  import("@/features/notifications/RoomNotificationModal.tsx").then((m) => ({ default: m.RoomNotificationModal })),
);
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import {
  openRoomSidebarAgentInfo,
  openRoomSidebarGroupInfo,
  openRoomSidebarTab,
  setRoomSidebarOpen,
  useRoomSidebar,
  useRoomSidebarOpenTab,
  useRoomSidebarThreadOpen,
} from "@/features/chat/sidebar/roomSidebarStore.ts";
const LazyDeleteChannelDialog = lazy(() => import("./ChannelDialogs.tsx").then((m) => ({ default: m.DeleteChannelDialog })));
const LazyMoveDeviceDialog = lazy(() => import("@/features/chat/MoveDeviceDialog.tsx").then((m) => ({ default: m.MoveDeviceDialog })));
import { canDeleteChannel, isStarred } from "./channels.ts";
import { MAIN_AGENT_ID, agentDmRoomId, isDirectDmRoom, listSidebarRooms } from "./sidebarRooms.ts";
import { SunMoonToggle } from "./SunMoonToggle.tsx";
import { castRoleFor } from "./castRole.ts";
import { useShellCounts } from "./useShellCounts.ts";
import { useScopeActions } from "./useScopeActions.ts";
import { useWorkspaceSpaces } from "./spaces.ts";
import { isIssuesChannel, issuesChannelSummary } from "@/features/issues/issuesChannel.ts";
import { DesktopGroupAvatar, type DesktopGroupFace } from "@/features/issues/IssueIcons.tsx";
import { useIssuesBoardStore, useIssuesRoomView } from "@/features/issues/issuesBoardStore.ts";

export interface WorkspaceHeaderProps {
  isMac: boolean;
  platform?: PlatformInfo;
  hideWindowControls?: boolean;
  onMinimize?: () => void;
  onToggleMaximize?: () => void;
  onClose?: () => void;
}

/** The teammates working in a room: everyone for the Lead's chat, the channel's own roster elsewhere, none in a 1:1. */
export function roomTeammates(
  state: Pick<OpenSecondState, "agents" | "rooms"> | null | undefined,
  roomId: number,
  mainRoomId: number,
): { id: string; name: string; role: TeammateRole }[] {
  const agents = state?.agents ?? [];
  if (agents.some((a) => a.id !== MAIN_AGENT_ID && (a.dmRoomId ?? a.room) === roomId)) return [];
  const room = state?.rooms?.find((r) => r.id === roomId);
  const ids =
    roomId === mainRoomId
      ? agents.filter((a) => a.id !== MAIN_AGENT_ID && a.enabled).map((a) => a.id)
      : (room?.agents ?? []).map((a) => a.agent).filter((id) => id !== MAIN_AGENT_ID);
  return ids.map((id) => {
    const agent = agents.find((a) => a.id === id);
    const named = room?.agents?.find((a) => a.agent === id)?.name;
    const name = agent?.name ?? named ?? id;
    return { id, name, role: castRoleFor({ id, name }) };
  });
}

/** The threads a room's chat opened that are still going, and whether one waits on you. */
export function openThreadsOf(messages: readonly ChatMsg[]): { count: number; waiting: boolean } {
  const seen = new Map<string, string>();
  for (const m of messages) {
    for (const t of m.threads ?? []) seen.set(t.task > 0 ? `task:${t.task}` : `room:${t.room}`, t.status);
  }
  const open = [...seen.values()].filter((status) => status !== "done" && status !== "canceled");
  return { count: open.length, waiting: open.includes("waiting") };
}

function teammatesLine(n: number): string | null {
  return n > 0 ? `${n} ${n === 1 ? "teammate" : "teammates"}` : null;
}

function routeSubtitle(kind: string, needsCount: number): string | null {
  if (kind === "needs") return needsCount > 0 ? `${needsCount} ${needsCount === 1 ? "thing" : "things"}` : null;
  return null;
}

function HeaderTab({ on, onClick, testId, children }: { on: boolean; onClick: () => void; testId: string; children: ReactNode }) {
  return (
    <button
      type="button"
      role="tab"
      aria-selected={on}
      data-testid={testId}
      onClick={onClick}
      className={cn(
        "flex items-center gap-[7px] rounded-full px-3.5 text-tab transition-colors duration-150 focus-visible:outline-2 focus-visible:outline-[var(--eh-focus-ring)]",
        on
          ? "bg-[var(--eh-card-bg)] font-semibold text-[var(--eh-text)] shadow-[0_0_0_1px_var(--eh-border)]"
          : "font-medium text-[var(--eh-text-muted)] hover:text-[var(--eh-text)]",
      )}
    >
      {children}
    </button>
  );
}

/**
 * The 60px header (W1): the chat's name, "· 4 teammates" and their faces; on the right the Threads | Context switch for
 * the right sidebar and the Morning / Evening switch. The name opens the channel's actions.
 */
export function WorkspaceHeader({
  isMac,
  platform,
  hideWindowControls = false,
  onMinimize,
  onToggleMaximize,
  onClose,
}: WorkspaceHeaderProps) {
  const store = useWorkspaceStoreApi();
  const route = useWorkspace((s) => s.route);
  const canGoBack = useWorkspace((s) => s.history.length > 0);
  const state = useWorkspace((s) => s.state);
  const activeRoom = useWorkspace((s) => s.activeRoom);
  const roomSidebarOpen = useRoomSidebar((s) => s.open);
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const failover = useWorkspace((s) => s.failover);
  const roomNotificationsByRoom = useWorkspace((s) => s.roomNotificationsByRoom);
  const [notifModalOpen, setNotifModalOpen] = useState(false);
  const [deleteOpen, setDeleteOpen] = useState(false);
  const [moveDeviceOpen, setMoveDeviceOpen] = useState(false);
  const [spinOutOpen, setSpinOutOpen] = useState(false);
  const [spinOutTitle, setSpinOutTitle] = useState("");
  const [spinningOut, setSpinningOut] = useState(false);
  const { pushToast } = useToast();

  const isRoom = route.kind === "room";
  const mainRoomId = listSidebarRooms(state?.rooms ?? [], state?.agents).mainRoom?.id ?? 1;
  const room = state?.rooms?.find((r) => r.id === activeRoom) ?? state?.rooms?.[0];
  const roomNotifPrefs = isRoom ? (roomNotificationsByRoom[activeRoom] ?? room?.notifications ?? state?.roomNotifications ?? null) : null;
  const effNotifMode = effectiveNotificationMode(roomNotifPrefs);
  const island = useRoomIsland(activeRoom);
  // The room's work strip, when open above the card, already shows its live work.
  const stripOpen = useWorkStripState((s) => s.openRoom === activeRoom);
  // An external agent's own room goes by the agent's name, as in its Space.
  const dmAgent = state?.agents?.find((a) => agentDmRoomId(a) === activeRoom);
  const isDirectDm = isDirectDmRoom(room, state?.agents);
  const agentName = dmAgent && dmAgent.id !== MAIN_AGENT_ID ? dmAgent.name : undefined;
  const starred = isStarred(state, activeRoom);
  const scopeActions = useScopeActions();
  const titleText = isRoom
    ? (agentName ?? room?.name ?? `Channel #${activeRoom}`)
    : route.kind === "needs"
      ? "Waiting for your yes"
      : routeTitle(route, state);

  const { needsCount } = useShellCounts();
  const { sharedSpaces, activeSpaceId } = useWorkspaceSpaces();
  const openTab = useRoomSidebarOpenTab(activeRoom);
  // With a thread open (W1.2) the thread pane carries the Morning / Evening switch, and the header stays short.
  const threadOpen = useRoomSidebarThreadOpen(activeRoom) && roomSidebarOpen;
  const roomMessages = useWorkspace((s) => s.roomMessages[activeRoom]);
  const activeUrl = useWorkspace((s) => s.activeUrl);
  const isIssuesRoom = isIssuesChannel(room);
  const issuesView = useIssuesRoomView(activeRoom);
  const boardCounts = useIssuesBoardStore((s) => s.boardCountsBySpace[`${activeUrl}:${activeSpaceId}`]);
  const issuesBadge = useMemo(() => {
    if (!isIssuesRoom) return null;
    if (boardCounts) {
      return {
        openCount: boardCounts.openCount,
        needsCount: boardCounts.needsCount,
        preview: "",
      };
    }
    return issuesChannelSummary(state?.issues, activeSpaceId, sharedSpaces.length > 0);
  }, [activeSpaceId, boardCounts, isIssuesRoom, sharedSpaces.length, state?.issues]);
  const issuesFaces = useMemo<DesktopGroupFace[]>(() => {
    if (!isIssuesRoom) return [];
    const enabled = (state?.agents ?? []).filter((a) => a.enabled);
    const ordered = [...enabled].sort((a, b) => Number(b.id === MAIN_AGENT_ID) - Number(a.id === MAIN_AGENT_ID));
    return ordered.slice(0, 4).map((a) => ({ id: a.id, name: a.name, role: castRoleFor(a) }));
  }, [isIssuesRoom, state?.agents]);
  const threads = useMemo(() => {
    if (issuesBadge) {
      return { count: issuesBadge.needsCount > 0 ? issuesBadge.needsCount : issuesBadge.openCount, waiting: issuesBadge.needsCount > 0 };
    }
    return openThreadsOf(roomMessages ?? []);
  }, [issuesBadge, roomMessages]);
  const teammates = useMemo(() => roomTeammates(state, activeRoom, mainRoomId), [state, activeRoom, mainRoomId]);
  // A channel with only the Lead in it still shows its face, so its roster stays one click away.
  const isChannel = activeRoom !== mainRoomId && !isDirectDm && (state?.rooms ?? []).some((r) => r.id === activeRoom);
  const stackFaces = useMemo<{ id: string; name: string; role: TeammateRole }[]>(
    () => (teammates.length > 0 || !isChannel ? teammates : [{ id: MAIN_AGENT_ID, name: "Lead", role: "lead" }]),
    [teammates, isChannel],
  );
  const pickTab = (tab: "threads" | "context") => {
    if (roomSidebarOpen && openTab === tab) setRoomSidebarOpen(false);
    else openRoomSidebarTab(activeRoom, tab);
  };

  const isWin = Boolean(platform?.isElectron && platform.platform === "win32");
  const isLinuxElectron = Boolean(platform?.isElectron && platform.platform === "linux");

  const degradedBadge =
    connectionMode === "no_internet"
      ? { label: "No internet", tone: "warn" as const }
      : connectionMode === "offline"
        ? { label: "Offline", tone: "danger" as const }
        : connectionMode === "reconnecting"
          ? { label: failover?.health === "slow_connecting" ? "Slow connection · Reconnecting…" : "Reconnecting…", tone: "warn" as const }
          : connectionMode === "fallback"
            ? { label: "Fallback", tone: "warn" as const }
            : null;

  const deletable = isRoom && canDeleteChannel(room, { mainId: mainRoomId, agents: state?.agents });
  const channelMenuItems: MenuEntry[] = [
    ...(room && !isDirectDm
      ? [
          {
            id: "group-info",
            label: "Group info",
            icon: <Icon name="users" className="h-3.5 w-3.5" />,
            onSelect: () => openRoomSidebarGroupInfo(activeRoom),
          },
        ]
      : []),
    ...(room && isDirectDm && dmAgent
      ? [
          {
            id: "agent-info",
            label: `Agent info (${dmAgent.name})`,
            icon: <Icon name="user" className="h-3.5 w-3.5" />,
            onSelect: () => openRoomSidebarAgentInfo(activeRoom, dmAgent.id),
          },
        ]
      : []),
    ...(room
      ? [
          {
            id: "star",
            label: starred ? "Unstar" : "Star",
            icon: (
              <Icon name="star" weight={starred ? "fill" : "regular"} className={cn("h-3.5 w-3.5", starred && "text-[var(--eh-warn)]")} />
            ),
            onSelect: () => fireAndForget(scopeActions.toggleStar(activeRoom)),
          },
        ]
      : []),
    {
      id: "notifications",
      label: "Notifications…",
      icon: (
        <Icon name={effNotifMode === "muted" ? "bell-off" : effNotifMode === "important" ? "bell-ring" : "bell"} className="h-3.5 w-3.5" />
      ),
      onSelect: () => setNotifModalOpen(true),
    },
    {
      id: "run-on-device",
      label: "Run on device…",
      icon: <Icon name="laptop" className="h-3.5 w-3.5" />,
      onSelect: () => store.getState().openTaskLauncher({ mode: "run" }),
    },
    ...(isDirectDm && dmAgent
      ? [
          {
            id: "spin-out-thread",
            label: `New thread with ${dmAgent.name}…`,
            icon: <Icon name="git-branch" className="h-3.5 w-3.5" />,
            onSelect: () => {
              setSpinOutTitle("");
              setSpinOutOpen(true);
            },
          },
        ]
      : []),
    {
      id: "node",
      label: "Node card & links",
      icon: <Icon name="info" className="h-3.5 w-3.5" />,
      onSelect: () => store.getState().navigate({ kind: "nodeDetails", roomId: activeRoom }),
    },
    ...(deletable && room
      ? [
          { kind: "separator" as const, id: "sep-delete" },
          {
            id: "delete-channel",
            label: "Delete channel…",
            icon: <Icon name="trash" className="h-3.5 w-3.5" />,
            danger: true,
            onSelect: () => setDeleteOpen(true),
          },
        ]
      : []),
  ];

  // Pages that draw their own header (W3–W8: Work, Tasks, Tools, Settings, Apps) skip this bar; Linux keeps it for its window buttons.
  if (!isLinuxElectron && OWN_HEADER_ROUTES.has(route.kind)) return null;

  const subtitle = isRoom ? (isDirectDm || isIssuesRoom ? null : teammatesLine(teammates.length)) : routeSubtitle(route.kind, needsCount);
  const deviceLabel = isRoom && room ? room.deviceName?.trim() || (room.deviceIsCloud ? "Cloud" : null) : null;
  const canMoveDevice = isRoom && Boolean(room) && activeRoom !== mainRoomId && !isIssuesRoom;
  const hasDiff = Boolean(isRoom && room && (room.diffAdded != null || room.diffRemoved != null));
  const hasMeta = Boolean(isRoom && room && (room.projectName || deviceLabel || room.branch || hasDiff || room.prNumber != null));

  const title = <h2 className="truncate text-header font-semibold tracking-[-0.015em] text-[var(--eh-text)]">{titleText}</h2>;

  const header = (
    <header
      data-testid="workspace-header"
      className={cn(
        "eh-drag-region relative z-20 flex h-[60px] shrink-0 select-none items-center gap-3.5 border-b border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] pr-5 pl-7",
        isWin && "pr-[140px]",
      )}
    >
      <div className="eh-no-drag flex min-w-0 items-center gap-2 text-body-lg">
        {canGoBack && (
          <IconButton
            size="sm"
            variant="ghost"
            aria-label="Back"
            tooltip={`Back (${isMac ? "⌘[" : "Ctrl+["})`}
            icon={<Icon name="arrow-left" className="h-3.5 w-3.5" />}
            onClick={() => store.getState().goBack()}
            className="-ml-2"
          />
        )}

        {isRoom && isIssuesRoom && <DesktopGroupAvatar faces={issuesFaces} size={28} showRing={false} data-testid="issues-header-avatar" />}

        {isRoom ? (
          <DropdownMenu
            align="start"
            aria-label="Channel actions"
            items={channelMenuItems}
            trigger={({ toggle, ...aria }) => (
              <button
                type="button"
                data-testid="room-actions-trigger"
                aria-label={`${titleText}: channel actions`}
                onClick={toggle}
                {...aria}
                className="min-w-0 rounded-[8px] focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--eh-focus-ring)]"
              >
                {title}
              </button>
            )}
          />
        ) : (
          title
        )}

        {isRoom && isIssuesRoom && issuesBadge && issuesBadge.needsCount > 0 && (
          <em data-testid="issues-header-needs-count" className="text-row font-medium not-italic text-[var(--eh-ring-needs)]">
            {issuesBadge.needsCount} need{issuesBadge.needsCount === 1 ? "s" : ""} you
          </em>
        )}

        {subtitle && (
          <>
            <span aria-hidden="true" className="text-row text-[var(--eh-text-faint)]">
              ·
            </span>
            <span data-testid="workspace-header-subtitle" className="truncate text-row text-[var(--eh-text-faint)]">
              {subtitle}
            </span>
          </>
        )}

        {hasMeta && room && (
          <div
            data-testid="header-session-meta"
            className="flex min-w-0 items-center gap-1.5 text-caption text-[var(--eh-text-faint)] tabular-nums"
          >
            {room.projectName && <span className="truncate">{room.projectName}</span>}
            {deviceLabel &&
              (() => {
                const inner = (
                  <>
                    <span
                      aria-hidden="true"
                      className={cn(
                        "h-1.5 w-1.5 rounded-full",
                        room.deviceOnline === false ? "bg-[var(--eh-warn)]" : "bg-[var(--eh-success)]",
                      )}
                    />
                    {deviceLabel}
                  </>
                );
                const cls = cn(
                  "inline-flex shrink-0 items-center gap-1 rounded-full bg-[var(--eh-pressed)] px-1.5 text-[var(--eh-text-muted)]",
                  canMoveDevice && "hover:bg-[var(--eh-nav-hover)] hover:text-[var(--eh-text)]",
                );
                return canMoveDevice ? (
                  <button type="button" data-testid="header-device-pill" onClick={() => setMoveDeviceOpen(true)} className={cls}>
                    {inner}
                  </button>
                ) : (
                  <span data-testid="header-device-pill" className={cls}>
                    {inner}
                  </span>
                );
              })()}
            {room.branch && <span className="truncate">{room.branch}</span>}
            {hasDiff && (
              <span className="shrink-0">
                <span className="text-[var(--eh-success-text)]">{`+${room.diffAdded ?? 0}`}</span>{" "}
                <span className="text-[var(--eh-danger-text)]">{`-${room.diffRemoved ?? 0}`}</span>
              </span>
            )}
            {room.prNumber != null && (
              <span
                data-testid="header-pr-pill"
                className={cn(
                  "shrink-0 rounded-full bg-[var(--eh-pressed)] px-1.5 font-medium",
                  room.prState === "merged" ? "text-[var(--eh-success-text)]" : "text-[var(--eh-text-muted)]",
                )}
              >
                {`#${room.prNumber}${room.prState ? ` ${room.prState}` : ""}`}
              </span>
            )}
          </div>
        )}

        {isRoom && !isIssuesRoom && stackFaces.length > 0 && !threadOpen && (
          <AgentRosterPopover
            roomId={activeRoom}
            onShowRoutines={() => openRoomSidebarTab(activeRoom, activeRoom === mainRoomId ? "context" : "team")}
            renderTrigger={({ toggle, aria, working, label }) => (
              <button
                type="button"
                data-testid="room-roster-pill"
                data-working={working ? "true" : undefined}
                aria-label={label}
                title={stackFaces.map((t) => t.name).join(", ")}
                onClick={toggle}
                {...aria}
                className="ml-0.5 flex shrink-0 items-center rounded-[8px] focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--eh-focus-ring)]"
              >
                <span data-testid="header-cast-stack" className="flex">
                  {stackFaces.slice(0, 5).map((t) => (
                    <span key={t.id} className="-mr-[5px] block rounded-[9px] shadow-[0_0_0_2px_var(--eh-bg)]">
                      <CastTile role={t.role} size={24} radius={7} />
                    </span>
                  ))}
                </span>
                {working && (
                  <span
                    aria-hidden="true"
                    data-testid="room-roster-pill-working"
                    className="eh-working-dot ml-2.5 h-1.5 w-1.5 shrink-0 rounded-full bg-[var(--eh-success)]"
                  />
                )}
              </button>
            )}
          />
        )}

        {/* Live work tucked away with Hide: one quiet ring in the header brings the island back. */}
        {isRoom && !stripOpen && island.tucked && island.threads[0] && (
          <button
            type="button"
            data-testid="room-island-restore"
            aria-label={`Show live work (${island.threads.length})`}
            title="Show live work"
            onClick={() => showIsland(activeRoom)}
            className="ml-2 inline-flex h-7 shrink-0 items-center gap-1.5 rounded-full px-2 text-caption text-[var(--eh-text-muted)] hover:bg-[var(--eh-nav-hover)] hover:text-[var(--eh-text)]"
          >
            <ThreadRing thread={island.threads[0]} />
            {island.threads.length > 1 && <span className="tabular-nums">{island.threads.length}</span>}
          </button>
        )}

        {degradedBadge && (
          <Badge tone={degradedBadge.tone} dot>
            {degradedBadge.label}
          </Badge>
        )}
      </div>

      <span className="flex-1" />

      <div data-testid="workspace-header-actions" className="eh-no-drag flex shrink-0 items-center gap-3.5">
        {isRoom && isIssuesRoom ? (
          <>
            <div
              role="tablist"
              aria-label="Issues view"
              className="flex h-9 rounded-full border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] p-[3px]"
            >
              <HeaderTab
                testId="issues-view-board"
                on={issuesView === "board"}
                onClick={() => useIssuesBoardStore.getState().setIssuesRoomView(activeRoom, "board")}
              >
                Board
              </HeaderTab>
              <HeaderTab
                testId="issues-view-chat"
                on={issuesView === "chat"}
                onClick={() => useIssuesBoardStore.getState().setIssuesRoomView(activeRoom, "chat")}
              >
                Chat
              </HeaderTab>
            </div>
            {issuesView === "board" && (
              <Button
                size="sm"
                variant="secondary"
                data-testid="issues-report-button"
                onClick={() => useIssuesBoardStore.getState().setReportDialogOpen(true)}
                className="h-9 rounded-full px-3.5 text-tab"
              >
                Report something
              </Button>
            )}
          </>
        ) : isRoom ? (
          <div
            role="tablist"
            aria-label="Threads and context"
            className="flex h-9 rounded-full border border-[var(--eh-border-subtle)] bg-[var(--eh-surface-raised)] p-[3px]"
          >
            <HeaderTab testId="room-right-sidebar-toggle" on={roomSidebarOpen && openTab === "threads"} onClick={() => pickTab("threads")}>
              {threads.waiting && (
                <span aria-label="Something waits on you" role="img" className="h-[7px] w-[7px] rounded-full bg-[var(--eh-sun)]" />
              )}
              Threads
              {threads.count > 0 && <span className="font-medium text-[var(--eh-text-faint)] tabular-nums">{threads.count}</span>}
            </HeaderTab>
            <HeaderTab testId="room-context-tab" on={roomSidebarOpen && openTab === "context"} onClick={() => pickTab("context")}>
              Context
            </HeaderTab>
          </div>
        ) : null}

        {/* Morning or Evening: the one control the calm header keeps for the whole app. */}
        {!(isRoom && threadOpen) && <SunMoonToggle />}

        {isLinuxElectron && !hideWindowControls && (
          <div className="flex items-center gap-0.5">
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
            <IconButton
              size="sm"
              variant="ghost"
              aria-label="Close window"
              onClick={onClose}
              icon={<Icon name="x" className="h-3.5 w-3.5" />}
            />
          </div>
        )}
      </div>
    </header>
  );

  return (
    <>
      {header}
      {isRoom && notifModalOpen && (
        <Suspense fallback={null}>
          <RoomNotificationModal roomId={activeRoom} open={notifModalOpen} onOpenChange={setNotifModalOpen} />
        </Suspense>
      )}
      {deletable && room && deleteOpen && (
        <Suspense fallback={null}>
          <LazyDeleteChannelDialog open={deleteOpen} onOpenChange={setDeleteOpen} room={{ id: room.id, name: room.name }} />
        </Suspense>
      )}
      {canMoveDevice && room && moveDeviceOpen && (
        <Suspense fallback={null}>
          <LazyMoveDeviceDialog
            open={moveDeviceOpen}
            onOpenChange={setMoveDeviceOpen}
            roomId={activeRoom}
            currentDevice={room.deviceIsCloud ? "server" : room.deviceName}
            isCloud={room.deviceIsCloud}
          />
        </Suspense>
      )}
      {isDirectDm && dmAgent && (
        <Dialog
          open={spinOutOpen}
          onOpenChange={setSpinOutOpen}
          title={`New thread with ${dmAgent.name}`}
          description="Keep this 1:1 chat calm while work runs in a bounded thread."
          footer={
            <div className="flex justify-end gap-2">
              <Button size="sm" variant="ghost" onClick={() => setSpinOutOpen(false)}>
                Cancel
              </Button>
              <Button
                size="sm"
                variant="primary"
                loading={spinningOut}
                disabled={!spinOutTitle.trim()}
                onClick={() => {
                  const title = spinOutTitle.trim();
                  if (!title) return;
                  setSpinningOut(true);
                  openOrCreateAgentDm(store, dmAgent, { spinOutThread: { title, assignToSelf: true } })
                    .then(() => setSpinOutOpen(false))
                    .catch((err) =>
                      pushToast({
                        title: "Could not start thread",
                        description: err instanceof Error ? err.message : undefined,
                        tone: "danger",
                      }),
                    )
                    .finally(() => setSpinningOut(false));
                }}
              >
                Start thread
              </Button>
            </div>
          }
        >
          <Input
            label="Thread title"
            data-testid="dm-spinout-title-input"
            value={spinOutTitle}
            onChange={(e) => setSpinOutTitle(e.target.value)}
            placeholder="e.g. Audit retry headers"
          />
        </Dialog>
      )}
    </>
  );
}
