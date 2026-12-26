import { Suspense, lazy, useEffect, useMemo, useRef, useState, type KeyboardEvent } from "react";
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
import { DesktopGroupAvatar, TeammateFaceRing, type DesktopGroupFace } from "@/features/issues/IssueIcons.tsx";
import { isIssuesChannel, issuesChannelSummary } from "@/features/issues/issuesChannel.ts";
import { useIssuesBoardStore } from "@/features/issues/issuesBoardStore.ts";
import {
  buildTeammateRings,
  RING_STATE_ORDER,
  ringIssueStateOf,
  type RingIssue,
  type RingIssueState,
  type TeammateRingSummary,
} from "@/features/issues/ringsModel.ts";
import { openRoomSidebarThread } from "@/features/chat/sidebar/roomSidebarStore.ts";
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
const LazyTeammateIssuesPopover = lazy(() =>
  import("@/features/issues/TeammateIssuesPopover.tsx").then((m) => ({ default: m.TeammateIssuesPopover })),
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

/** One row of the flat list: the Lead, a teammate, `# issues`, a channel or a person. */
export interface UnifiedRow {
  key: string;
  room: RoomRow;
  label: string;
  /** Accountable agent id for teammate rows (`"main"` for Lead). */
  agentId?: string;
  /** How it is drawn: one teammate (round + ring), `# issues` (square sky emblem), a group, or a person's initials. */
  face:
    | { kind: "teammate"; role: TeammateRole }
    | { kind: "issues" }
    | { kind: "group"; roles: TeammateRole[] }
    | { kind: "person"; name: string };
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
      agentId: MAIN_AGENT_ID,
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
      agentId: own.agent.id,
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
    const face: UnifiedRow["face"] = isIssuesChannel(room)
      ? { kind: "issues" }
      : roles.length > 0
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

function RowFace({
  face,
  issuesFaces = [],
  issuesStates = [],
}: {
  face: UnifiedRow["face"];
  issuesFaces?: readonly DesktopGroupFace[];
  issuesStates?: readonly RingIssueState[];
}) {
  if (face.kind === "issues") {
    return (
      <span data-testid="sidebar-issues-tile" aria-hidden="true" className="-m-1 flex h-12 w-12 shrink-0 items-center justify-center">
        <DesktopGroupAvatar faces={issuesFaces} states={issuesStates} size={48} showRing />
      </span>
    );
  }
  if (face.kind === "teammate") return <CastTile role={face.role} size={40} radius={999} />;
  if (face.kind === "group") return <CastGroupTile roles={face.roles} size={40} radius={12} />;
  return <InitialsTile name={face.name} size={40} radius={12} />;
}

function SidebarRow({
  row,
  ring,
  ringOpen,
  issuesFaces,
  issuesStates,
  selected,
  now,
  menu,
  onOpen,
  onOpenRing,
  onReviewWaiting,
}: {
  row: UnifiedRow;
  ring?: TeammateRingSummary;
  ringOpen: boolean;
  issuesFaces?: readonly DesktopGroupFace[];
  issuesStates?: readonly RingIssueState[];
  selected: boolean;
  now: number;
  menu: readonly MenuEntry[];
  onOpen: () => void;
  onOpenRing: (agentId: string, rect: DOMRect) => void;
  onReviewWaiting: () => void;
}) {
  const ago = relativeAgo(row.lastAt, now);
  const hasTeammateRing = row.face.kind === "teammate" && Boolean(row.agentId);
  const chatAria = row.subtitle ? `${row.label}: ${row.subtitle}` : row.label;
  return (
    <ContextMenu aria-label={`${row.label} actions`} items={menu}>
      <div
        data-sidebar-row="true"
        data-testid={`sidebar-row-${row.room.id}`}
        data-waiting={row.waiting > 0 ? "true" : undefined}
        data-working={row.working ? "true" : undefined}
        onClick={(e) => {
          const target = e.target as HTMLElement | null;
          if (target?.closest?.("[data-ring-button='true']") || target?.closest?.("[data-waiting-button='true']")) return;
          onOpen();
        }}
        className={cn(
          "group relative flex h-[60px] cursor-pointer items-center gap-[11px] rounded-[13px] px-2.5 transition-[background-color,box-shadow] duration-150",
          selected
            ? "bg-[var(--eh-card-bg)] shadow-[0_0_0_1px_var(--eh-border-subtle),0_1px_2px_rgba(0,0,0,0.04)]"
            : "hover:bg-[var(--eh-nav-hover)]",
        )}
      >
        {hasTeammateRing && row.face.kind === "teammate" && row.agentId ? (
          <TeammateFaceRing
            role={row.face.role}
            name={row.label}
            ring={ring}
            size="md"
            interactive
            expanded={ringOpen}
            data-testid={`sidebar-row-ring-${row.room.id}`}
            onClick={() => {
              const btn = document.querySelector<HTMLElement>(`[data-testid="sidebar-row-ring-${row.room.id}"]`);
              if (ring && ring.issues.length > 0 && btn) {
                onOpenRing(row.agentId!, btn.getBoundingClientRect());
              } else {
                onOpen();
              }
            }}
          />
        ) : (
          <RowFace face={row.face} issuesFaces={issuesFaces} issuesStates={issuesStates} />
        )}
        <button
          type="button"
          data-chat-button="true"
          data-testid={`sidebar-row-chat-${row.room.id}`}
          aria-label={chatAria}
          aria-current={selected ? "page" : undefined}
          onClick={(e) => {
            e.stopPropagation();
            onOpen();
          }}
          className="absolute inset-0 z-[1] rounded-[13px] focus-visible:outline-2 focus-visible:outline-offset-[-2px] focus-visible:outline-[var(--eh-focus-ring)]"
        />
        <div className="pointer-events-none relative z-[1] min-w-0 flex-1">
          <div className="flex items-center justify-between gap-2 text-row font-semibold tracking-[-0.012em] text-[var(--eh-text)]">
            <span className="truncate">{row.label}</span>
            {row.waiting > 0 ? (
              <button
                type="button"
                data-waiting-button="true"
                data-testid={`sidebar-row-${row.room.id}-waiting`}
                aria-label={waitingSubtitle(row.waiting)}
                title={waitingSubtitle(row.waiting)}
                onClick={(e) => {
                  e.stopPropagation();
                  onReviewWaiting();
                }}
                className="pointer-events-auto relative z-[2] grid h-4 w-4 shrink-0 place-items-center rounded-full focus-visible:outline-2 focus-visible:outline-[var(--eh-focus-ring)]"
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
  const hasSharedSpaces = sharedSpaces.length > 0;
  const leadLabel = state?.emberName?.custom && state.emberName.name?.trim() ? state.emberName.name.trim() : "OpenSecond";
  const rows = useMemo(
    () => unifiedRows(state?.rooms ?? [], state?.agents, activeSpaceId, approvalsByAgent, leadLabel, hasSharedSpaces),
    [state?.rooms, state?.agents, activeSpaceId, approvalsByAgent, leadLabel, hasSharedSpaces],
  );
  const activeUrl = useWorkspace((s) => s.activeUrl);
  const boardCounts = useIssuesBoardStore((s) => s.boardCountsBySpace[`${activeUrl}:${activeSpaceId}`]);
  const issuesSummary = useMemo(() => {
    if (boardCounts) {
      const { openCount, needsCount } = boardCounts;
      const preview =
        openCount === 0
          ? "No open issues"
          : needsCount > 0
            ? `${needsCount} need${needsCount === 1 ? "s" : ""} you, ${openCount} open`
            : `${openCount} open`;
      return { openCount, needsCount, preview };
    }
    return issuesChannelSummary(state?.issues, activeSpaceId, hasSharedSpaces);
  }, [activeSpaceId, boardCounts, hasSharedSpaces, state?.issues]);
  const shownRows = useMemo(
    () =>
      rows.map((r) => {
        if (r.face.kind === "issues") {
          return { ...r, subtitle: issuesSummary.preview, waiting: issuesSummary.needsCount };
        }
        if (r.pinned && r.waiting === 0 && needsCount > 0) {
          return { ...r, waiting: needsCount, subtitle: r.subtitle || waitingSubtitle(needsCount) };
        }
        return r;
      }),
    [rows, needsCount, issuesSummary],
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
  const [openRing, setOpenRing] = useState<{
    agentId: string;
    anchorRect: { top: number; left: number; right: number; bottom: number };
    visitedIds: Set<string>;
  } | null>(null);
  const ensuredSpacesRef = useRef<Set<string>>(new Set());
  const activeUrl = useWorkspace((s) => s.activeUrl);

  const shownRows = useUnifiedRows();
  const hasSharedSpaces = sharedSpaces.length > 0;
  const rings = useMemo(() => buildTeammateRings(state, activeSpaceId, hasSharedSpaces), [state, activeSpaceId, hasSharedSpaces]);
  const issuesFaces = useMemo<DesktopGroupFace[]>(() => {
    const enabled = (state?.agents ?? []).filter((a) => a.enabled);
    const ordered = [...enabled].sort((a, b) => Number(b.id === MAIN_AGENT_ID) - Number(a.id === MAIN_AGENT_ID));
    return ordered.slice(0, 4).map((a) => ({ id: a.id, name: a.name, role: castRoleFor(a) }));
  }, [state?.agents]);
  const issuesRingStates = useMemo<RingIssueState[]>(() => {
    const states: RingIssueState[] = [];
    for (const issue of state?.issues ?? []) {
      if (hasSharedSpaces && activeSpaceId !== null && issue.spaceId != null && issue.spaceId !== activeSpaceId) continue;
      const st = ringIssueStateOf(issue);
      if (st) states.push(st);
    }
    states.sort((a, b) => RING_STATE_ORDER.indexOf(a) - RING_STATE_ORDER.indexOf(b));
    return states;
  }, [activeSpaceId, hasSharedSpaces, state?.issues]);
  const orderedAgentIds = useMemo(() => shownRows.map((r) => r.agentId).filter((id): id is string => Boolean(id)), [shownRows]);

  useEffect(() => {
    if (connectionMode !== "live") return;
    const client = store.getState().getClient();
    if (!client?.ensureIssuesChannel || !state?.rooms) return;
    if (shownRows.some((r) => r.face.kind === "issues")) return;
    const key = `${activeUrl}:${activeSpaceId}`;
    if (ensuredSpacesRef.current.has(key)) return;
    ensuredSpacesRef.current.add(key);
    client
      .ensureIssuesChannel({ spaceId: activeSpaceId })
      .then((res) => (res.created ? store.getState().refreshRoomState() : undefined))
      .catch(() => undefined);
  }, [activeSpaceId, activeUrl, connectionMode, shownRows, state?.rooms, store]);

  const sidebarEdgeOf = (rect: DOMRect) => {
    const sidebarRight = document.querySelector<HTMLElement>("[data-testid='workspace-sidebar']")?.getBoundingClientRect().right;
    return {
      top: rect.top,
      left: rect.left,
      right: sidebarRight && sidebarRight > 0 ? sidebarRight : rect.right,
      bottom: rect.bottom,
    };
  };

  const handleOpenRing = (agentId: string, rect: DOMRect) => {
    setOpenRing((cur) =>
      cur && cur.agentId === agentId
        ? null
        : {
            agentId,
            anchorRect: sidebarEdgeOf(rect),
            visitedIds: new Set([agentId]),
          },
    );
  };

  const handleSelectRingAgent = (nextAgentId: string) => {
    const nextRow = shownRows.find((r) => r.agentId === nextAgentId);
    const btn = nextRow ? document.querySelector<HTMLElement>(`[data-testid="sidebar-row-ring-${nextRow.room.id}"]`) : null;
    const rect = btn?.getBoundingClientRect();
    setOpenRing((cur) => {
      const visited = new Set(cur?.visitedIds ?? []);
      visited.add(nextAgentId);
      return {
        agentId: nextAgentId,
        anchorRect: rect ? sidebarEdgeOf(rect) : (cur?.anchorRect ?? { top: 80, left: 16, right: 272, bottom: 128 }),
        visitedIds: visited,
      };
    });
  };

  const closeRingPopover = (restoreFocus = false) => {
    const prevId = openRing?.agentId;
    setOpenRing(null);
    if (restoreFocus && prevId) {
      const row = shownRows.find((r) => r.agentId === prevId);
      if (row) document.querySelector<HTMLElement>(`[data-testid="sidebar-row-ring-${row.room.id}"]`)?.focus();
    }
  };

  const handleRowsKeyDown = (e: KeyboardEvent<HTMLElement>) => {
    const target = e.target as HTMLElement | null;
    const currentRow = target?.closest?.("[data-sidebar-row='true']") as HTMLElement | null;
    if (!currentRow) return;
    if (e.key === "ArrowLeft" || e.key === "ArrowRight") {
      const next = currentRow.querySelector<HTMLElement>(e.key === "ArrowLeft" ? "[data-ring-button='true']" : "[data-chat-button='true']");
      if (next) {
        e.preventDefault();
        next.focus();
      }
      return;
    }
    if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
    const onRing = Boolean(target?.matches?.("[data-ring-button='true']"));
    const dir = e.key === "ArrowDown" ? 1 : -1;
    const allRows = Array.from(e.currentTarget.querySelectorAll<HTMLElement>("[data-sidebar-row='true']"));
    let idx = allRows.indexOf(currentRow);
    while (true) {
      idx += dir;
      if (idx < 0 || idx >= allRows.length) break;
      const candidate = allRows[idx]!;
      const btn = onRing
        ? candidate.querySelector<HTMLElement>("[data-ring-button='true']")
        : candidate.querySelector<HTMLElement>("[data-chat-button='true']");
      if (btn) {
        e.preventDefault();
        btn.focus();
        btn.scrollIntoView?.({ block: "nearest" });
        break;
      }
    }
  };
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
        onKeyDown={handleRowsKeyDown}
        className="mx-3 flex min-h-0 flex-1 flex-col gap-0.5 overflow-y-auto border-t border-[var(--eh-border-subtle)] pt-2.5 pb-3"
      >
        {shownRows.map((row) => {
          const ring = row.agentId ? rings.get(row.agentId) : undefined;
          return (
            <SidebarRow
              key={row.key}
              row={row}
              ring={ring}
              ringOpen={Boolean(openRing && row.agentId && openRing.agentId === row.agentId)}
              issuesFaces={row.face.kind === "issues" ? issuesFaces : undefined}
              issuesStates={row.face.kind === "issues" ? issuesRingStates : undefined}
              now={now}
              selected={inRoom(row.room.id)}
              menu={menuFor(row.room)}
              onOpen={() => {
                setOpenRing(null);
                store.getState().selectRoom(row.room.id);
              }}
              onOpenRing={handleOpenRing}
              onReviewWaiting={() => store.getState().navigate({ kind: "needs" })}
            />
          );
        })}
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
      {openRing && (
        <Suspense fallback={null}>
          <LazyTeammateIssuesPopover
            agentId={openRing.agentId}
            anchorRect={openRing.anchorRect}
            orderedAgentIds={orderedAgentIds}
            rings={rings}
            visitedIds={openRing.visitedIds}
            onSelectAgent={handleSelectRingAgent}
            onOpenChat={(roomId) => store.getState().selectRoom(roomId)}
            onOpenThread={(issue: RingIssue) => {
              store.getState().selectRoom(issue.channelId ?? issue.chatRoom);
              openRoomSidebarThread(issue.channelId ?? issue.chatRoom, `task:${issue.taskId}`);
            }}
            onClose={(restoreFocus) => closeRingPopover(restoreFocus)}
          />
        </Suspense>
      )}
    </div>
  );
}
