import { Suspense, lazy, useMemo, useState } from "react";
import type { AgentRow, RoomRow } from "@/api/types.ts";
import {
  CastGroupTile,
  CastTile,
  ContextMenu,
  DropdownMenu,
  Icon,
  InitialsTile,
  cn,
  type MenuEntry,
  type TeammateRole,
} from "@/design-system/index.ts";
import { fireAndForget } from "@/features/phase3Data.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { castRoleFor } from "./castRole.ts";
import { externalConnections, isStarred } from "./channels.ts";
import { budgetAlertCounts, isBudgetBrake, isCalmHomeAgent, leadRollupCue, tuckedAgentsCount } from "./agentSupervision.ts";
import { useNavRoom } from "./liveAgentWork.ts";
import { MAIN_AGENT_ID, listSidebarRooms } from "./sidebarRooms.ts";
import { useWorkspaceSpaces } from "./spaces.ts";
import { useScopeActions } from "./useScopeActions.ts";
import { useShellCounts } from "./useShellCounts.ts";
import { useApprovalsByAgent, waitingSubtitle } from "./waiting.ts";

const LazyCreateSpaceDialog = lazy(() => import("./CreateSpaceDialog.tsx").then((m) => ({ default: m.CreateSpaceDialog })));
const LazyCreateChannelDialog = lazy(() => import("./ChannelDialogs.tsx").then((m) => ({ default: m.CreateChannelDialog })));
const LazyTeamDrawer = lazy(() => import("./TeamDrawer.tsx").then((m) => ({ default: m.TeamDrawer })));
const LazyRoomNotificationModal = lazy(() =>
  import("@/features/notifications/RoomNotificationModal.tsx").then((m) => ({ default: m.RoomNotificationModal })),
);

/** "now", "12m", "3h", "2d": how long ago a row last moved. */
export function relativeAgo(at: string | null | undefined, now = Date.now()): string | null {
  if (!at) return null;
  const t = Date.parse(at);
  if (!Number.isFinite(t)) return null;
  const minutes = Math.max(0, Math.floor((now - t) / 60_000));
  if (minutes < 1) return "now";
  if (minutes < 60) return `${minutes}m`;
  const hours = Math.floor(minutes / 60);
  if (hours < 24) return `${hours}h`;
  return `${Math.floor(hours / 24)}d`;
}

/** One row of the flat list: the Lead, a teammate, a channel or a person. */
export interface UnifiedRow {
  key: string;
  room: RoomRow;
  label: string;
  /** How it is drawn: one teammate, a few together, or a person's initials. */
  face: { kind: "teammate"; role: TeammateRole } | { kind: "group"; roles: TeammateRole[] } | { kind: "person"; name: string };
  subtitle: string;
  /** What waits on you there; the subtitle then says what. */
  waiting: number;
  working: boolean;
  lastAt: string | null;
  /** The Lead stays first. */
  pinned: boolean;
}

function subtitleOf(room: RoomRow, waiting: number): string {
  if (waiting > 0) return room.ask?.trim() || waitingSubtitle(waiting);
  if (room.busy) return room.doing?.trim() || "Working…";
  return room.last?.trim() || "";
}

/**
 * The flat list of the W1 sidebar for one Space: the Lead first, then every teammate, channel and person there, the one
 * that moved last on top. External agents' rooms are teammates here, not Spaces of their own.
 */
export function unifiedRows(
  rooms: readonly RoomRow[],
  agents: readonly AgentRow[] | null | undefined,
  spaceId: number,
  approvalsByAgent: ReadonlyMap<string, number>,
  leadLabel: string,
  hasSharedSpaces: boolean,
): UnifiedRow[] {
  const { mainRoom, regularRooms, agentRooms } = listSidebarRooms(rooms, agents);
  const inSpace = (r: RoomRow) => !hasSharedSpaces || (r.space ?? 1) === spaceId;
  const known = new Map((agents ?? []).map((a) => [a.id, a]));
  const out: UnifiedRow[] = [];

  if (mainRoom) {
    const waiting = Math.max(mainRoom.needs, approvalsByAgent.get(MAIN_AGENT_ID) ?? 0);
    out.push({
      key: `room-${mainRoom.id}`,
      room: mainRoom,
      label: leadLabel,
      face: { kind: "teammate", role: "lead" },
      subtitle: subtitleOf(mainRoom, waiting),
      waiting,
      working: mainRoom.busy,
      lastAt: mainRoom.lastAt ?? null,
      pinned: true,
    });
  }

  for (const own of agentRooms) {
    if (!inSpace({ ...own.room, space: own.room.space ?? own.agent.homeSpace ?? 1 })) continue;
    if (!isCalmHomeAgent(own.agent)) continue;
    const brake = isBudgetBrake(own.agent);
    const escalated = Boolean(own.agent.escalationNote) || brake;
    const waiting = Math.max(own.room.needs, own.agent.pendingApprovals ?? 0, approvalsByAgent.get(own.agent.id) ?? 0, escalated ? 1 : 0);
    const baseSubtitle =
      waiting > 0
        ? own.agent.escalationNote || (brake ? "Budget brake reached" : subtitleOf(own.room, waiting))
        : subtitleOf(own.room, waiting);
    const cue = waiting === 0 && !own.room.busy ? leadRollupCue(own.agent, agents ?? []) : null;
    out.push({
      key: `agent-${own.agent.id}`,
      room: own.room,
      label: own.agent.name,
      face: { kind: "teammate", role: castRoleFor(own.agent) },
      subtitle: cue ? (baseSubtitle ? `${cue} · ${baseSubtitle}` : cue) : baseSubtitle,
      waiting,
      working: own.room.busy,
      lastAt: own.room.lastAt ?? null,
      pinned: false,
    });
  }

  for (const room of regularRooms) {
    if (!inSpace(room)) continue;
    const roles = (room.agents ?? []).map((a) => castRoleFor(known.get(a.agent) ?? { id: a.agent, name: a.name }));
    const people = room.externalConnections ?? [];
    const face: UnifiedRow["face"] =
      roles.length > 0
        ? { kind: "group", roles }
        : people.length > 0
          ? { kind: "person", name: people[0]!.name?.trim() || room.name }
          : { kind: "person", name: room.name };
    out.push({
      key: `room-${room.id}`,
      room,
      label: room.name,
      face,
      subtitle: subtitleOf(room, room.needs),
      waiting: room.needs,
      working: room.busy,
      lastAt: room.lastAt ?? null,
      pinned: false,
    });
  }

  const time = (r: UnifiedRow) => (r.lastAt ? Date.parse(r.lastAt) || 0 : 0);
  return out.sort((a, b) => Number(b.pinned) - Number(a.pinned) || time(b) - time(a));
}

function RowFace({ face }: { face: UnifiedRow["face"] }) {
  if (face.kind === "teammate") return <CastTile role={face.role} size={40} radius={12} />;
  if (face.kind === "group") return <CastGroupTile roles={face.roles} size={40} radius={12} />;
  return <InitialsTile name={face.name} size={40} radius={12} />;
}

function SidebarRow({
  row,
  selected,
  now,
  menu,
  onOpen,
  onReviewWaiting,
}: {
  row: UnifiedRow;
  selected: boolean;
  now: number;
  menu: readonly MenuEntry[];
  onOpen: () => void;
  onReviewWaiting: () => void;
}) {
  const ago = relativeAgo(row.lastAt, now);
  return (
    <ContextMenu aria-label={`${row.label} actions`} items={menu}>
      <div
        role="button"
        tabIndex={0}
        data-testid={`sidebar-row-${row.room.id}`}
        aria-current={selected ? "page" : undefined}
        data-waiting={row.waiting > 0 ? "true" : undefined}
        data-working={row.working ? "true" : undefined}
        onClick={onOpen}
        onKeyDown={(e) => {
          if (e.key === "Enter" || e.key === " ") {
            e.preventDefault();
            onOpen();
          }
        }}
        className={cn(
          "group flex h-[60px] cursor-pointer items-center gap-[11px] rounded-[13px] px-2.5 transition-[background-color,box-shadow] duration-150 outline-none",
          "focus-visible:outline-2 focus-visible:outline-offset-[-2px] focus-visible:outline-[var(--eh-focus-ring)]",
          selected
            ? "bg-[var(--eh-card-bg)] shadow-[0_0_0_1px_var(--eh-border-subtle),0_1px_2px_rgba(0,0,0,0.04)]"
            : "hover:bg-[var(--eh-nav-hover)]",
        )}
      >
        <RowFace face={row.face} />
        <div className="min-w-0 flex-1">
          <div className="flex items-center justify-between gap-2 text-row font-semibold tracking-[-0.012em] text-[var(--eh-text)]">
            <span className="truncate">{row.label}</span>
            {row.waiting > 0 ? (
              <button
                type="button"
                data-testid={`sidebar-row-${row.room.id}-waiting`}
                aria-label={waitingSubtitle(row.waiting)}
                title={waitingSubtitle(row.waiting)}
                onClick={(e) => {
                  e.stopPropagation();
                  onReviewWaiting();
                }}
                className="grid h-4 w-4 shrink-0 place-items-center rounded-full focus-visible:outline-2 focus-visible:outline-[var(--eh-focus-ring)]"
              >
                <span aria-hidden="true" className="h-[7px] w-[7px] rounded-full bg-[var(--eh-sun)]" />
              </button>
            ) : row.working ? (
              <span role="img" aria-label="Working" className="mr-[4.5px] h-[7px] w-[7px] shrink-0 rounded-full bg-[var(--eh-success)]" />
            ) : ago ? (
              <span className="shrink-0 text-caption font-normal tracking-normal text-[var(--eh-text-faint)] tabular-nums">{ago}</span>
            ) : null}
          </div>
          {row.subtitle && (
            <p className={cn("truncate text-meta", row.waiting > 0 ? "text-[var(--eh-text-muted)]" : "text-[var(--eh-text-faint)]")}>
              {row.subtitle}
            </p>
          )}
        </div>
      </div>
    </ContextMenu>
  );
}

/** The sidebar's rows for the open Space, the Lead carrying what waits when no row says it itself. */
export function useUnifiedRows(): UnifiedRow[] {
  const state = useWorkspace((s) => s.state);
  const { sharedSpaces, activeSpaceId } = useWorkspaceSpaces();
  const approvalsByAgent = useApprovalsByAgent();
  const { needsCount } = useShellCounts();
  const leadLabel = state?.emberName?.custom && state.emberName.name?.trim() ? state.emberName.name.trim() : "OpenSecond";
  const rows = useMemo(
    () => unifiedRows(state?.rooms ?? [], state?.agents, activeSpaceId, approvalsByAgent, leadLabel, sharedSpaces.length > 0),
    [state?.rooms, state?.agents, activeSpaceId, approvalsByAgent, leadLabel, sharedSpaces.length],
  );
  const shownRows = useMemo(
    () =>
      rows.map((r) =>
        r.pinned && r.waiting === 0 && needsCount > 0
          ? { ...r, waiting: needsCount, subtitle: r.subtitle || waitingSubtitle(needsCount) }
          : r,
      ),
    [rows, needsCount],
  );
  return shownRows;
}

/**
 * The W1 sidebar, one for every Space: the Space pills (Personal, then each shared Space) and `+`, Search, the flat list
 * of who and what you work with, and a footer with you, Apps and Settings. There is no Needs you entry: whatever waits
 * shows as a sun dot on its row (the dot opens it) and as the Lead's greeting.
 */
export function UnifiedSidebar({ isMac }: { isMac: boolean }) {
  const store = useWorkspaceStoreApi();
  const state = useWorkspace((s) => s.state);
  const route = useWorkspace((s) => s.route);
  const activeRoom = useWorkspace((s) => s.activeRoom);
  const connectionMode = useWorkspace((s) => s.connectionMode);
  const connectionsCache = useWorkspace((s) => s.connectionsCache);
  const ownerName = useWorkspace((s) => s.ownerName);
  const navRoom = useNavRoom();
  const { sharedSpaces, activeSpaceId } = useWorkspaceSpaces();
  const actions = useScopeActions();
  const [creating, setCreating] = useState<"space" | "channel" | null>(null);
  const [notifyRoom, setNotifyRoom] = useState<number | null>(null);
  const [teamOpen, setTeamOpen] = useState(false);

  const shownRows = useUnifiedRows();
  const teamCount = state?.agents?.length ?? 0;
  const tuckedCount = tuckedAgentsCount(state?.agents);
  const budgetAlerts = budgetAlertCounts(state?.agents);
  const previewAppsCount = useWorkspace((s) => s.previewAppsCount);
  const liveAppsCount = useMemo(
    () => connectionsCache.filter((c) => c.state === "connected" || c.state === "read_only").length,
    [connectionsCache],
  );
  const appsCount = liveAppsCount || previewAppsCount || 0;
  const now = Date.now();
  const inRoom = (id: number) => (route.kind === "room" && activeRoom === id) || navRoom === id;
  const online = connectionMode === "live" || connectionMode === "preview";
  const modKey = isMac ? "⌘" : "Ctrl ";
  const me = (ownerName?.trim() || "You").slice(0, 1).toUpperCase();
  const pills = [{ id: 1, name: "Personal" }, ...sharedSpaces.map((s) => ({ id: s.id, name: s.name }))];

  const menuFor = (room: RoomRow): MenuEntry[] => {
    const starred = isStarred(state, room.id);
    return [
      {
        id: "star",
        label: starred ? "Unstar" : "Star",
        icon: <Icon name="star" weight={starred ? "fill" : "regular"} className="h-3.5 w-3.5" />,
        onSelect: () => fireAndForget(actions.toggleStar(room.id)),
      },
      {
        id: "notifications",
        label: "Icon & notifications…",
        icon: <Icon name="bell" className="h-3.5 w-3.5" />,
        onSelect: () => setNotifyRoom(room.id),
      },
    ];
  };

  const people = externalConnections(state).length;

  return (
    <div
      data-testid="workspace-sidebar"
      data-variant="unified"
      data-people={people}
      className="flex h-full flex-col border-r border-[var(--eh-border-subtle)] bg-[var(--eh-sidebar-bg)]"
    >
      {/* macOS draws its window buttons over the top-left corner: the pills sit just under them. */}
      {isMac && <div aria-hidden="true" className="eh-drag-region h-7 shrink-0" />}
      <div className={cn("flex h-[60px] shrink-0 items-center gap-2 px-3", isMac && "-mt-2.5")}>
        <div role="tablist" aria-label="Spaces" className="flex h-[34px] min-w-0 flex-1 rounded-full bg-[var(--eh-pressed)] p-[3px]">
          {pills.map((p) => {
            const on = p.id === activeSpaceId;
            return (
              <button
                key={p.id}
                type="button"
                role="tab"
                aria-selected={on}
                data-testid={`space-pill-${p.id}`}
                onClick={() => store.getState().setActiveSpaceId(p.id)}
                className={cn(
                  "min-w-0 flex-auto truncate rounded-full px-2 text-meta transition-colors duration-150 focus-visible:outline-2 focus-visible:outline-[var(--eh-focus-ring)]",
                  on
                    ? "bg-[var(--eh-card-bg)] font-semibold text-[var(--eh-text)] shadow-[0_0_0_1px_var(--eh-border-subtle),0_1px_2px_rgba(0,0,0,0.06)]"
                    : "font-medium text-[var(--eh-text-muted)] hover:text-[var(--eh-text)]",
                )}
              >
                {p.name}
              </button>
            );
          })}
        </div>
        <DropdownMenu
          align="end"
          aria-label="New"
          items={[
            {
              id: "new-chat",
              label: "New chat",
              icon: <Icon name="message" className="h-3.5 w-3.5" />,
              onSelect: () => store.getState().openTaskLauncher({ mode: "create" }),
            },
            {
              id: "new-channel",
              label: "New channel…",
              icon: <Icon name="hash" className="h-3.5 w-3.5" />,
              onSelect: () => setCreating("channel"),
            },
            {
              id: "new-teammate",
              label: "Add a teammate…",
              icon: <Icon name="user-plus" className="h-3.5 w-3.5" />,
              onSelect: () => store.getState().navigate({ kind: "settings", pane: "agents" }),
            },
            {
              id: "import-teammate",
              label: "Import a teammate…",
              icon: <Icon name="download" className="h-3.5 w-3.5" />,
              onSelect: () => store.getState().openTeammateImport(),
            },
            {
              id: "new-space",
              label: "New space…",
              icon: <Icon name="folder-plus" className="h-3.5 w-3.5" />,
              onSelect: () => setCreating("space"),
            },
          ]}
          trigger={({ toggle, ...aria }) => (
            <button
              type="button"
              aria-label="New"
              data-testid="sidebar-new"
              onClick={toggle}
              {...aria}
              className="grid h-[34px] w-[34px] shrink-0 place-items-center rounded-full border border-[var(--eh-border)] text-[var(--eh-text-muted)] transition-colors duration-150 hover:border-[var(--eh-border-heavy)] hover:text-[var(--eh-text)] focus-visible:outline-2 focus-visible:outline-[var(--eh-focus-ring)]"
            >
              <Icon name="plus" className="h-4 w-4" />
            </button>
          )}
        />
      </div>

      <div className="shrink-0 px-3 pt-0.5 pb-2.5">
        <button
          type="button"
          data-testid="sidebar-nav-search"
          onClick={() => store.getState().setSpotlightOpen(true)}
          className="flex h-9 w-full items-center gap-[11px] rounded-[10px] px-2.5 text-row font-medium text-[var(--eh-text-muted)] transition-colors duration-150 hover:bg-[var(--eh-nav-hover)] focus-visible:outline-2 focus-visible:outline-[var(--eh-focus-ring)]"
        >
          <Icon name="search" className="h-[18px] w-[18px]" aria-hidden="true" />
          <span className="flex-1 text-left">Search</span>
          <kbd className="font-sans text-kbd font-medium text-[var(--eh-text-faint)]">{modKey}K</kbd>
        </button>
      </div>

      <nav
        aria-label="Chats"
        className="mx-3 flex min-h-0 flex-1 flex-col gap-0.5 overflow-y-auto border-t border-[var(--eh-border-subtle)] pt-2.5 pb-3"
      >
        {shownRows.map((row) => (
          <SidebarRow
            key={row.key}
            row={row}
            now={now}
            selected={inRoom(row.room.id)}
            menu={menuFor(row.room)}
            onOpen={() => store.getState().selectRoom(row.room.id)}
            onReviewWaiting={() => store.getState().navigate({ kind: "needs" })}
          />
        ))}
        {teamCount > 0 && (
          <button
            type="button"
            data-testid="sidebar-open-team-drawer"
            onClick={() => setTeamOpen(true)}
            className="mt-1 flex h-9 items-center justify-between gap-2 rounded-[10px] px-2.5 text-meta font-medium text-[var(--eh-text-muted)] hover:bg-[var(--eh-nav-hover)] hover:text-[var(--eh-text)]"
          >
            <span className="flex items-center gap-2">
              <Icon name="users" className="h-4 w-4" aria-hidden="true" />
              Team
            </span>
            <span className="flex items-center gap-1.5 text-caption tabular-nums">
              {(budgetAlerts.brakes > 0 || budgetAlerts.warnings > 0) && (
                <span
                  className={cn("h-2 w-2 rounded-full", budgetAlerts.brakes > 0 ? "bg-[var(--eh-danger)]" : "bg-[var(--eh-sun)]")}
                  aria-label={budgetAlerts.brakes > 0 ? "Budget brake" : "Budget warning"}
                />
              )}
              {tuckedCount > 0 ? `${tuckedCount} tucked` : teamCount}
            </span>
          </button>
        )}
      </nav>

      <div className="flex h-16 shrink-0 items-center gap-2 border-t border-[var(--eh-border-subtle)] px-3">
        <button
          type="button"
          data-testid="sidebar-nav-me"
          aria-label={online ? "You, online: settings" : "You, offline: settings"}
          title="Settings"
          onClick={() => store.getState().navigate({ kind: "settings" })}
          className="relative grid h-[34px] w-[34px] shrink-0 place-items-center rounded-full bg-[var(--eh-pressed)] text-list font-semibold text-[var(--eh-text)] focus-visible:outline-2 focus-visible:outline-[var(--eh-focus-ring)]"
        >
          {me}
          <span
            aria-hidden="true"
            className={cn(
              "absolute -right-px -bottom-px h-2.5 w-2.5 rounded-full border-2 border-[var(--eh-sidebar-bg)]",
              online ? "bg-[var(--eh-success)]" : "bg-[var(--eh-text-faint)]",
            )}
          />
        </button>
        <button
          type="button"
          data-testid="sidebar-nav-connections"
          aria-current={route.kind === "connections" ? "page" : undefined}
          onClick={() => store.getState().navigate({ kind: "connections" })}
          className={cn(
            "flex h-[34px] flex-1 items-center justify-center gap-[7px] rounded-full border text-tab transition-colors duration-150 focus-visible:outline-2 focus-visible:outline-[var(--eh-focus-ring)]",
            route.kind === "connections"
              ? "border-[var(--eh-border-heavy)] bg-[var(--eh-pressed)] font-semibold text-[var(--eh-text)]"
              : "border-[var(--eh-border)] font-medium text-[var(--eh-text)] hover:border-[var(--eh-border-heavy)]",
          )}
        >
          <Icon name="layout-grid" className="h-4 w-4" aria-hidden="true" />
          <span>Apps</span>
          <span className="text-[var(--eh-text-faint)]">·</span>
          <span data-testid="sidebar-apps-count" className="text-[var(--eh-text-faint)] tabular-nums">
            {appsCount}
          </span>
        </button>
        <button
          type="button"
          data-testid="sidebar-nav-settings"
          aria-label="Settings"
          aria-current={route.kind === "settings" ? "page" : undefined}
          onClick={() => store.getState().navigate({ kind: "settings" })}
          className={cn(
            "grid h-[34px] w-[34px] shrink-0 place-items-center rounded-full border text-[var(--eh-text-muted)] transition-colors duration-150 hover:border-[var(--eh-border-heavy)] hover:text-[var(--eh-text)] focus-visible:outline-2 focus-visible:outline-[var(--eh-focus-ring)]",
            route.kind === "settings"
              ? "border-[var(--eh-border-heavy)] bg-[var(--eh-pressed)] text-[var(--eh-text)]"
              : "border-[var(--eh-border)]",
          )}
        >
          <Icon name="settings" className="h-4 w-4" />
        </button>
      </div>

      {teamOpen && (
        <Suspense fallback={null}>
          <LazyTeamDrawer open onOpenChange={setTeamOpen} />
        </Suspense>
      )}
      {creating === "space" && (
        <Suspense fallback={null}>
          <LazyCreateSpaceDialog open onOpenChange={(open) => !open && setCreating(null)} />
        </Suspense>
      )}
      {creating === "channel" && (
        <Suspense fallback={null}>
          <LazyCreateChannelDialog
            open
            onOpenChange={(open) => !open && setCreating(null)}
            spaceId={activeSpaceId}
            spaceName={pills.find((p) => p.id === activeSpaceId)?.name}
          />
        </Suspense>
      )}
      {notifyRoom !== null && (
        <Suspense fallback={null}>
          <LazyRoomNotificationModal roomId={notifyRoom} open onOpenChange={(open) => !open && setNotifyRoom(null)} />
        </Suspense>
      )}
    </div>
  );
}
