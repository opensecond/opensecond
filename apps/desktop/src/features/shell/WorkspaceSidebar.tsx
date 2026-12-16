import { useMemo } from "react";
import { PHASE_ROUTE_META, routeKey, type DesktopRoute } from "@/app/routes.ts";
import { DropdownMenu, Icon } from "@/design-system/index.ts";
import { PluginSlot } from "@/plugins/PluginSlot.tsx";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { LiveAgentPill } from "./LiveAgentPill.tsx";
import { ChannelsSections } from "./ChannelsSections.tsx";
import { Count, NAV_ICON, NavRow, SidebarBox, SidebarFooter, SidebarGroup, SidebarHeader } from "./sidebarParts.tsx";
import { listSidebarRooms } from "./sidebarRooms.ts";
import { useEmberBusy } from "./spaces.ts";
import { useNavRoom } from "./liveAgentWork.ts";
import { useShellCounts } from "./useShellCounts.ts";

export interface WorkspaceSidebarProps {
  isMac: boolean;
}

/**
 * Personal's sidebar: its menu, what waits on you (Needs You, Tasks), Connections, then the Slack-style sections (Starred, External
 * connections, Channels and Agents, ADR 0045), two quiet folded groups (Work, Tools) and a quiet footer with a live pill
 * only while agent work runs. External
 * agents never show here; each has its own Space on the rail. Memory, Agents & Approvals, Devices, Activity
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
  const showAllSidebarSections = useWorkspace((s) => s.showAllSidebarSections);
  const developerMode = useWorkspace((s) => s.developerMode);
  const { openTaskCount, needsCount } = useShellCounts();

  const rooms = useMemo(() => state?.rooms ?? [], [state?.rooms]);
  const { mainRoom, regularRooms } = useMemo(() => listSidebarRooms(rooms, state?.agents), [rooms, state?.agents]);

  const projects = state?.projects ?? [];
  const activeRouteKey = routeKey(route);

  const emberBusy = useEmberBusy();

  const navigateTo = (target: DesktopRoute) => {
    store.getState().navigate(target);
  };

  const modKey = isMac ? "⌘" : "Ctrl+";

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
        {/* What waits on you first. */}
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
          <NavRow
            data-testid="sidebar-nav-connections"
            title={PHASE_ROUTE_META.connections.label}
            selected={route.kind === "connections"}
            leading={<Icon name="plug" className={NAV_ICON} />}
            onClick={() => navigateTo({ kind: "connections" })}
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
        </div>

        <ChannelsSections
          channels={regularRooms}
          mainRoom={mainRoom}
          isOpen={inRoom}
          assistantBusy={emberBusy}
          assistantDoing={mainRoom?.doing}
        />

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
    </SidebarBox>
  );
}
