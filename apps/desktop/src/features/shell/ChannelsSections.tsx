import { useMemo, useRef, useState, type ReactNode } from "react";
import type { RoomRow } from "@/api/types.ts";
import {
  ContextMenu,
  DropdownMenu,
  Icon,
  Input,
  LivingEmberMark,
  Tooltip,
  cn,
  type IconName,
  type MenuEntry,
} from "@/design-system/index.ts";
import { RoomNotificationModal } from "@/features/notifications/RoomNotificationModal.tsx";
import { effectiveNotificationMode } from "@/state/roomNotifications.ts";
import { fireAndForget } from "@/features/phase3Data.ts";
import { AgentEmblem } from "@/features/chat/agent/AgentEmblem.tsx";
import { useWorkingAgents } from "@/features/chat/agent/useLiveAgents.ts";
import { useWorkspace, useWorkspaceStoreApi } from "@/state/WorkspaceContext.tsx";
import { AddExternalPeopleDialog, CreateChannelDialog } from "./ChannelDialogs.tsx";
import {
  channelIcon,
  externalConnections,
  filterChannels,
  isBoundedScope,
  sortChannels,
  sidebarAgents,
  starredRooms,
  type ChannelShow,
  type ChannelSort,
  type SpaceAgent,
} from "./channels.ts";
import { Count, NavRow, readGroupOpen, writeGroupOpen } from "./sidebarParts.tsx";
import { isPaused } from "./sidebarRooms.ts";
import { useScopeActions } from "./useScopeActions.ts";

const ROW_ICON = "h-4 w-4 shrink-0";
const HEAD_BUTTON =
  "inline-flex h-6 w-6 items-center justify-center rounded-[var(--eh-radius-sm)] text-[var(--eh-text-tertiary)] transition-colors hover:bg-[var(--eh-control-fill)] hover:text-[var(--eh-text)] focus-visible:outline-2 focus-visible:outline-[var(--eh-focus-ring)]";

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

/** A section heading: `▾` folds it (kept per Space), and on hover the row lifts and shows its icon buttons on the right. */
function SectionHeading({
  id,
  title,
  icon,
  open,
  onToggle,
  actions,
  testId,
}: {
  id: string;
  title: string;
  icon?: IconName;
  open: boolean;
  onToggle: () => void;
  actions?: ReactNode;
  testId?: string;
}) {
  return (
    <div
      data-testid={testId}
      className="group/head flex h-[30px] items-center gap-1 rounded-[var(--eh-radius-row)] pr-1 pl-2.5 transition-colors hover:bg-[var(--eh-nav-hover)] focus-within:bg-[var(--eh-nav-hover)]"
    >
      <button
        type="button"
        aria-expanded={open}
        aria-controls={`section-${id}`}
        onClick={onToggle}
        className="flex min-w-0 flex-1 items-center gap-1.5 rounded-[var(--eh-radius-sm)] text-left text-list text-[var(--eh-text-secondary)] focus-visible:outline-2 focus-visible:outline-[var(--eh-focus-ring)]"
      >
        {icon ? (
          <Icon name={icon} className={cn(ROW_ICON, "text-[var(--eh-text-muted)]")} aria-hidden="true" />
        ) : (
          <Icon
            name="chevron-down"

            className={cn("h-3 w-4 shrink-0 text-[var(--eh-text-muted)] transition-transform duration-150", !open && "-rotate-90")}
            aria-hidden="true"
          />
        )}
        <span className="truncate font-medium">{title}</span>
      </button>
      {actions && (
        <div className="flex shrink-0 items-center gap-0.5 opacity-0 transition-opacity group-hover/head:opacity-100 group-focus-within/head:opacity-100">
          {actions}
        </div>
      )}
    </div>
  );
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
  menu,
}: {
  room: RoomRow;
  selected: boolean;
  testId: string;
  onOpen: () => void;
  menu: readonly MenuEntry[];
}) {
  const prefs = useWorkspace((s) => s.roomNotificationsByRoom[room.id] ?? room.notifications ?? null);
  const muted = effectiveNotificationMode(prefs) === "muted";
  const unread = room.unread > 0 && !muted;
  const icon: IconName = isBoundedScope(room) ? (room.task != null ? "check-square" : "message") : channelIcon(room);
  return (
    <ContextMenu aria-label={`${room.name} actions`} items={menu}>
      <NavRow
        data-testid={testId}
        data-unread={unread ? "true" : undefined}
        data-visibility={isBoundedScope(room) ? "thread" : channelIcon(room) === "hash" ? "public" : "private"}
        title={
          <span className={cn(unread ? "font-semibold text-[var(--eh-text)]" : selected ? undefined : "text-[var(--eh-text-muted)]")}>
            {room.name}
          </span>
        }
        subtitle={isPaused(room) ? "Paused" : undefined}
        selected={selected}
        leading={
          <Icon
            name={icon}
            aria-label={icon === "hash" ? "Public channel" : icon === "lock" ? "Private channel" : undefined}
            className={cn(ROW_ICON, unread || selected ? "text-[var(--eh-text)]" : "text-[var(--eh-text-muted)]")}
          />
        }
        trailing={
          room.busy || muted || room.needs > 0 ? (
            <span className="flex items-center gap-1.5">
              {room.busy && <LivingEmberMark size={12} state="working" />}
              {muted && <Icon name="bell-off" className="h-3 w-3 shrink-0 text-[var(--eh-text-faint)]" aria-label="Muted" />}
              <Count value={room.needs} waiting />
            </span>
          ) : undefined
        }
        onClick={onOpen}
      />
    </ContextMenu>
  );
}

/** An Agent's emblem with a presence dot: a breathing ring and a full dot while it takes a turn anywhere, a faint dot when idle, a hollow one when off. */
function AgentAvatar({ agent, busy }: { agent: SpaceAgent; busy: boolean }) {
  return (
    <span className="relative inline-flex h-4 w-4 shrink-0 items-center justify-center">
      <AgentEmblem id={agent.id} name={agent.name} size={16} active={busy} />
      {agent.id !== "main" && (
        <span
          aria-hidden="true"
          data-slot="presence"
          className={cn(
            "absolute -right-0.5 -bottom-0.5 h-1.5 w-1.5 rounded-full ring-2 ring-[var(--eh-sidebar-bg,var(--eh-bg))]",
            !agent.enabled
              ? "border border-[var(--eh-text-faint)] bg-transparent"
              : busy
                ? "bg-[var(--eh-text)]"
                : "bg-[var(--eh-text-faint)]",
          )}
        />
      )}
    </span>
  );
}

export interface ChannelsSectionsProps {
  /** The Personal Space's own Channels (no Main, no Threads, no external agents' rooms). */
  channels: readonly RoomRow[];
  mainRoom: RoomRow | undefined;
  isOpen: (roomId: number) => boolean;
  assistantBusy: boolean;
  assistantDoing?: string | null;
}

/**
 * The Space's Slack-style sections (ADR 0045 §6): Starred, External connections with `+ Add external people`, Channels with
 * `+`, filter and `⋮`, and the Agents.
 */
export function ChannelsSections({ channels, mainRoom, isOpen, assistantBusy, assistantDoing }: ChannelsSectionsProps) {
  const store = useWorkspaceStoreApi();
  const state = useWorkspace((s) => s.state);
  const activeRoom = useWorkspace((s) => s.activeRoom);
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

  const setSort = (v: ChannelSort) => {
    writePref("sort", v);
    setSortState(v);
  };
  const setShow = (v: ChannelShow) => {
    writePref("show", v);
    setShowState(v);
  };

  const starred = useMemo(() => starredRooms(state), [state]);
  const people = useMemo(() => externalConnections(state), [state]);
  const agents = useMemo(() => sidebarAgents(state, channels, mainRoomId), [state, channels, mainRoomId]);
  const workingAgents = useWorkingAgents();
  const rows = useMemo(
    () => filterChannels(sortChannels(channels, sort), query, show, activeRoom),
    [activeRoom, channels, query, show, sort],
  );
  const roomsById = useMemo(() => new Map((state?.rooms ?? []).map((r) => [r.id, r])), [state?.rooms]);

  const open = (roomId: number) => store.getState().selectRoom(roomId);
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
    ];
  };

  const closeFilter = () => {
    setQuery("");
    setFiltering(false);
  };

  return (
    <div className="flex flex-col gap-2.5">
      {/* Starred: one muted row while nothing is starred. */}
      <section data-testid="sidebar-starred-section" className="flex flex-col gap-px">
        <div className="flex h-[30px] items-center gap-1.5 px-2.5 text-list text-[var(--eh-text-muted)]">
          <Icon name="star" className={cn(ROW_ICON, "text-[var(--eh-text-muted)]")} aria-hidden="true" />
          <span className={cn("font-medium", starred.length > 0 && "text-[var(--eh-text-secondary)]")}>Starred</span>
        </div>
        {starred.map((room) => (
          <ScopeRow
            key={`star-${room.id}`}
            room={room}
            testId={`sidebar-starred-${room.id}`}
            selected={isOpen(room.id)}
            onOpen={() => open(room.id)}
            menu={menuFor(room)}
          />
        ))}
      </section>

      {/* External connections: the people from outside the Space and where they are. */}
      <section data-testid="sidebar-external-section" className="flex flex-col gap-px">
        <SectionHeading
          id="external"
          title="External connections"
          icon="building"
          open={externalOpen}
          onToggle={toggleExternal}
          testId="sidebar-external-heading"
        />
        {externalOpen && (
          <div id="section-external" className="flex flex-col gap-px">
            {people.map((person) => {
              const where = roomsById.get(person.room);
              return (
                <NavRow
                  key={`ext-${person.id}`}
                  data-testid={`sidebar-external-${person.id}`}
                  className="pl-6"
                  title={<span className="text-[var(--eh-text-secondary)]">{person.name?.trim() || person.address}</span>}
                  subtitle={where ? `${person.role === "thread_guest" ? "Guest in" : "In"} ${where.name}` : undefined}
                  leading={<Icon name="user" className={cn("h-3.5 w-3.5", "text-[var(--eh-text-muted)]")} />}
                  selected={false}
                  onClick={() => where && open(where.id)}
                />
              );
            })}
            <NavRow
              data-testid="sidebar-add-external"
              className="pl-6"
              title={<span className="text-[var(--eh-text-muted)]">Add external people</span>}
              leading={<Icon name="plus" className="h-3.5 w-3.5 text-[var(--eh-text-muted)]" />}
              onClick={() => setAddingPeople(true)}
            />
          </div>
        )}
      </section>

      {/* Channels: `▾`, then `+`, filter and `⋮` on hover. */}
      <section data-testid="sidebar-channels-section" className="flex flex-col gap-px">
        <SectionHeading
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
              <Tooltip content="Filter channels">
                <button
                  type="button"
                  aria-label="Filter channels"
                  aria-pressed={filtering}
                  data-testid="sidebar-channel-filter"
                  className={cn(HEAD_BUTTON, filtering && "text-[var(--eh-text)]")}
                  onClick={() => {
                    if (filtering) closeFilter();
                    else {
                      setFiltering(true);
                      if (!channelsOpen) toggleChannels();
                      requestAnimationFrame(() => filterRef.current?.focus());
                    }
                  }}
                >
                  <Icon name="list-search" className="h-3.5 w-3.5" />
                </button>
              </Tooltip>
              <DropdownMenu
                align="end"
                aria-label="Channel options"
                items={[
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
                  {
                    id: "manage-agents",
                    label: "Manage Agents",
                    icon: <Icon name="bot" className="h-3.5 w-3.5" />,
                    onSelect: () => store.getState().navigate({ kind: "settings", pane: "agents" }),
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
                    <Icon name="more-vertical" className="h-3.5 w-3.5" />
                  </button>
                )}
              />
            </>
          }
        />
        {channelsOpen && (
          <div id="section-channels" className="flex flex-col gap-px">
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
                menu={menuFor(room)}
              />
            ))}
            {rows.length === 0 && (
              <p className="px-2.5 py-1 text-caption text-[var(--eh-text-faint)]">
                {query ? "No channel matches." : show === "unread" ? "Nothing unread." : "No channels yet."}
              </p>
            )}
            {filtering && (
              <NavRow
                data-testid="sidebar-browse-channels"
                title={<span className="text-[var(--eh-text-muted)]">Browse channels</span>}
                leading={<Icon name="search" className="h-3.5 w-3.5 text-[var(--eh-text-muted)]" />}
                onClick={() => store.getState().setSpotlightOpen(true)}
              />
            )}
          </div>
        )}
      </section>

      {/* Agents: the person's assistant (its direct Channel is Main), then every configured Agent. */}
      <section data-testid="sidebar-agents-section" className="flex flex-col gap-px">
        <SectionHeading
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
                  <Icon name="more-vertical" className="h-3.5 w-3.5" />
                </button>
              </Tooltip>
            </>
          }
        />
        {agentsOpen && (
          <div id="section-agents" className="flex flex-col gap-px">
            {agents.map((agent) => {
              const isMainAgent = agent.id === "main";
              const room = roomsById.get(agent.room);
              // An Agent known only from a roster has no direct Channel of its own: it borrows no state from the one it is in.
              const direct = isMainAgent || state?.agents?.some((a) => a.id === agent.id) === true;
              const homeBusy = isMainAgent ? assistantBusy : direct && Boolean(room?.busy);
              // A turn it takes in a Channel other than its own direct one (on its own lane, or as a Channel's own Agent).
              const elsewhere = (workingAgents.get(agent.id) ?? []).filter((id) => id !== agent.room);
              const busy = homeBusy || elsewhere.length > 0;
              const elsewhereName = elsewhere.length > 0 ? roomsById.get(elsewhere[0]!)?.name : undefined;
              const unread = isMainAgent ? Boolean(mainRoom?.unread) : direct && (room?.unread ?? 0) > 0;
              const subtitle = homeBusy
                ? ((isMainAgent ? assistantDoing : room?.doing) ?? "Working…")
                : elsewhereName
                  ? `Working in #${elsewhereName}`
                  : busy
                    ? "Working…"
                    : undefined;
              return (
                <NavRow
                  key={agent.id}
                  data-testid={isMainAgent ? "sidebar-nav-home" : `sidebar-agent-${agent.id}`}
                  data-working={busy ? "true" : undefined}
                  title={<span className={cn(unread ? "font-semibold text-[var(--eh-text)]" : undefined)}>{agent.name}</span>}
                  subtitle={subtitle}
                  leading={<AgentAvatar agent={agent} busy={busy} />}
                  selected={direct && isOpen(agent.room)}
                  onClick={() => open(agent.room)}
                />
              );
            })}
          </div>
        )}
      </section>

      <CreateChannelDialog open={creating} onOpenChange={setCreating} />
      <AddExternalPeopleDialog open={addingPeople} onOpenChange={setAddingPeople} />
      <RoomNotificationModal
        roomId={iconRoomId}
        open={iconRoomId !== null}
        onOpenChange={(next) => {
          if (!next) setIconRoomId(null);
        }}
      />
    </div>
  );
}
