import { useMemo, useRef, useState } from "react";
import type { RoomRow } from "@/api/types.ts";
import { CastTile, ContextMenu, DropdownMenu, Icon, Input, LivingEmberMark, Tooltip, type MenuEntry } from "@/design-system/index.ts";
import { RoomNotificationModal } from "@/features/notifications/RoomNotificationModal.tsx";
import { effectiveNotificationMode } from "@/state/roomNotifications.ts";
import { fireAndForget } from "@/features/phase3Data.ts";
import { useWorkingAgents } from "@/features/chat/agent/useLiveAgents.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { useAgentsPluginEnabled, useAgentsRuntime } from "@/plugins/agents/agentsRouteIds.ts";
import { navigateToTasksRoute, TASKS_ROUTE_IDS } from "@/plugins/tasks/tasksRouteIds.ts";
import { AddExternalPeopleDialog, CreateChannelDialog, DeleteChannelDialog } from "./ChannelDialogs.tsx";
import {
  canDeleteChannel,
  channelIcon,
  externalConnections,
  filterChannels,
  isBoundedScope,
  sortChannels,
  sidebarAgents,
  starredRooms,
  type ChannelShow,
  type ChannelSort,
} from "./channels.ts";
import { castRoleFor } from "./castRole.ts";
import { SB_HEAD_BUTTON, SbAvatar, SbRow, SbSection, readGroupOpen, writeGroupOpen } from "./sidebarParts.tsx";
import { isPaused } from "./sidebarRooms.ts";
import { useScopeActions } from "./useScopeActions.ts";
import { useShellCounts } from "./useShellCounts.ts";
import { useApprovalsByAgent } from "./waiting.ts";

const ROW_ICON = "h-4 w-4 shrink-0";
const HEAD_BUTTON = SB_HEAD_BUTTON;

function readPref<T extends string>(key: string, fallback: T, allowed: readonly T[]): T {
  try {
    const v = typeof localStorage === "undefined" ? null : localStorage.getItem(`opensecond:channels:${key}`);
    return allowed.includes(v as T) ? (v as T) : fallback;
  } catch {
    return fallback;
  }
}

function writePref(key: string, value: string) {
  try {
    if (typeof localStorage !== "undefined") localStorage.setItem(`opensecond:channels:${key}`, value);
  } catch {
    // Restricted storage: the choice lasts this session.
  }
}

function useFold(id: string, fallback = true): [boolean, () => void] {
  const [open, setOpen] = useState(() => readGroupOpen(id, fallback));
  return [
    open,
    () => {
      writeGroupOpen(id, !open);
      setOpen(!open);
    },
  ];
}

/** One Channel (or starred Thread or Task) row: `#` or `🔒` and the name; bold and full contrast while unread. */
function ScopeRow({
  room,
  selected,
  testId,
  onOpen,
  onReviewWaiting,
  menu,
}: {
  room: RoomRow;
  selected: boolean;
  testId: string;
  onOpen: () => void;
  onReviewWaiting: () => void;
  menu: readonly MenuEntry[];
}) {
  const prefs = useWorkspace((s) => s.roomNotificationsByRoom[room.id] ?? room.notifications ?? null);
  const muted = effectiveNotificationMode(prefs) === "muted";
  const unread = room.unread > 0 && !muted;
  const bounded = isBoundedScope(room);
  const priv = !bounded && channelIcon(room) === "lock";
  return (
    <ContextMenu aria-label={`${room.name} actions`} items={menu}>
      <SbRow
        data-testid={testId}
        data-unread={unread ? "true" : undefined}
        data-visibility={bounded ? "thread" : priv ? "private" : "public"}
        label={room.name}
        title={isPaused(room) ? `${room.name} (paused)` : undefined}
        selected={selected}
        leading={
          bounded ? (
            <Icon name={room.task != null ? "check-square" : "message"} className={ROW_ICON} aria-hidden="true" />
          ) : priv ? (
            <Icon name="lock" className={ROW_ICON} aria-label="Private channel" />
          ) : (
            <span aria-label="Public channel" className="text-[var(--eh-text-faint)]">
              #
            </span>
          )
        }
        trailing={
          room.busy || muted || (unread && room.needs <= 0) ? (
            <>
              {room.busy && <LivingEmberMark size={12} state="working" />}
              {muted && <Icon name="bell-off" className="h-3 w-3 shrink-0 text-[var(--eh-text-faint)]" aria-label="Muted" />}
              {unread && room.needs <= 0 && <span aria-label="Unread" className="h-1.5 w-1.5 rounded-full bg-[var(--eh-text)]" />}
            </>
          ) : undefined
        }
        waiting={room.needs}
        onReviewWaiting={onReviewWaiting}
        onClick={onOpen}
      />
    </ContextMenu>
  );
}

export interface ChannelsSectionsProps {
  /** The active Space's own Channels (no Main, no Threads, no external agents' rooms). */
  channels: readonly RoomRow[];
  mainRoom: RoomRow | undefined;
  /** Active Space id (`1` = Personal). */
  spaceId?: number;
  /** Optional display label for a non-Personal Space. */
  spaceName?: string;
  isOpen: (roomId: number) => boolean;
  assistantBusy: boolean;
  assistantDoing?: string | null;
}

/**
 * The Space's Slack-style sections (ADR 0045 §6): Starred, External connections with `+ Add external people`, Channels with
 * `+`, filter and `⋮`, and the Agents.
 */
export function ChannelsSections({
  channels,
  mainRoom,
  spaceId = 1,
  spaceName,
  isOpen,
  assistantBusy,
  assistantDoing,
}: ChannelsSectionsProps) {
  const store = useWorkspaceStoreApi();
  const state = useWorkspace((s) => s.state);
  const activeRoom = useWorkspace((s) => s.activeRoom);
  const agentsEnabled = useAgentsPluginEnabled();
  const agentsRuntime = useAgentsRuntime();
  const actions = useScopeActions();
  const mainRoomId = mainRoom?.id ?? 1;

  const [channelsOpen, toggleChannels] = useFold("channels:personal");
  const [agentsOpen, toggleAgents] = useFold("agents:personal");
  const [externalOpen, toggleExternal] = useFold("external:personal");
  const [sort, setSortState] = useState<ChannelSort>(() => readPref("sort", "az", ["az", "recent"] as const));
  const [show, setShowState] = useState<ChannelShow>(() => readPref("show", "all", ["all", "unread"] as const));
  const [filtering, setFiltering] = useState(false);
  const [query, setQuery] = useState("");
  const filterRef = useRef<HTMLInputElement | null>(null);
  const [creating, setCreating] = useState(false);
  const [addingPeople, setAddingPeople] = useState(false);
  const [iconRoomId, setIconRoomId] = useState<number | null>(null);
  const [deleteTarget, setDeleteTarget] = useState<{ id: number; name: string } | null>(null);

  const setSort = (v: ChannelSort) => {
    writePref("sort", v);
    setSortState(v);
  };
  const setShow = (v: ChannelShow) => {
    writePref("show", v);
    setShowState(v);
  };

  const starred = useMemo(() => {
    const all = starredRooms(state);
    return spaceId > 1 ? all.filter((r) => (r.space ?? 1) === spaceId) : all;
  }, [spaceId, state]);
  const people = useMemo(() => externalConnections(state), [state]);
  const agents = useMemo(() => sidebarAgents(state, channels, mainRoomId), [state, channels, mainRoomId]);
  const workingAgents = useWorkingAgents();
  const rows = useMemo(
    () => filterChannels(sortChannels(channels, sort), query, show, activeRoom),
    [activeRoom, channels, query, show, sort],
  );
  const roomsById = useMemo(() => new Map((state?.rooms ?? []).map((r) => [r.id, r])), [state?.rooms]);

  const open = (roomId: number) => store.getState().selectRoom(roomId);
  const reviewWaiting = () => {
    if (!navigateToTasksRoute(store.getState().navigate, TASKS_ROUTE_IDS.needsYou)) {
      store.getState().navigate({ kind: "approvals" });
    }
  };
  const { needsCount } = useShellCounts();
  const approvalsByAgent = useApprovalsByAgent();
  const menuFor = (room: RoomRow): MenuEntry[] => {
    const isStarredNow = starred.some((r) => r.id === room.id);
    return [
      {
        id: "star",
        label: isStarredNow ? "Unstar" : "Star",
        icon: <Icon name="star" weight={isStarredNow ? "fill" : "regular"} className="h-3.5 w-3.5" />,
        onSelect: () => fireAndForget(actions.toggleStar(room.id)),
      },
      {
        id: "room-icon",
        label: "Channel icon & notifications…",
        icon: <Icon name="palette" className="h-3.5 w-3.5" />,
        onSelect: () => setIconRoomId(room.id),
      },
      ...(canDeleteChannel(room, { mainId: mainRoomId, agents: state?.agents })
        ? [
            { kind: "separator" as const, id: `sep-del-${room.id}` },
            {
              id: "delete-channel",
              label: "Delete channel…",
              icon: <Icon name="trash" className="h-3.5 w-3.5" />,
              danger: true,
              onSelect: () => setDeleteTarget({ id: room.id, name: room.name }),
            },
          ]
        : []),
    ];
  };

  const closeFilter = () => {
    setQuery("");
    setFiltering(false);
  };

  return (
    <div className="flex flex-col">
      <section data-testid="sidebar-starred-section" className="flex flex-col">
        <SbRow label="Starred" leading={<Icon name="star" className={ROW_ICON} aria-hidden="true" />} />
        {starred.map((room) => (
          <ScopeRow
            key={`star-${room.id}`}
            room={room}
            testId={`sidebar-starred-${room.id}`}
            selected={isOpen(room.id)}
            onOpen={() => open(room.id)}
            onReviewWaiting={reviewWaiting}
            menu={menuFor(room)}
          />
        ))}
      </section>

      {/* External: the people from outside the Space, and where they are. */}
      <section data-testid="sidebar-external-section" className="flex flex-col">
        <SbSection
          id="external"
          title="External"
          open={externalOpen}
          onToggle={toggleExternal}
          testId="sidebar-external-heading"
          actions={
            <Tooltip content="Add external people">
              <button
                type="button"
                aria-label="Add external people"
                data-testid="sidebar-add-external"
                className={HEAD_BUTTON}
                onClick={() => setAddingPeople(true)}
              >
                <Icon name="plus" className="h-3.5 w-3.5" />
              </button>
            </Tooltip>
          }
        />
        {externalOpen && (
          <div id="section-external" className="flex flex-col">
            {people.map((person) => {
              const where = roomsById.get(person.room);
              const name = person.name?.trim() || person.address;
              return (
                <SbRow
                  key={`ext-${person.id}`}
                  data-testid={`sidebar-external-${person.id}`}
                  label={name}
                  title={where ? `${person.role === "thread_guest" ? "Guest in" : "In"} ${where.name}` : undefined}
                  leading={<SbAvatar round>{name.slice(0, 1).toUpperCase()}</SbAvatar>}
                  trailing={where ? <span className="text-caption text-[var(--eh-text-faint)]">{where.name}</span> : undefined}
                  onClick={() => where && open(where.id)}
                />
              );
            })}
          </div>
        )}
      </section>

      {/* Agents: only visible when the optional Bots & Teammates extension is enabled. */}
      {agentsEnabled && (
        <section data-testid="sidebar-agents-section" className="flex flex-col">
          <SbSection
            id="agents"
            title="Agents"
            open={agentsOpen}
            onToggle={toggleAgents}
            testId="sidebar-agents-heading"
            actions={
              <>
                <Tooltip content="Add an Agent">
                  <button
                    type="button"
                    aria-label="Add an Agent"
                    className={HEAD_BUTTON}
                    onClick={() => store.getState().navigate({ kind: "settings", pane: "agents" })}
                  >
                    <Icon name="plus" className="h-3.5 w-3.5" />
                  </button>
                </Tooltip>
                <Tooltip content="Manage Agents">
                  <button
                    type="button"
                    aria-label="Manage Agents"
                    className={HEAD_BUTTON}
                    onClick={() => store.getState().navigate({ kind: "settings", pane: "agents" })}
                  >
                    <Icon name="more-horizontal" className="h-3.5 w-3.5" />
                  </button>
                </Tooltip>
              </>
            }
          />
          {agentsOpen && (
            <div id="section-agents" className="flex flex-col">
              {agents.map((agent) => {
                const isMainAgent = agent.id === "main";
                const room = agent.room != null ? roomsById.get(agent.room) : undefined;
                // An Agent known only from a roster has no direct Channel of its own: it borrows no state from the one it is in.
                const direct = isMainAgent || state?.agents?.some((a) => a.id === agent.id) === true;
                const homeBusy = isMainAgent ? assistantBusy : direct && Boolean(room?.busy);
                // A turn it takes in a Channel other than its own direct one (on its own lane, or as a Channel's own Agent).
                const elsewhere = (workingAgents.get(agent.id) ?? []).filter((id) => id !== agent.room);
                const busy = homeBusy || elsewhere.length > 0;
                const elsewhereName = elsewhere.length > 0 ? roomsById.get(elsewhere[0]!)?.name : undefined;
                const unread = isMainAgent ? Boolean(mainRoom?.unread) : direct && (room?.unread ?? 0) > 0;
                // The Lead's row carries everything that waits for your yes; another Agent's, what it asked and its own Channel.
                const waiting = isMainAgent ? needsCount : (approvalsByAgent.get(agent.id) ?? 0) + (direct ? (room?.needs ?? 0) : 0);
                const doing = homeBusy
                  ? ((isMainAgent ? assistantDoing : room?.doing) ?? "Working…")
                  : elsewhereName
                    ? `Working in #${elsewhereName}`
                    : undefined;
                return (
                  <SbRow
                    key={agent.id}
                    data-testid={isMainAgent ? "sidebar-nav-home" : `sidebar-agent-${agent.id}`}
                    data-working={busy ? "true" : undefined}
                    label={agent.name}
                    title={doing}
                    leading={<CastTile role={castRoleFor(agent)} size={20} radius={6} />}
                    trailing={
                      isMainAgent ? (
                        <span className="text-micro text-[var(--eh-text-faint)]">yours</span>
                      ) : busy ? (
                        <span className="text-caption text-[var(--eh-text-faint)]">working</span>
                      ) : unread ? (
                        <span aria-label="Unread" className="h-1.5 w-1.5 rounded-full bg-[var(--eh-text)]" />
                      ) : agent.enabled ? undefined : (
                        <span className="text-caption text-[var(--eh-text-faint)]">off</span>
                      )
                    }
                    selected={direct && agent.room != null && isOpen(agent.room)}
                    waiting={waiting}
                    onReviewWaiting={reviewWaiting}
                    onClick={() => {
                      if (agent.room != null) {
                        open(agent.room);
                        return;
                      }
                      agentsRuntime
                        ?.openOrCreateAgentDm({ id: agent.id, name: agent.name, dmRoomId: null, room: null })
                        .catch(() => undefined);
                    }}
                  />
                );
              })}
            </div>
          )}
        </section>
      )}

      {/* Channels: + and ⋯ (sort, show, filter, browse). */}
      <section data-testid="sidebar-channels-section" className="flex flex-col">
        <SbSection
          id="channels"
          title="Channels"
          open={channelsOpen}
          onToggle={toggleChannels}
          testId="sidebar-channels-heading"
          actions={
            <>
              <Tooltip content="Create a channel">
                <button
                  type="button"
                  aria-label="Create a channel"
                  data-testid="sidebar-channel-create"
                  className={HEAD_BUTTON}
                  onClick={() => setCreating(true)}
                >
                  <Icon name="plus" className="h-3.5 w-3.5" />
                </button>
              </Tooltip>
              <DropdownMenu
                align="end"
                aria-label="Channel options"
                items={[
                  {
                    id: "filter",
                    label: filtering ? "Stop filtering" : "Filter channels",
                    icon: <Icon name="list-search" className="h-3.5 w-3.5" />,
                    onSelect: () => {
                      if (filtering) closeFilter();
                      else {
                        setFiltering(true);
                        if (!channelsOpen) toggleChannels();
                        requestAnimationFrame(() => filterRef.current?.focus());
                      }
                    },
                  },
                  { kind: "separator", id: "sep-0" },
                  { kind: "label", id: "sort-label", label: "Sort" },
                  {
                    id: "sort-az",
                    label: "A → Z",
                    icon: sort === "az" ? <Icon name="check" className="h-3.5 w-3.5" /> : undefined,
                    onSelect: () => setSort("az"),
                  },
                  {
                    id: "sort-recent",
                    label: "Recent activity",
                    icon: sort === "recent" ? <Icon name="check" className="h-3.5 w-3.5" /> : undefined,
                    onSelect: () => setSort("recent"),
                  },
                  { kind: "separator", id: "sep-1" },
                  { kind: "label", id: "show-label", label: "Show" },
                  {
                    id: "show-all",
                    label: "All",
                    icon: show === "all" ? <Icon name="check" className="h-3.5 w-3.5" /> : undefined,
                    onSelect: () => setShow("all"),
                  },
                  {
                    id: "show-unread",
                    label: "Unread only",
                    icon: show === "unread" ? <Icon name="check" className="h-3.5 w-3.5" /> : undefined,
                    onSelect: () => setShow("unread"),
                  },
                  { kind: "separator", id: "sep-2" },
                  {
                    id: "browse",
                    label: "Browse channels",
                    icon: <Icon name="search" className="h-3.5 w-3.5" />,
                    onSelect: () => store.getState().setSpotlightOpen(true),
                  },
                ]}
                trigger={({ toggle, ...aria }) => (
                  <button
                    type="button"
                    aria-label="Channel options"
                    data-testid="sidebar-channel-menu"
                    className={HEAD_BUTTON}
                    onClick={toggle}
                    {...aria}
                  >
                    <Icon name="more-horizontal" className="h-3.5 w-3.5" />
                  </button>
                )}
              />
            </>
          }
        />
        {channelsOpen && (
          <div id="section-channels" className="flex flex-col">
            {filtering && (
              <div className="mb-1 px-0.5">
                <Input
                  ref={filterRef}
                  value={query}
                  onChange={(e) => setQuery(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === "Escape") {
                      e.preventDefault();
                      closeFilter();
                    }
                  }}
                  placeholder="Filter channels…"
                  aria-label="Filter channels by name"
                  leading={<Icon name="search" className="h-3 w-3" />}
                  onClear={closeFilter}
                  inputSize="sm"
                  className="text-caption"
                />
              </div>
            )}
            {rows.map((room) => (
              <ScopeRow
                key={room.id}
                room={room}
                testId={`sidebar-room-${room.id}`}
                selected={isOpen(room.id)}
                onOpen={() => open(room.id)}
                onReviewWaiting={reviewWaiting}
                menu={menuFor(room)}
              />
            ))}
            {rows.length === 0 && (
              <p className="px-2.5 py-1 text-caption text-[var(--eh-text-faint)]">
                {query ? "No channel matches." : show === "unread" ? "Nothing unread." : "No channels yet."}
              </p>
            )}
            {filtering && (
              <SbRow
                data-testid="sidebar-browse-channels"
                label="Browse channels"
                leading={<Icon name="search" className={ROW_ICON} />}
                onClick={() => store.getState().setSpotlightOpen(true)}
              />
            )}
          </div>
        )}
      </section>

      <CreateChannelDialog open={creating} onOpenChange={setCreating} spaceId={spaceId} spaceName={spaceName} />
      <AddExternalPeopleDialog open={addingPeople} onOpenChange={setAddingPeople} />
      <RoomNotificationModal
        roomId={iconRoomId}
        open={iconRoomId !== null}
        onOpenChange={(next) => {
          if (!next) setIconRoomId(null);
        }}
      />
      <DeleteChannelDialog
        open={deleteTarget !== null}
        onOpenChange={(next) => {
          if (!next) setDeleteTarget(null);
        }}
        room={deleteTarget}
      />
    </div>
  );
}
