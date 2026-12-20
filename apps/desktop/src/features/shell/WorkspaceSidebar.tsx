import { Suspense, lazy, useMemo, useState } from "react";
import { PHASE_ROUTE_META, routeKey, type DesktopRoute } from "@/app/routes.ts";
import { DropdownMenu, Icon, Tooltip } from "@/design-system/index.ts";
import { PluginSlot } from "@/plugins/PluginSlot.tsx";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { SystemHealthPopover } from "./SystemHealthPopover.tsx";
import { LiveAgentPill } from "./LiveAgentPill.tsx";
import { ChannelsSections } from "./ChannelsSections.tsx";
import {
  NAV_ICON,
  NavRow,
  SB_HEAD_BUTTON,
  SbBadge,
  SbCount,
  SbRow,
  SidebarBox,
  SidebarFooter,
  SidebarGroup,
  SidebarHeader,
  Count,
} from "./sidebarParts.tsx";
import { listSidebarRooms } from "./sidebarRooms.ts";
import { useEmberBusy, useWorkspaceSpaces } from "./spaces.ts";
import { useNavRoom } from "./liveAgentWork.ts";
import { useShellCounts } from "./useShellCounts.ts";

const LazyCreateSpaceDialog = lazy(() => import("./CreateSpaceDialog.tsx").then((m) => ({ default: m.CreateSpaceDialog })));

const SB_ICON = "h-4 w-4";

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
  const { sharedSpaces, activeSpace, activeSpaceId } = useWorkspaceSpaces();
  const [createSpaceOpen, setCreateSpaceOpen] = useState(false);

  const rooms = useMemo(() => state?.rooms ?? [], [state?.rooms]);
  const { mainRoom, regularRooms } = useMemo(() => listSidebarRooms(rooms, state?.agents), [rooms, state?.agents]);
  const scopedChannels = useMemo(
    () => (sharedSpaces.length > 0 || activeSpaceId > 1 ? regularRooms.filter((r) => (r.space ?? 1) === activeSpaceId) : regularRooms),
    [activeSpaceId, regularRooms, sharedSpaces.length],
  );

  const projects = state?.projects ?? [];
  const activeRouteKey = routeKey(route);

  const emberBusy = useEmberBusy();

  const navigateTo = (target: DesktopRoute) => {
    store.getState().navigate(target);
  };

  const modKey = isMac ? "⌘" : "Ctrl+";
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const online = connectionMode === "live" || connectionMode === "preview";

  return (
    <SidebarBox>
      <SidebarHeader
        isMac={isMac}
        extra={
          <Tooltip content="New task">
            <button
              type="button"
              aria-label="New task"
              data-testid="sidebar-new"
              onClick={() => store.getState().openTaskLauncher({ mode: "create" })}
              className={`${SB_HEAD_BUTTON} h-7 w-7 border border-[var(--eh-border)] text-[var(--eh-text)]`}
            >
              <Icon name="plus" className="h-3.5 w-3.5" />
            </button>
          </Tooltip>
        }
      >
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
              id: "new-space",
              label: "New space…",
              icon: <Icon name="folder-plus" className="h-3.5 w-3.5" />,
              onSelect: () => setCreateSpaceOpen(true),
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
              className="flex h-[30px] min-w-0 items-center gap-1.5 rounded-[var(--eh-radius-sm)] px-2 text-left transition-colors duration-150 hover:bg-[var(--eh-surface-raised)] focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-[var(--eh-focus-ring)]"
              {...aria}
            >
              <span className="truncate text-body-lg font-semibold tracking-[-0.01em] text-[var(--eh-text)]">
                {activeSpaceId > 1 && activeSpace ? activeSpace.name : "Personal"}
              </span>
              <Icon name="chevron-down" className="h-3 w-3 shrink-0 text-[var(--eh-text-faint)]" aria-hidden="true" />
            </button>
          )}
        />
      </SidebarHeader>

      <div className="flex flex-1 flex-col overflow-y-auto px-2.5 pb-3">
        <SbRow
          data-testid="sidebar-nav-search"
          label="Search"
          leading={<Icon name="search" className={SB_ICON} />}
          trailing={
            <kbd className="rounded-[5px] border border-[var(--eh-border)] px-[5px] py-px font-sans text-micro text-[var(--eh-text-faint)]">
              {modKey}K
            </kbd>
          }
          onClick={() => store.getState().setSpotlightOpen(true)}
        />
        <SbRow
          data-testid="sidebar-nav-needs"
          label="Needs you"
          selected={activeRouteKey === "needs"}
          leading={<Icon name="inbox" className={SB_ICON} />}
          trailing={<SbBadge value={needsCount} testId="sidebar-needs-badge" />}
          onClick={() => navigateTo({ kind: "needs" })}
        />
        <SbRow
          data-testid="sidebar-nav-tasks"
          label="Tasks & calendar"
          selected={
            route.kind === "tasks" || route.kind === "calendar" || ((route.kind === "task" || route.kind === "session") && navRoom === null)
          }
          leading={<Icon name="check-square" className={SB_ICON} />}
          trailing={<SbCount value={openTaskCount} />}
          onClick={() => navigateTo({ kind: "tasks" })}
        />
        <SbRow
          data-testid="sidebar-nav-diary"
          label="Notes"
          selected={route.kind === "diary" || route.kind === "note"}
          leading={<Icon name="file-text" className={SB_ICON} />}
          onClick={() => navigateTo({ kind: "diary" })}
        />
        <SbRow
          data-testid="sidebar-nav-review"
          label="Review"
          selected={route.kind === "report"}
          leading={
            <svg
              viewBox="0 0 24 24"
              className={SB_ICON}
              fill="none"
              stroke="currentColor"
              strokeWidth={1.7}
              strokeLinecap="round"
              aria-hidden="true"
            >
              <path d="M5 20V11M12 20V4M19 20v-6" />
            </svg>
          }
          onClick={() => navigateTo({ kind: "report" })}
        />
        {developerMode && (
          <SbRow
            data-testid="sidebar-nav-lab"
            label={PHASE_ROUTE_META.lab.label}
            selected={route.kind === "lab"}
            leading={<Icon name="activity" className={SB_ICON} />}
            onClick={() => navigateTo({ kind: "lab" })}
          />
        )}

        <ChannelsSections
          channels={scopedChannels}
          mainRoom={mainRoom}
          spaceId={activeSpaceId}
          spaceName={activeSpaceId > 1 ? activeSpace?.name : undefined}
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
      </div>

      <SidebarFooter
        bottom={
          <>
            <LiveAgentPill />
            <SbRow
              data-testid="sidebar-nav-connections"
              label={PHASE_ROUTE_META.connections.label}
              selected={route.kind === "connections"}
              leading={<Icon name="plug" className={SB_ICON} />}
              onClick={() => navigateTo({ kind: "connections" })}
            />
            <div className="mt-1.5 flex h-11 items-center gap-2.5 rounded-[var(--eh-radius-sm)] px-2 hover:bg-[var(--eh-surface-raised)]">
              <button
                type="button"
                data-testid="sidebar-nav-settings"
                aria-label="You: settings"
                onClick={() => navigateTo({ kind: "settings" })}
                className="flex min-w-0 flex-1 items-center gap-2.5 text-left focus-visible:outline-2 focus-visible:outline-[var(--eh-focus-ring)]"
              >
                <span className="relative grid h-7 w-7 shrink-0 place-items-center rounded-full border border-[var(--eh-border)] bg-[var(--eh-surface-raised)] text-caption font-semibold text-[var(--eh-text)]">
                  Y
                  <span
                    aria-hidden="true"
                    className={`absolute -right-px -bottom-px h-2 w-2 rounded-full border-2 border-[var(--eh-sidebar-bg)] ${online ? "bg-[var(--eh-success)]" : "bg-[var(--eh-text-faint)]"}`}
                  />
                </span>
                <span className="flex min-w-0 flex-col leading-[1.25]">
                  <span className="truncate text-list font-medium text-[var(--eh-text)]">You</span>
                  <span className="truncate text-micro text-[var(--eh-text-faint)]">
                    {connectionMode === "preview" ? "Your MacBook" : "Your server"} · {online ? "online" : "offline"}
                  </span>
                </span>
              </button>
              <SystemHealthPopover />
            </div>
          </>
        }
      />
      {createSpaceOpen && (
        <Suspense fallback={null}>
          <LazyCreateSpaceDialog open={createSpaceOpen} onOpenChange={setCreateSpaceOpen} />
        </Suspense>
      )}
    </SidebarBox>
  );
}
