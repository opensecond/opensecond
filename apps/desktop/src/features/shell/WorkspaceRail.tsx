import { useEffect, useRef, useState, type ReactNode } from "react";
import { Icon, LivingEmberMark, Tooltip, cn } from "@/design-system/index.ts";
import { RoomIconBadge } from "@/features/notifications/RoomIconBadge.tsx";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { LiveAgentRailDot } from "./LiveAgentPill.tsx";
import { listSidebarRooms } from "./sidebarRooms.ts";
import { TOP_STRIP_PX } from "./spaces.ts";
import { SystemHealthPopover } from "./SystemHealthPopover.tsx";
import { useNavRoom } from "./liveAgentWork.ts";
import { useShellCounts } from "./useShellCounts.ts";

/** How long the rail's mark is hovered before it turns into the "open sidebar" glyph. */
export const RAIL_MARK_SWAP_MS = 150;

/** How many rooms the rail lists by their emblem before the rest fold behind the "More rooms" button. */
export const RAIL_ROOM_LIMIT = 6;

interface RailButtonProps {
  label: string;
  shortcut?: string;
  selected?: boolean;
  /** A 6px status dot on the icon's corner (amber: something waits on you). */
  dot?: "warning" | "unread";
  testId?: string;
  onClick: () => void;
  children: ReactNode;
}

/** One 36px rail target: r8, neutral tint when it is the current page, its name in a tooltip to the right. */
function RailButton({ label, shortcut, selected = false, dot, testId, onClick, children }: RailButtonProps) {
  return (
    <Tooltip content={label} shortcut={shortcut} side="right" delayMs={300}>
      <button
        type="button"
        aria-label={label}
        aria-current={selected ? "page" : undefined}
        data-testid={testId}
        onClick={onClick}
        className={cn(
          "relative flex h-[36px] w-[36px] items-center justify-center rounded-[var(--eh-radius-row)] transition-colors duration-100",
          "focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-[var(--eh-focus-ring)]",
          selected
            ? "bg-[var(--eh-focal-soft)] text-[var(--eh-focal)]"
            : "text-[var(--eh-text-muted)] hover:bg-[var(--eh-nav-hover)] hover:text-[var(--eh-text)]",
        )}
      >
        {children}
        {dot && (
          <span
            aria-hidden="true"
            className={cn(
              "absolute top-1.5 right-1.5 h-1.5 w-1.5 rounded-full",
              dot === "warning" ? "bg-[var(--eh-status-warning)]" : "bg-[var(--eh-focal)]",
            )}
          />
        )}
      </button>
    </Tooltip>
  );
}

export interface WorkspaceRailProps {
  isMac: boolean;
}

/**
 * The collapsed sidebar: a 52px icon rail. Its mark turns into the "open sidebar" glyph after a short hover, and every
 * icon names itself in a tooltip.
 */
export function WorkspaceRail({ isMac }: WorkspaceRailProps) {
  const store = useWorkspaceStoreApi();
  const state = useWorkspace((s) => s.state);
  const route = useWorkspace((s) => s.route);
  const activeRoom = useWorkspace((s) => s.activeRoom);
  // The room in focus: the open room, or the room an assistant's thread (or a device run) belongs to.
  const navRoom = useNavRoom();
  const inRoom = (id: number) => (route.kind === "room" && activeRoom === id) || navRoom === id;
  const liveTurn = useWorkspace((s) => s.liveTurn);
  const roomNotificationsByRoom = useWorkspace((s) => s.roomNotificationsByRoom);
  const { needsCount, openTaskCount } = useShellCounts();
  const [markHover, setMarkHover] = useState(false);
  const hoverTimer = useRef<ReturnType<typeof setTimeout> | null>(null);

  useEffect(
    () => () => {
      if (hoverTimer.current) clearTimeout(hoverTimer.current);
    },
    [],
  );

  const { mainRoom, regularRooms } = listSidebarRooms(state?.rooms ?? [], state?.agents);
  const mainRoomId = mainRoom?.id ?? 1;
  const emberBusy = Boolean(liveTurn || mainRoom?.busy);
  const railRooms = regularRooms.slice(0, RAIL_ROOM_LIMIT);
  const foldedRooms = regularRooms.slice(RAIL_ROOM_LIMIT);
  const roomsUnread = foldedRooms.some((r) => r.unread > 0);
  const roomsNeedYou = foldedRooms.some((r) => r.needs > 0);
  const mod = isMac ? "⌘" : "Ctrl+";
  const openSidebar = () => store.getState().setSidebarOpen(true);

  return (
    <nav aria-label="Workspace rail" data-testid="workspace-rail" className="flex h-full w-[52px] flex-col items-center pb-2">
      <div className="eh-drag-region w-full shrink-0" style={{ height: TOP_STRIP_PX }} aria-hidden="true" />
      <div className="eh-drag-region flex h-[46px] w-full shrink-0 items-center justify-center">
        <div className="eh-no-drag">
          <Tooltip content="Open sidebar" shortcut={`${mod}B`} side="right" delayMs={300}>
            <button
              type="button"
              aria-label="Open sidebar"
              data-testid="rail-open-sidebar"
              onClick={openSidebar}
              onMouseEnter={() => {
                if (hoverTimer.current) clearTimeout(hoverTimer.current);
                hoverTimer.current = setTimeout(() => setMarkHover(true), RAIL_MARK_SWAP_MS);
              }}
              onMouseLeave={() => {
                if (hoverTimer.current) clearTimeout(hoverTimer.current);
                setMarkHover(false);
              }}
              className="flex h-[36px] w-[36px] items-center justify-center rounded-[var(--eh-radius-row)] text-[var(--eh-text-muted)] transition-colors duration-100 hover:bg-[var(--eh-nav-hover)] hover:text-[var(--eh-text)] focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-[var(--eh-focus-ring)]"
            >
              {markHover ? (
                <Icon name="panel-left" className="h-[18px] w-[18px]" aria-hidden="true" />
              ) : (
                <LivingEmberMark size={18} state={emberBusy ? "working" : "idle"} />
              )}
            </button>
          </Tooltip>
        </div>
      </div>

      <div className="eh-no-drag flex flex-col items-center gap-1">
        <RailButton label="Search" shortcut={`${mod}K`} testId="rail-search" onClick={() => store.getState().setSpotlightOpen(true)}>
          <Icon name="search" className="h-[18px] w-[18px]" aria-hidden="true" />
        </RailButton>
        <RailButton
          label="Chat"
          testId="rail-nav-home"
          selected={inRoom(mainRoomId)}
          dot={mainRoom?.unread ? "unread" : undefined}
          onClick={() => store.getState().selectRoom(mainRoomId)}
        >
          <Icon name="message" className="h-[18px] w-[18px]" aria-hidden="true" />
        </RailButton>
        <RailButton
          label={needsCount > 0 ? `Needs You · ${needsCount}` : "Needs You"}
          testId="rail-nav-needs"
          selected={route.kind === "needs"}
          dot={needsCount > 0 ? "warning" : undefined}
          onClick={() => store.getState().navigate({ kind: "needs" })}
        >
          <Icon name="inbox" className="h-[18px] w-[18px]" aria-hidden="true" />
        </RailButton>
        <RailButton
          label={openTaskCount > 0 ? `Tasks · ${openTaskCount}` : "Tasks"}
          testId="rail-nav-tasks"
          selected={route.kind === "tasks" || (route.kind === "task" && navRoom === null)}
          onClick={() => store.getState().navigate({ kind: "tasks" })}
        >
          <Icon name="check-square" className="h-[18px] w-[18px]" aria-hidden="true" />
        </RailButton>
        {railRooms.length > 0 && <div aria-hidden="true" className="my-1 h-px w-5 bg-[var(--eh-border-subtle)]" />}
        {railRooms.map((room) => (
          <RailButton
            key={room.id}
            label={room.name}
            testId={`rail-room-${room.id}`}
            selected={inRoom(room.id)}
            dot={room.needs > 0 ? "warning" : room.unread > 0 ? "unread" : undefined}
            onClick={() => store.getState().selectRoom(room.id)}
          >
            {room.busy ? (
              <LivingEmberMark size={16} state="working" />
            ) : (
              <RoomIconBadge
                icon={(roomNotificationsByRoom[room.id] ?? room.notifications)?.icon}
                roomName={room.name}
                roomKey={String(room.id)}
                size="title"
              />
            )}
          </RailButton>
        ))}
        {foldedRooms.length > 0 && (
          <RailButton
            label={`More rooms · ${foldedRooms.length}`}
            testId="rail-nav-rooms"
            selected={foldedRooms.some((r) => inRoom(r.id))}
            dot={roomsNeedYou ? "warning" : roomsUnread ? "unread" : undefined}
            onClick={openSidebar}
          >
            <Icon name="hash" className="h-[18px] w-[18px]" aria-hidden="true" />
          </RailButton>
        )}
      </div>

      <div className="eh-no-drag mt-auto flex flex-col items-center gap-1">
        <LiveAgentRailDot />
        <SystemHealthPopover />
        <RailButton
          label="Settings"
          shortcut={`${mod},`}
          testId="rail-nav-settings"
          selected={route.kind === "settings"}
          onClick={() => store.getState().navigate({ kind: "settings" })}
        >
          <Icon name="settings" className="h-[18px] w-[18px]" aria-hidden="true" />
        </RailButton>
      </div>
    </nav>
  );
}
