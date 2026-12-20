import { useState } from "react";
import type { PinnedMessage } from "@/api/types.ts";
import { routeTitle } from "@/app/routes.ts";
import { Badge, DropdownMenu, IconButton, cn, Icon } from "@/design-system/index.ts";
import { PinnedMessagesBar } from "@/features/chat/PinnedMessagesBar.tsx";
import { ThreadRing } from "@/features/chat/RoomIsland.tsx";
import { showIsland, useRoomIsland } from "@/features/chat/roomIslandStore.ts";
import { RoomIconBadge } from "@/features/notifications/RoomIconBadge.tsx";
import { RoomNotificationModal } from "@/features/notifications/RoomNotificationModal.tsx";
import { FocusToggle } from "@/features/workStrip/FocusToggle.tsx";
import { useWorkStripState } from "@/features/workStrip/workStripStore.ts";
import type { PlatformInfo } from "@/shared/ipc.ts";
import { effectiveNotificationMode, formatMuteRemaining, isDefaultRoomNotificationPrefs } from "@/state/roomNotifications.ts";
import { fireAndForget } from "@/features/phase3Data.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { toggleRoomSidebar, useRoomSidebar } from "@/features/chat/sidebar/roomSidebarStore.ts";
import { AgentRosterPopover } from "@/features/chat/AgentRosterPopover.tsx";
import { channelIcon, isBoundedScope, isStarred } from "./channels.ts";
import { MAIN_AGENT_ID, listSidebarRooms } from "./sidebarRooms.ts";
import { useScopeActions } from "./useScopeActions.ts";
import { ThemePopover } from "./ThemePopover.tsx";

const EMPTY_PINNED: readonly PinnedMessage[] = [];

export interface WorkspaceHeaderProps {
  isMac: boolean;
  platform?: PlatformInfo;
  hideWindowControls?: boolean;
  onMinimize?: () => void;
  onToggleMaximize?: () => void;
  onClose?: () => void;
}

/** 46px drag header with a light bottom divider on the inset panel: back, room/page title, quiet inline pins, search trigger, the room's model chip, and appearance popover. */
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
  const pinned = useWorkspace((s) => s.pinnedByRoom[activeRoom] ?? EMPTY_PINNED);
  const liveTurn = useWorkspace((s) => s.liveTurn);
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const roomNotificationsByRoom = useWorkspace((s) => s.roomNotificationsByRoom);
  const [notifModalOpen, setNotifModalOpen] = useState(false);

  const isRoom = route.kind === "room";
  const mainRoomId = listSidebarRooms(state?.rooms ?? [], state?.agents).mainRoom?.id ?? 1;
  const room = state?.rooms?.find((r) => r.id === activeRoom) ?? state?.rooms?.[0];
  const roomNotifPrefs = isRoom ? (roomNotificationsByRoom[activeRoom] ?? room?.notifications ?? state?.roomNotifications ?? null) : null;
  const effNotifMode = effectiveNotificationMode(roomNotifPrefs);
  const muteRemaining = formatMuteRemaining(roomNotifPrefs);
  const hasCustomNotifPrefs = Boolean(roomNotifPrefs && !isDefaultRoomNotificationPrefs(roomNotifPrefs));
  const notifTooltip =
    effNotifMode === "muted"
      ? `Notifications: Muted${muteRemaining ? ` (${muteRemaining})` : ""}`
      : effNotifMode === "important"
        ? "Notifications: Important only"
        : "Notifications: All messages";
  const isWorking = Boolean(liveTurn || (state?.room === activeRoom && state.busy));
  const island = useRoomIsland(activeRoom);
  // The room's work strip, when open above the card, already shows its live work.
  const stripOpen = useWorkStripState((s) => s.openRoom === activeRoom);
  // An external agent's own room goes by the agent's name, as in its Space.
  const agentName = state?.agents?.find((a) => a.id !== MAIN_AGENT_ID && a.room === activeRoom)?.name;
  const starred = isStarred(state, activeRoom);
  const scopeActions = useScopeActions();
  const titleText = isRoom ? (agentName ?? room?.name ?? `Channel #${activeRoom}`) : routeTitle(route, state);

  const isWin = Boolean(platform?.isElectron && platform.platform === "win32");
  const isLinuxElectron = Boolean(platform?.isElectron && platform.platform === "linux");

  const degradedBadge =
    connectionMode === "offline"
      ? { label: "Offline", tone: "danger" as const }
      : connectionMode === "reconnecting"
        ? { label: "Reconnecting…", tone: "warn" as const }
        : connectionMode === "fallback"
          ? { label: "Fallback", tone: "warn" as const }
          : null;

  // Pages whose canvas frame carries its own header (Tasks, a task, Connections) skip this bar; search lives in the sidebar.
  // Linux keeps it for its window buttons.
  if (!isLinuxElectron && (route.kind === "tasks" || route.kind === "task" || route.kind === "connections")) return null;

  const header = (
    <header
      className={cn(
        "eh-drag-region relative z-20 flex h-[46px] shrink-0 select-none items-center justify-between gap-3 border-b border-[var(--eh-border-subtle)] bg-[var(--eh-bg)] px-4",
        isWin && "pr-[140px]",
      )}
    >
      <div className="eh-no-drag flex min-w-0 items-center gap-2">
        {canGoBack && (
          <IconButton
            size="sm"
            variant="ghost"
            aria-label="Back"
            tooltip={`Back (${isMac ? "⌘[" : "Ctrl+["})`}
            icon={<Icon name="arrow-left" className="h-3.5 w-3.5" />}
            onClick={() => store.getState().goBack()}
          />
        )}

        {isRoom && (roomNotifPrefs?.icon || activeRoom !== mainRoomId) && (
          <button
            type="button"
            data-testid="room-header-icon"
            aria-label="Change channel icon"
            title="Change channel icon"
            onClick={() => setNotifModalOpen(true)}
            className="inline-flex h-7 w-7 shrink-0 items-center justify-center rounded-[var(--eh-radius-sm)] transition-colors duration-150 hover:bg-[var(--eh-nav-hover)] focus-visible:outline-2 focus-visible:outline-[var(--eh-focus-ring)]"
          >
            {roomNotifPrefs?.icon || !room || agentName ? (
              <RoomIconBadge icon={roomNotifPrefs?.icon} roomName={titleText} roomKey={String(activeRoom)} size="title" />
            ) : (
              <Icon
                name={isBoundedScope(room) ? "message" : channelIcon(room)}
                data-testid="room-header-visibility"
                aria-label={channelIcon(room) === "hash" ? "Public channel" : "Private channel"}
                className="h-4 w-4 text-[var(--eh-text-muted)]"
              />
            )}
          </button>
        )}

        <h2 className="truncate text-body font-semibold tracking-[-0.012em] text-[var(--eh-text)]">{titleText}</h2>

        {isRoom && room && (
          <IconButton
            size="sm"
            variant="ghost"
            data-testid="room-star-toggle"
            aria-pressed={starred}
            aria-label={starred ? "Unstar" : "Star"}
            tooltip={starred ? "Unstar" : "Star"}
            onClick={() => fireAndForget(scopeActions.toggleStar(activeRoom))}
            icon={
              <Icon
                name="star"
                weight={starred ? "fill" : "regular"}
                className={cn("h-3.5 w-3.5", starred ? "text-[var(--eh-warn)]" : "text-[var(--eh-text-muted)]")}
              />
            }
          />
        )}

        {isRoom && room && <AgentRosterPopover roomId={activeRoom} />}

        {/* Live work tucked away with Hide: one quiet ring in the header brings the island back. */}
        {isRoom && !stripOpen && island.tucked && island.threads[0] && (
          <button
            type="button"
            data-testid="room-island-restore"
            aria-label={`Show live work (${island.threads.length})`}
            title="Show live work"
            onClick={() => showIsland(activeRoom)}
            className="inline-flex h-7 shrink-0 items-center gap-1.5 rounded-full px-2 text-caption text-[var(--eh-text-muted)] hover:bg-[var(--eh-nav-hover)] hover:text-[var(--eh-text)]"
          >
            <ThreadRing thread={island.threads[0]} />
            {island.threads.length > 1 && <span className="tabular-nums">{island.threads.length}</span>}
          </button>
        )}

        {isRoom && pinned.length > 0 && (
          <PinnedMessagesBar
            roomId={activeRoom}
            pinned={pinned}
            variant="pill"
            onJumpToMessage={(messageId) => {
              store
                .getState()
                .jumpToMessage(activeRoom, messageId)
                .catch(() => undefined);
            }}
            onUnpinMessage={(messageId) => store.getState().unpinMessage(activeRoom, messageId)}
          />
        )}

        {isRoom && isWorking && (
          <span className="inline-flex shrink-0 items-center gap-1.5 text-caption text-[var(--eh-text-muted)]">
            <span className="h-1.5 w-1.5 animate-pulse rounded-full bg-[var(--eh-text)]" aria-hidden="true" />
            <span className="hidden sm:inline">Working…</span>
          </span>
        )}

        {degradedBadge && (
          <Badge tone={degradedBadge.tone} dot>
            {degradedBadge.label}
          </Badge>
        )}
      </div>

      <div className="eh-no-drag flex shrink-0 items-center gap-1">
        {isRoom && <FocusToggle roomId={activeRoom} />}
        <button
          type="button"
          aria-label="Search workspace"
          data-testid="titlebar-spotlight-trigger"
          onClick={() => store.getState().setSpotlightOpen(true)}
          className="inline-flex h-[30px] items-center gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-border)] bg-[var(--eh-input-bg)] pr-1.5 pl-2.5 text-caption text-[var(--eh-text-faint)] eh-recessed transition-colors duration-150 hover:border-[var(--eh-border-heavy)] hover:text-[var(--eh-text-muted)]"
        >
          <Icon name="search" className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
          <span className="hidden sm:inline">Search…</span>
          <kbd className="hidden rounded-[4px] bg-[var(--eh-bg)] px-1.5 py-0.5 font-mono text-micro leading-none sm:inline">
            {isMac ? "⌘K" : "Ctrl+K"}
          </kbd>
        </button>

        {isRoom && (
          <>
            <IconButton
              size="sm"
              variant="ghost"
              data-testid="room-notifications-trigger"
              aria-label="Channel notification settings"
              tooltip={notifTooltip}
              onClick={() => setNotifModalOpen(true)}
              icon={
                <span className="relative inline-flex items-center justify-center">
                  {effNotifMode === "muted" ? (
                    <Icon name="bell-off" className="h-3.5 w-3.5 text-[var(--eh-text-muted)]" />
                  ) : effNotifMode === "important" ? (
                    <Icon
                      name="bell-ring"
                      weight={hasCustomNotifPrefs ? "duotone" : "regular"}
                      className="h-3.5 w-3.5 text-[var(--eh-text)]"
                    />
                  ) : (
                    <Icon name="bell" weight={hasCustomNotifPrefs ? "duotone" : "regular"} className="h-3.5 w-3.5" />
                  )}
                  {hasCustomNotifPrefs && effNotifMode !== "muted" && (
                    <span aria-hidden="true" className="absolute -top-0.5 -right-0.5 h-1.5 w-1.5 rounded-full bg-[var(--eh-text)]" />
                  )}
                </span>
              }
            />
            <IconButton
              size="sm"
              variant="ghost"
              aria-label="Channel card & links"
              tooltip="Node card & links"
              icon={<Icon name="info" className="h-3.5 w-3.5" />}
              onClick={() => store.getState().navigate({ kind: "nodeDetails", roomId: activeRoom })}
            />
            {/* Coding and device runs start inside a room, so the room's menu is where they launch. */}
            <DropdownMenu
              align="end"
              aria-label="Channel actions"
              items={[
                {
                  id: "run-on-device",
                  label: "Run on device…",
                  icon: <Icon name="laptop" className="h-3.5 w-3.5" />,
                  onSelect: () => store.getState().openTaskLauncher({ mode: "run" }),
                },
                { kind: "separator", id: "sep" },
                {
                  id: "notifications",
                  label: "Notifications…",
                  icon: <Icon name="bell" className="h-3.5 w-3.5" />,
                  onSelect: () => setNotifModalOpen(true),
                },
                {
                  id: "node",
                  label: "Node card & links",
                  icon: <Icon name="info" className="h-3.5 w-3.5" />,
                  onSelect: () => store.getState().navigate({ kind: "nodeDetails", roomId: activeRoom }),
                },
              ]}
              trigger={({ toggle, ...aria }) => (
                <IconButton
                  size="sm"
                  variant="ghost"
                  data-testid="room-actions-trigger"
                  aria-label="Channel actions"
                  tooltip="Channel actions"
                  icon={<Icon name="more-horizontal" className="h-3.5 w-3.5" />}
                  onClick={toggle}
                  {...aria}
                />
              )}
            />
          </>
        )}

        <ThemePopover />

        {isRoom && (
          <IconButton
            size="sm"
            variant={roomSidebarOpen ? "secondary" : "ghost"}
            data-testid="room-right-sidebar-toggle"
            aria-label={roomSidebarOpen ? "Hide threads and context sidebar" : "Show threads and context sidebar"}
            aria-expanded={roomSidebarOpen}
            tooltip={roomSidebarOpen ? "Hide threads & context" : "Threads & context"}
            icon={<Icon name="panel-left" className="h-3.5 w-3.5 rotate-180" />}
            onClick={toggleRoomSidebar}
          />
        )}

        {isLinuxElectron && !hideWindowControls && (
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
      {isRoom && <RoomNotificationModal roomId={activeRoom} open={notifModalOpen} onOpenChange={setNotifModalOpen} />}
    </>
  );
}
