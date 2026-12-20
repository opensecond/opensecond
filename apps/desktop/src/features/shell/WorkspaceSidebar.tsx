import { Suspense, lazy, useMemo, useState } from "react";
import { PHASE_ROUTE_META, routeKey, type DesktopRoute } from "@/app/routes.ts";
import { DropdownMenu, Icon, Tooltip } from "@/design-system/index.ts";
import { useIsFirstChat } from "@/features/onboarding/firstChat.ts";
import { PluginSlot } from "@/plugins/PluginSlot.tsx";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { SystemHealthPopover } from "./SystemHealthPopover.tsx";
import { ChannelsSections } from "./ChannelsSections.tsx";
import {
  AppsGridPlusIcon,
  AssistantMark,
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
 * Personal's sidebar: its menu, what waits on you (Needs you), the Slack-style sections (Starred, External, Agents,
 * Channels, ADR 0045), and a footer stack with Search, Apps, and the user row. During first run (`stage="new"`), it shows
 * only Needs you, the assistant, Main, Search, Apps 1, and the user row. External agents never show here; each has its
 * own Space on the rail. Tasks, Notes, Review, Memory, Agents & Approvals, Devices, and Activity stay reachable via
 * Search and routes.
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
  const onboardingState = useWorkspace((s) => s.onboardingState);
  const connectionsCache = useWorkspace((s) => s.connectionsCache);
  const firstChatActive = useIsFirstChat();
  const { needsCount } = useShellCounts();
  const { sharedSpaces, activeSpace, activeSpaceId } = useWorkspaceSpaces();
  const [createSpaceOpen, setCreateSpaceOpen] = useState(false);

  const isFirstRun = onboardingState
    ? onboardingState.stage === "new" && !onboardingState.dismissed && !onboardingState.completed
    : firstChatActive;
  const liveConnectedAppsCount = useMemo(
    () => connectionsCache.filter((c) => c.state === "connected" || c.state === "read_only").length,
    [connectionsCache],
  );
  const appsCount = isFirstRun ? Math.max(1, liveConnectedAppsCount) : liveConnectedAppsCount;

  const rooms = useMemo(() => state?.rooms ?? [], [state?.rooms]);
  const { mainRoom, regularRooms } = useMemo(() => listSidebarRooms(rooms, state?.agents), [rooms, state?.agents]);
  const scopedChannels = useMemo(
    () => (sharedSpaces.length > 0 || activeSpaceId > 1 ? regularRooms.filter((r) => (r.space ?? 1) === activeSpaceId) : regularRooms),
    [activeSpaceId, regularRooms, sharedSpaces.length],
  );

  const mainRoomId = mainRoom?.id ?? 1;
  const mainChannelRoom = scopedChannels.find((r) => r.name.toLowerCase() === "main");
  const mainChannelId = mainChannelRoom?.id ?? mainRoomId;
  const firstRunAssistantLabel = state?.emberName?.custom && state.emberName.name?.trim() ? state.emberName.name.trim() : "OpenSecond";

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
    <SidebarBox stage={isFirstRun ? "new" : "active"}>
      <SidebarHeader
        isMac={isMac}
        extra={
          <Tooltip content="New">
            <button
              type="button"
              aria-label="New"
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
        {isFirstRun ? (
          <>
            <SbRow
              data-testid="sidebar-nav-needs"
              label="Needs you"
              selected={activeRouteKey === "needs"}
              leading={<Icon name="inbox" className={SB_ICON} />}
              onClick={() => navigateTo({ kind: "needs" })}
            />
            <SbRow
              data-testid="sidebar-nav-home"
              label={firstRunAssistantLabel}
              selected={mainChannelRoom ? inRoom(mainRoomId) : false}
              leading={<AssistantMark />}
              onClick={() => store.getState().selectRoom(mainRoomId)}
            />
            <SbRow
              data-testid="sidebar-nav-main-channel"
              label="Main"
              selected={inRoom(mainChannelId)}
              leading={
                <span aria-hidden="true" className="text-[var(--eh-text-faint)]">
                  #
                </span>
              }
              onClick={() => store.getState().selectRoom(mainChannelId)}
            />
          </>
        ) : (
          <>
            <SbRow
              data-testid="sidebar-nav-needs"
              label="Needs you"
              selected={activeRouteKey === "needs"}
              leading={<Icon name="inbox" className={SB_ICON} />}
              trailing={<SbBadge value={needsCount} testId="sidebar-needs-badge" />}
              onClick={() => navigateTo({ kind: "needs" })}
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
          </>
        )}
      </div>

      <SidebarFooter
        bottom={
          <>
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
              data-testid="sidebar-nav-connections"
              label={PHASE_ROUTE_META.connections.label}
              selected={route.kind === "connections"}
              leading={<AppsGridPlusIcon className={SB_ICON} />}
              trailing={<SbCount value={appsCount} testId="sidebar-apps-count" />}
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
