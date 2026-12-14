import { useMemo, useState } from "react";
import { PHASE_ROUTE_META, routeKey, type DesktopRoute } from "@/app/routes.ts";
import { ContextMenu, DropdownMenu, Icon, Input, LivingEmberMark } from "@/design-system/index.ts";
import { RoomIconBadge } from "@/features/notifications/RoomIconBadge.tsx";
import { RoomNotificationModal } from "@/features/notifications/RoomNotificationModal.tsx";
import { PluginSlot } from "@/plugins/PluginSlot.tsx";
import { effectiveNotificationMode } from "@/state/roomNotifications.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { LiveAgentPill } from "./LiveAgentPill.tsx";
import { Count, FocalRow, NAV_ICON, NavRow, SidebarBox, SidebarFooter, SidebarGroup, SidebarHeader } from "./sidebarParts.tsx";
import { isPaused, listSidebarRooms } from "./sidebarRooms.ts";
import { useEmberBusy } from "./spaces.ts";
import { useNavRoom } from "./liveAgentWork.ts";
import { useShellCounts } from "./useShellCounts.ts";

export interface WorkspaceSidebarProps {
  isMac: boolean;
}

/**
 * Personal's sidebar: its menu, what waits on you (Needs You, Tasks), your assistant as the one framed row, your Rooms,
 * then two quiet folded groups (Work, Tools) and a quiet footer with a live pill only while agent work runs. External
 * agents never show here; each has its own Space on the rail. Memory, Connections, Agents & Approvals, Devices, Activity
 * and the Weekly Review & Goals live in Settings (and Spotlight); Approvals also under Needs You.
 */
export function WorkspaceSidebar({ isMac }: WorkspaceSidebarProps) {
  const store = useWorkspaceStoreApi();
  const state = useWorkspace((s) => s.state);
  const route = useWorkspace((s) => s.route);
  const activeRoom = useWorkspace((s) => s.activeRoom);
  // The room in focus: the open room, or the room an assistant's thread (or a device run) belongs to.
  const navRoom = useNavRoom();
  const inRoom = (id: number) => (route.kind === "room" && activeRoom === id) || navRoom === id;
  const roomNotificationsByRoom = useWorkspace((s) => s.roomNotificationsByRoom);
  const showAllSidebarSections = useWorkspace((s) => s.showAllSidebarSections);
  const developerMode = useWorkspace((s) => s.developerMode);
  const { openTaskCount, needsCount } = useShellCounts();

  const [roomFilter, setRoomFilter] = useState("");
  const [iconRoomId, setIconRoomId] = useState<number | null>(null);

  const rooms = useMemo(() => state?.rooms ?? [], [state?.rooms]);
  const { mainRoom, regularRooms } = useMemo(() => listSidebarRooms(rooms, state?.agents), [rooms, state?.agents]);
  const mainRoomId = mainRoom?.id ?? 1;
  const filteredRooms = useMemo(() => {
    const q = roomFilter.trim().toLowerCase();
    if (!q) return regularRooms;
    return regularRooms.filter((r) => r.name.toLowerCase().includes(q));
  }, [regularRooms, roomFilter]);

  const projects = state?.projects ?? [];
  const activeRouteKey = routeKey(route);

  const emberName = state?.emberName?.name?.trim() || "Ember";
  const emberBusy = useEmberBusy();

  const navigateTo = (target: DesktopRoute) => {
    store.getState().navigate(target);
  };

  const modKey = isMac ? "⌘" : "Ctrl+";

  const mainPrefs = mainRoom ? (roomNotificationsByRoom[mainRoom.id] ?? mainRoom.notifications ?? null) : null;
  const mainMuted = effectiveNotificationMode(mainPrefs) === "muted";
  const mutedIcon = <Icon name="bell-off" className="h-3 w-3 shrink-0 text-[var(--eh-text-faint)]" aria-label="Muted" />;

  return (
    <SidebarBox>
      <SidebarHeader isMac={isMac}>
        <DropdownMenu
          align="start"
          aria-label="Workspace actions"
          items={[
            {
              id: "spotlight",
              label: "Search Workspace…",
              icon: <Icon name="search" className="h-3.5 w-3.5" />,
              shortcut: `${modKey}K`,
              onSelect: () => store.getState().setSpotlightOpen(true),
            },
            {
              id: "quick-note",
              label: "Quick Note",
              icon: <Icon name="sticky-note" className="h-3.5 w-3.5" />,
              shortcut: isMac ? "⇧⌘N" : "Ctrl+Shift+N",
              onSelect: () => store.getState().setQuickNoteOpen(true),
            },
            {
              id: "switch-device",
              label: "Switch Device…",
              icon: <Icon name="laptop" className="h-3.5 w-3.5" />,
              onSelect: () => navigateTo({ kind: "connect" }),
            },
            {
              id: "settings",
              label: "Settings…",
              icon: <Icon name="settings" className="h-3.5 w-3.5" />,
              shortcut: `${modKey},`,
              onSelect: () => navigateTo({ kind: "settings" }),
            },
          ]}
          trigger={({ toggle, ...aria }) => (
            <button
              type="button"
              aria-label="Workspace menu"
              onClick={toggle}
              className="flex h-[32px] min-w-0 items-center gap-1.5 rounded-[var(--eh-radius-row)] px-2 text-left transition-colors duration-150 hover:bg-[var(--eh-nav-hover)] focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-[var(--eh-focus-ring)]"
              {...aria}
            >
              <span className="truncate text-body font-semibold tracking-[-0.015em] text-[var(--eh-text)]">Personal</span>
              <Icon name="chevron-down" className="h-3 w-3 shrink-0 text-[var(--eh-text-faint)]" aria-hidden="true" />
            </button>
          )}
        />
      </SidebarHeader>

      <div className="flex flex-1 flex-col gap-3.5 overflow-y-auto px-2 pt-2 pb-3">
        {/* What waits on you first, then the assistant itself. */}
        <div className="flex flex-col gap-px">
          <NavRow
            data-testid="sidebar-nav-needs"
            title="Needs You"
            selected={activeRouteKey === "needs"}
            leading={<Icon name="inbox" className={NAV_ICON} />}
            trailing={<Count value={needsCount} waiting testId="sidebar-needs-badge" />}
            onClick={() => navigateTo({ kind: "needs" })}
          />
          <NavRow
            data-testid="sidebar-nav-tasks"
            title="Tasks"
            selected={route.kind === "tasks" || ((route.kind === "task" || route.kind === "session") && navRoom === null)}
            leading={<Icon name="check-square" className={NAV_ICON} />}
            trailing={<Count value={openTaskCount} />}
            onClick={() => navigateTo({ kind: "tasks" })}
          />
          {developerMode && (
            <NavRow
              data-testid="sidebar-nav-lab"
              title={PHASE_ROUTE_META.lab.label}
              selected={route.kind === "lab"}
              leading={<Icon name="activity" className={NAV_ICON} />}
              onClick={() => navigateTo({ kind: "lab" })}
            />
          )}
          <FocalRow
            data-testid="sidebar-nav-home"
            title={emberName}
            subtitle={emberBusy ? (mainRoom?.doing ?? "Working…") : "Idle"}
            leading={
              !emberBusy && mainPrefs?.icon ? (
                <RoomIconBadge icon={mainPrefs.icon} roomName={emberName} roomKey={String(mainRoomId)} size="xs" />
              ) : (
                <LivingEmberMark size={16} state={emberBusy ? "working" : "idle"} />
              )
            }
            unread={Boolean(mainRoom?.unread)}
            selected={inRoom(mainRoomId)}
            trailing={mainMuted ? mutedIcon : undefined}
            onClick={() => store.getState().selectRoom(mainRoomId)}
          />
        </div>

        {(showAllSidebarSections || regularRooms.length > 0) && (
          <SidebarGroup id="rooms" title="Rooms" count={regularRooms.length} data-testid="sidebar-rooms-section">
            {regularRooms.length > 5 && (
              <div className="mb-1 px-0.5">
                <Input
                  value={roomFilter}
                  onChange={(e) => setRoomFilter(e.target.value)}
                  placeholder="Filter rooms…"
                  aria-label="Filter rooms"
                  leading={<Icon name="search" className="h-3 w-3" />}
                  onClear={() => setRoomFilter("")}
                  inputSize="sm"
                  className="text-caption"
                />
              </div>
            )}
            {filteredRooms.map((room) => {
              const roomPrefs = roomNotificationsByRoom[room.id] ?? room.notifications ?? null;
              const isMuted = effectiveNotificationMode(roomPrefs) === "muted";
              return (
                <ContextMenu
                  key={room.id}
                  aria-label={`${room.name} actions`}
                  items={[
                    {
                      id: "room-icon",
                      label: "Room icon & notifications…",
                      icon: <Icon name="palette" className="h-3.5 w-3.5" />,
                      onSelect: () => setIconRoomId(room.id),
                    },
                  ]}
                >
                  <NavRow
                    data-testid={`sidebar-room-${room.id}`}
                    title={room.name}
                    subtitle={isPaused(room) ? "Paused" : undefined}
                    selected={inRoom(room.id)}
                    unread={room.unread > 0}
                    leading={
                      room.busy ? (
                        <LivingEmberMark size={14} state="working" />
                      ) : (
                        <RoomIconBadge icon={roomPrefs?.icon} roomName={room.name} roomKey={String(room.id)} size="xs" />
                      )
                    }
                    trailing={
                      isMuted || room.needs > 0 ? (
                        <span className="flex items-center gap-1.5">
                          {isMuted && mutedIcon}
                          <Count value={room.needs} waiting />
                        </span>
                      ) : undefined
                    }
                    onClick={() => store.getState().selectRoom(room.id)}
                  />
                </ContextMenu>
              );
            })}
          </SidebarGroup>
        )}

        {showAllSidebarSections && !state?.ui?.hideProjects && projects.length > 0 && (
          <SidebarGroup id="projects" title="Projects" count={projects.length} defaultOpen={false}>
            {projects.map((p) => (
              <NavRow
                key={p.id}
                title={p.name}
                selected={route.kind === "project" && route.projectId === p.id}
                leading={<Icon name="folder-kanban" className={NAV_ICON} />}
                trailing={<Count value={p.open} />}
                onClick={() => navigateTo({ kind: "project", projectId: p.id })}
              />
            ))}
          </SidebarGroup>
        )}

        {showAllSidebarSections && <PluginSlot slot="sidebar.section" context={{ route, activeRoom }} />}

        <SidebarGroup id="work" title="Work" defaultOpen={false} data-testid="sidebar-work-group">
          <NavRow
            data-testid="sidebar-nav-projects"
            title="Projects"
            selected={route.kind === "projects" || route.kind === "project"}
            leading={<Icon name="folder-kanban" className={NAV_ICON} />}
            trailing={<Count value={projects.length} />}
            onClick={() => navigateTo({ kind: "projects" })}
          />
          <NavRow
            data-testid="sidebar-nav-people"
            title={PHASE_ROUTE_META.people.label}
            selected={route.kind === "people" || route.kind === "person"}
            leading={<Icon name="users" className={NAV_ICON} />}
            onClick={() => navigateTo({ kind: "people" })}
          />
        </SidebarGroup>

        <SidebarGroup id="tools" title="Tools" defaultOpen={false} data-testid="sidebar-tools-group">
          <NavRow
            title={PHASE_ROUTE_META.calendar.label}
            selected={route.kind === "calendar"}
            leading={<Icon name="calendar" className={NAV_ICON} />}
            onClick={() => navigateTo({ kind: "calendar" })}
          />
          <NavRow
            data-testid="sidebar-nav-diary"
            title={PHASE_ROUTE_META.diary.label}
            selected={route.kind === "diary"}
            leading={<Icon name="notebook-pen" className={NAV_ICON} />}
            onClick={() => navigateTo({ kind: "diary" })}
          />
          <NavRow
            title="Notes"
            selected={route.kind === "note"}
            leading={<Icon name="sticky-note" className={NAV_ICON} />}
            onClick={() => navigateTo({ kind: "note" })}
          />
        </SidebarGroup>
      </div>

      <SidebarFooter>
        <LiveAgentPill />
      </SidebarFooter>
      <RoomNotificationModal
        roomId={iconRoomId}
        open={iconRoomId !== null}
        onOpenChange={(next) => {
          if (!next) setIconRoomId(null);
        }}
      />
    </SidebarBox>
  );
}
