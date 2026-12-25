import type {
  AgentMode,
  AgentPrincipalKind,
  AgentRow,
  ChannelVisibility,
  ExternalConnection,
  OpenSecondState,
  RoomRow,
  ScopeAgent,
  ScopeView,
} from "@/api/types.ts";
import { maskCodeSpans } from "@/features/chat/mentionTags.ts";
import { MAIN_AGENT_ID } from "./sidebarRooms.ts";

/**
 * Channels as the sidebar and the composer see them (ADR 0045 §6). A server a phase behind sends no Scope fields: its
 * rooms read as private Channels whose only Agent is the person's assistant, and nothing is starred.
 */

export type ChannelSort = "az" | "recent";
export type ChannelShow = "all" | "unread";

/** `#` or `🔒`: private unless the server says public. */
export const channelVisibility = (room: Pick<RoomRow, "visibility">): ChannelVisibility =>
  room.visibility === "public" ? "public" : "private";

export const channelIcon = (room: Pick<RoomRow, "visibility">) => (channelVisibility(room) === "public" ? "hash" : "lock");

/** A bounded Scope: a Thread or a Task (not a Channel row). */
export const isBoundedScope = (room: Pick<RoomRow, "kind" | "task">): boolean => room.kind === "bounded" || room.task != null;

/** A direct 1:1 Agent DM room (excluded from `# Channels`). */
export const isDirectScope = (room: Pick<RoomRow, "kind">): boolean => room.kind === "direct";

/** A Channel's name as typed into `+`: lowercase, words joined with `-`, nothing else. */
export function toChannelName(typed: string): string {
  return typed
    .toLowerCase()
    .replace(/[\s_]+/g, "-")
    .replace(/[^\p{L}\p{N}-]/gu, "")
    .replace(/-{2,}/g, "-")
    .replace(/^-+/, "")
    .slice(0, 80);
}

/** A–Z (the default; public and private mixed) or most recent activity first. */
export function sortChannels(rooms: readonly RoomRow[], sort: ChannelSort): RoomRow[] {
  const out = [...rooms];
  if (sort === "recent") {
    out.sort((a, b) => (b.lastAt ?? "").localeCompare(a.lastAt ?? "") || a.name.localeCompare(b.name));
  } else {
    out.sort((a, b) => a.name.localeCompare(b.name, undefined, { sensitivity: "base" }));
  }
  return out;
}

/** The rows the filter and Show leave: names containing what was typed; with `unread`, only unread ones (and the open one). */
export function filterChannels(rooms: readonly RoomRow[], query: string, show: ChannelShow, openRoom?: number | null): RoomRow[] {
  const q = query.trim().toLowerCase().replace(/^#/, "");
  return rooms.filter((r) => {
    if (isDirectScope(r)) return false;
    if (q && !r.name.toLowerCase().includes(q)) return false;
    if (show === "unread" && r.unread <= 0 && r.id !== openRoom) return false;
    return true;
  });
}

/** The starred Scopes in the order starred: the state's list, else (older lists) every room marked starred. */
export function starredRooms(state: Pick<OpenSecondState, "starred" | "rooms"> | null | undefined): RoomRow[] {
  const rooms = state?.rooms ?? [];
  const byId = new Map(rooms.map((r) => [r.id, r]));
  if (Array.isArray(state?.starred)) {
    return state.starred.map((id) => byId.get(id)).filter((r): r is RoomRow => Boolean(r));
  }
  return rooms.filter((r) => r.starred === true);
}

export const isStarred = (state: Pick<OpenSecondState, "starred" | "rooms"> | null | undefined, roomId: number): boolean =>
  starredRooms(state).some((r) => r.id === roomId);

/** Every standing external connection: the state's list, else the ones listed on each room. */
export function externalConnections(
  state: Pick<OpenSecondState, "externalConnections" | "rooms"> | null | undefined,
): ExternalConnection[] {
  if (Array.isArray(state?.externalConnections)) return state.externalConnections;
  return (state?.rooms ?? []).flatMap((r) => r.externalConnections ?? []);
}

/** An Agent of the Space, as the Agents section and the roster list it. */
export interface SpaceAgent {
  id: string;
  name: string;
  /** Its direct Channel (Main for the person's assistant; null for headless agents). */
  room: number | null;
  enabled: boolean;
  homeSpace?: number;
  principalKind?: AgentPrincipalKind;
}

/** What the apps call the person's assistant: the name the person gave it, else "Your assistant". */
export function assistantName(state: Pick<OpenSecondState, "emberName"> | null | undefined): string {
  const named = state?.emberName;
  const name = named?.name?.trim();
  return named?.custom && name ? name : "Your assistant";
}

/** The Space's Agents: the person's assistant first, then every configured Agent. */
export function spaceAgents(state: Pick<OpenSecondState, "agents" | "emberName"> | null | undefined, mainRoom = 1): SpaceAgent[] {
  const others = (state?.agents ?? [])
    .filter((a: AgentRow) => a.id !== MAIN_AGENT_ID)
    .map((a) => ({
      id: a.id,
      name: a.name,
      room: a.dmRoomId ?? a.room ?? null,
      enabled: a.enabled,
      homeSpace: a.homeSpace ?? 1,
      principalKind: a.principalKind ?? "internal_specialist",
    }));
  return [
    { id: MAIN_AGENT_ID, name: assistantName(state), room: mainRoom, enabled: true, homeSpace: 1, principalKind: "internal_specialist" },
    ...others,
  ];
}

export interface RosterEligibility {
  members: SpaceAgent[];
  guests: SpaceAgent[];
  blocked: Array<{ agent: SpaceAgent; reason: string }>;
}

/** Classifies non-roster Agents by Space ownership, principal kind, and ongoing vs bounded Scope isolation. */
export function eligibleRosterAgents(
  agents: readonly SpaceAgent[],
  room: Pick<RoomRow, "space" | "kind" | "task"> | undefined,
  roster: readonly ScopeAgent[],
): RosterEligibility {
  const roomSpace = room?.space ?? 1;
  const bounded = room ? isBoundedScope(room) : false;
  const members: SpaceAgent[] = [];
  const guests: SpaceAgent[] = [];
  const blocked: Array<{ agent: SpaceAgent; reason: string }> = [];

  for (const agent of agents) {
    if (roster.some((r) => r.agent === agent.id)) continue;
    const homeSpace = agent.homeSpace ?? 1;
    const isExternal = agent.principalKind === "external_principal";
    const sameSpace = homeSpace === roomSpace;
    if (sameSpace && !(roomSpace === 1 && isExternal)) {
      members.push(agent);
    } else if (bounded) {
      guests.push(agent);
    } else {
      blocked.push({
        agent,
        reason:
          isExternal && roomSpace === 1
            ? "External principal barred from Personal Space"
            : "Belongs to another Space — invite as guest in a Thread",
      });
    }
  }
  return { members, guests, blocked };
}

/**
 * The Personal sidebar's Agents: the person's assistant, then every Agent on one of the Space's own Channels' rosters. An
 * external agent with a Space of its own on the rail is listed there, not here.
 */
export function sidebarAgents(
  state: Pick<OpenSecondState, "agents" | "emberName"> | null | undefined,
  channels: readonly RoomRow[],
  mainRoom = 1,
): SpaceAgent[] {
  const known = new Map((state?.agents ?? []).map((a) => [a.id, a]));
  const out: SpaceAgent[] = [{ id: MAIN_AGENT_ID, name: assistantName(state), room: mainRoom, enabled: true }];
  for (const room of channels) {
    for (const entry of room.agents ?? []) {
      if (entry.agent === MAIN_AGENT_ID || out.some((a) => a.id === entry.agent)) continue;
      const agent = known.get(entry.agent);
      out.push({
        id: entry.agent,
        name: entry.name?.trim() || agent?.name || entry.agent,
        room: agent ? (agent.dmRoomId ?? agent.room ?? null) : room.id,
        enabled: agent?.enabled ?? true,
      });
    }
  }
  return out;
}

/** A room's roster; a room the server sent without one has the person's assistant, active. */
export function roomRoster(room: Pick<RoomRow, "agents"> | null | undefined): ScopeAgent[] {
  if (Array.isArray(room?.agents)) return room.agents;
  return [{ agent: MAIN_AGENT_ID, mode: "active", lanePolicy: "per_channel", role: "member" }];
}

export const AGENT_MODE_LABEL: Record<AgentMode, string> = { active: "Active", listen: "Smart", mention: "Mention only" };

/** Narrows an open-set server mode string to a known {@link AgentMode}. */
export function normalizeAgentMode(mode: string): AgentMode {
  return mode === "active" || mode === "listen" || mode === "mention" ? mode : "mention";
}

/** What each mode does, in one line. */
export const AGENT_MODE_LINE: Record<AgentMode, string> = {
  active: "Answers every message",
  listen: "Answers when relevant",
  mention: "Answers only when @mentioned",
};

/** A roster Agent's name: the roster's own, else the Space's. */
export function rosterName(entry: ScopeAgent, agents: readonly SpaceAgent[]): string {
  return entry.name?.trim() || agents.find((a) => a.id === entry.agent)?.name || entry.agent;
}

/** The state with a Scope's answer folded in: its room's fields and the starred list. */
export function applyScopeView(state: OpenSecondState, view: ScopeView): OpenSecondState {
  const rooms = state.rooms ?? [];
  const known = rooms.some((r) => r.id === view.room);
  const patch: Partial<RoomRow> = {
    name: view.name,
    space: view.space,
    visibility: view.visibility,
    kind: view.kind,
    starred: view.starred,
    agents: view.agents,
    externalConnections: view.externalConnections,
    ...(view.parent != null ? { parent: view.parent } : {}),
    ...(view.task != null ? { task: view.task } : {}),
  };
  const nextRooms = known
    ? rooms.map((r) => (r.id === view.room ? { ...r, ...patch } : r))
    : [...rooms, { id: view.room, unread: 0, needs: 0, busy: false, active: true, ...patch, name: view.name }];
  const starredNow = starredRooms(state).map((r) => r.id);
  const starred = view.starred
    ? starredNow.includes(view.room)
      ? starredNow
      : [...starredNow, view.room]
    : starredNow.filter((id) => id !== view.room);
  const others = externalConnections(state).filter((c) => c.room !== view.room);
  return { ...state, rooms: nextRooms, starred, externalConnections: [...others, ...view.externalConnections] };
}

/** A room as a Scope view, for the preview and for a server a phase behind (its changes stay local). */
export function scopeViewOf(room: RoomRow, state: Pick<OpenSecondState, "starred" | "rooms"> | null | undefined): ScopeView {
  return {
    room: room.id,
    name: room.name,
    space: room.space ?? 1,
    visibility: channelVisibility(room),
    kind: room.kind ?? (room.task != null ? "bounded" : "ongoing"),
    task: room.task ?? null,
    parent: room.parent ?? null,
    starred: isStarred(state, room.id),
    agents: roomRoster(room),
    externalConnections: room.externalConnections ?? [],
  };
}

/** The `@` being typed at the caret: where it starts and what follows it so far (supports multi-word names when candidates are given). */
export function activeMention(text: string, caret: number, candidateNames?: readonly string[]): { start: number; query: string } | null {
  const upto = text.slice(0, caret);
  const at = upto.lastIndexOf("@");
  if (at < 0) return null;
  const before = at > 0 ? upto[at - 1]! : "";
  if (before && !/\s|[([{"'“\u2068]/.test(before)) return null;
  const query = upto
    .slice(at + 1)
    .replace(/[\u2068\u2069]/g, "")
    .replace(/\u00A0/g, " ");
  if (query.length > 40 || /[\n@]/.test(query) || /\s{2}/.test(query) || /^\s/.test(query)) return null;
  if (/\s/.test(query) && candidateNames) {
    const lower = query.toLowerCase();
    if (!candidateNames.some((n) => n.toLowerCase().startsWith(lower))) return null;
  }
  return { start: at, query };
}

/** One choice in the `@` typeahead. */
export interface MentionCandidate {
  key: string;
  label: string;
  detail: string;
  kind: "agent" | "person" | "invite";
  /** Not in this Scope yet: choosing it asks to add it. */
  outside?: boolean;
  agentId?: string;
}

/** The typeahead's choices: first who is in the Scope (its Agents and people), then the Space's other Agents, then Invite. */
export function mentionCandidates(options: {
  query: string;
  roster: readonly ScopeAgent[];
  agents: readonly SpaceAgent[];
  people: readonly ExternalConnection[];
  channelLabel: string;
  bounded: boolean;
}): MentionCandidate[] {
  const q = options.query.trim().toLowerCase();
  const matches = (label: string) => !q || (/\s/.test(q) ? label.toLowerCase().startsWith(q) : label.toLowerCase().includes(q));
  const inRoster = new Set(options.roster.map((r) => r.agent));
  const out: MentionCandidate[] = [];
  for (const entry of options.roster) {
    const label = rosterName(entry, options.agents);
    if (matches(label)) {
      out.push({
        key: `a-${entry.agent}`,
        label,
        detail: AGENT_MODE_LABEL[normalizeAgentMode(entry.mode)] ?? "Agent",
        kind: "agent",
        agentId: entry.agent,
      });
    }
  }
  for (const person of options.people) {
    const label = person.name?.trim() || person.address;
    if (matches(label) || matches(person.address)) {
      out.push({
        key: `p-${person.id}`,
        label,
        detail: person.role === "thread_guest" ? "Guest in this thread" : "External",
        kind: "person",
      });
    }
  }
  for (const agent of options.agents) {
    if (inRoster.has(agent.id) || !matches(agent.name)) continue;
    out.push({
      key: `o-${agent.id}`,
      label: agent.name,
      detail: options.bounded ? "Invite as a guest" : `Add to ${options.channelLabel}`,
      kind: "agent",
      outside: true,
      agentId: agent.id,
    });
  }
  // Invite stays at the end while there is something to choose, or nothing typed yet; a finished mention closes the list.
  if (options.bounded && (out.length > 0 || !q)) {
    out.push({ key: "invite", label: "Invite someone outside…", detail: "Share this thread", kind: "invite" });
  }
  return out.slice(0, 12);
}

/** Every name `@` can turn into a chip in a Scope's messages. */
export function mentionNames(
  roster: readonly ScopeAgent[],
  agents: readonly SpaceAgent[],
  people: readonly ExternalConnection[],
): string[] {
  return [
    ...roster.map((r) => rosterName(r, agents)),
    ...agents.map((a) => a.name),
    ...people.map((p) => p.name?.trim() || p.address),
  ].filter(Boolean);
}

/** The `replying to @<person>` line: an answer to a message of the person's that `@mention`ed an Agent. */
export function replyingToLine(
  previousMineText: string | null | undefined,
  agentNames: readonly string[],
  personName: string,
): string | null {
  if (!previousMineText) return null;
  const normalized = maskCodeSpans(previousMineText)
    .replace(/[\u2068\u2069]/g, "")
    .replace(/\u00A0/g, " ");
  const mentioned = agentNames.some((n) => {
    const words = n
      .trim()
      .split(/[\s\u00A0-]+/)
      .filter(Boolean)
      .map((w) => w.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"));
    if (words.length === 0) return false;
    return new RegExp(`(^|[^\\p{L}\\p{N}_.])@${words.join("[ \\u00A0-]+")}(?![\\p{L}\\p{N}_-])`, "iu").test(normalized);
  });
  return mentioned ? `replying to @${personName}` : null;
}

/** Whether a room is a deletable channel (never Main, a configured agent's primary room, or a bounded task thread). */
export function canDeleteChannel(
  room: Pick<RoomRow, "id" | "kind" | "task"> | null | undefined,
  options: { mainId?: number; agents?: readonly Pick<AgentRow, "id" | "room" | "dmRoomId">[] | null } = {},
): boolean {
  if (!room) return false;
  const mainId = options.mainId ?? 1;
  if (room.id === 1 || room.id === mainId) return false;
  if (isBoundedScope(room) || isDirectScope(room)) return false;
  if ((options.agents ?? []).some((a) => (a.dmRoomId ?? a.room) === room.id)) return false;
  return true;
}
