import {
  hasFeature,
  type AgentMode,
  type AgentRow,
  type ExternalConnection,
  type OpenSecondState,
  type RoomRow,
  type ScopeAgent,
  type ScopeVisibility,
} from "@/api";
import { customEmberName } from "@/features/ember/name";
import { isArchived, isMain, isPaused, isTaskThread } from "./rooms";

/** How the Channels section is sorted: by name (the default), or the newest activity first. */
export type ChannelSort = "name" | "recent";
/** Which Channels it shows: all of them, or only those with something unread. */
export type ChannelShow = "all" | "unread";

/** The name the owner's assistant goes by: the one you gave it, else "Your assistant". */
export function assistantName(state: Pick<OpenSecondState, "emberName"> | undefined): string {
  return customEmberName(state)?.trim() || "Your assistant";
}

/** A Channel's reach; an older server sends none, and every room there is private (its owner is its only person). */
export function visibilityOf(room: Pick<RoomRow, "visibility">): ScopeVisibility {
  return room.visibility === "public" ? "public" : "private";
}

/** A Thread or a Task: a bounded Scope, never a row of the Channels section. */
export function isBounded(room: RoomRow): boolean {
  return room.kind === "bounded" || isTaskThread(room);
}

/** A private 1:1 Agent DM room (excluded from `# Channels`). */
export function isDirect(room: Pick<RoomRow, "kind">): boolean {
  return room.kind === "direct";
}

/** Whether a row reads as unread: bold. A muted, paused or archived one never does. */
export function isUnread(room: RoomRow, muted = false): boolean {
  return room.unread > 0 && !muted && !isPaused(room) && !isArchived(room);
}

/**
 * The Channels section's rows: every ongoing room that isn't Main or an agent's own, archived ones left out; filtered by
 * name as you type, sorted A→Z (public and private mixed) or by the newest activity, and with only the unread ones when
 * asked. Paused ones come last, under their own fold (`paused`).
 */
export function channelRows(
  rooms: readonly RoomRow[],
  options: { sort?: ChannelSort; show?: ChannelShow; filter?: string; mainId?: number } = {},
): { channels: RoomRow[]; paused: RoomRow[] } {
  const q = (options.filter ?? "").trim().toLowerCase();
  const kept = rooms.filter(
    (r) =>
      !isBounded(r) &&
      !isDirect(r) &&
      !isArchived(r) &&
      r.id !== options.mainId &&
      (q === "" || r.name.toLowerCase().includes(q)) &&
      (options.show !== "unread" || r.unread > 0),
  );
  const byName = (a: RoomRow, b: RoomRow) => a.name.localeCompare(b.name, undefined, { sensitivity: "base" });
  const byRecent = (a: RoomRow, b: RoomRow) => (Date.parse(b.lastAt ?? "") || 0) - (Date.parse(a.lastAt ?? "") || 0) || byName(a, b);
  const order = [...kept].sort(options.sort === "recent" ? byRecent : byName);
  return {
    channels: order.filter((r) => r.active || isMain(r)),
    paused: order.filter((r) => !r.active && !isMain(r)),
  };
}

/** Starred, in the order you starred them (the state's `starred`), else each row's own `starred`; Threads and Tasks too. */
export function starredRows(rooms: readonly RoomRow[], starred: readonly number[] | null | undefined): RoomRow[] {
  const byId = new Map(rooms.map((r) => [r.id, r]));
  if (starred && starred.length > 0) return starred.map((id) => byId.get(id)).filter((r): r is RoomRow => r !== undefined);
  return rooms.filter((r) => r.starred === true);
}

/** One person from outside the Space, with every Scope they are in. */
export interface ExternalPerson {
  key: string;
  name: string;
  address: string;
  scopes: { connection: ExternalConnection; room: RoomRow | undefined }[];
}

/**
 * The External connections section: each person from outside (by address), with the Channels, Threads and Tasks they
 * were let into; from the state's list, else from the rooms' own. Sorted by name.
 */
export function externalPeople(connections: readonly ExternalConnection[] | null | undefined, rooms: readonly RoomRow[]): ExternalPerson[] {
  const all = connections ?? rooms.flatMap((r) => r.externalConnections ?? []);
  const byRoom = new Map(rooms.map((r) => [r.id, r]));
  const people = new Map<string, ExternalPerson>();
  for (const connection of all) {
    const key = connection.address.trim().toLowerCase();
    const person = people.get(key) ?? {
      key,
      name: connection.name?.trim() || connection.address,
      address: connection.address,
      scopes: [],
    };
    if (!person.scopes.some((s) => s.connection.id === connection.id)) {
      person.scopes.push({ connection, room: byRoom.get(connection.room) });
    }
    people.set(key, person);
  }
  return [...people.values()].sort((a, b) => a.name.localeCompare(b.name));
}

/** A new Channel's name as Slack writes one: lowercase, words joined with `-`, nothing else. */
export function channelSlug(typed: string): string {
  return typed
    .toLowerCase()
    .replace(/[^a-z0-9\s_-]+/g, "")
    .trim()
    .replace(/[\s_]+/g, "-")
    .replace(/-+/g, "-")
    .replace(/^-|-$/g, "")
    .slice(0, 80);
}

/** The words for an Agent's mode, as the roster shows them. */
export const MODE_LABEL: Record<AgentMode, string> = { active: "Active", listen: "Listen", mention: "Mention" };

/** What each mode does, in one line. */
export const MODE_LINE: Record<AgentMode, string> = {
  active: "Answers every message",
  listen: "Reads along, answers when it matters",
  mention: "Answers only when @mentioned",
};

/** An Agent's mode from the wire; an unknown one reads as Active. */
export function modeOf(agent: Pick<ScopeAgent, "mode">): AgentMode {
  return agent.mode === "listen" || agent.mode === "mention" ? agent.mode : "active";
}

/** A roster Agent's name: its own, else the Space's agent of that id, else the assistant's for `main`, else its id. */
export function rosterName(agent: Pick<ScopeAgent, "agent" | "name">, agents: readonly AgentRow[] | null | undefined, assistant: string) {
  const given = agent.name?.trim();
  if (agent.agent === "main") return given && given !== "Main" ? given : assistant;
  return given || agents?.find((a) => a.id === agent.agent)?.name || agent.agent;
}

/** Whether the server keeps rosters: it says so, or (released before servers said what they can do) sends them. */
export function keepsRosters(state: Pick<OpenSecondState, "features" | "rooms"> | undefined): boolean {
  return hasFeature(state, "scope_rosters") || (state?.rooms ?? []).some((r) => r.agents != null);
}

/** A room's roster; one sent without it (an older server) has whoever answers there: its own agent, else the assistant. */
export function rosterOf(room: Pick<RoomRow, "agents"> | undefined, ownAgent?: string | null): ScopeAgent[] {
  if (!room) return [];
  return room.agents ?? [{ agent: ownAgent || "main", mode: "active", lanePolicy: "per_channel", role: "member" }];
}

/** How many Agents are in a room: its roster, and any working there that isn't on it. */
export function agentsHere(roster: readonly Pick<ScopeAgent, "agent">[], working: ReadonlySet<string>): number {
  return new Set([...roster.map((a) => a.agent), ...working]).size;
}

/** Whether a room is a deletable channel (never Main, a configured agent's primary room, or a bounded task thread). */
export function canDeleteChannel(
  room: Pick<RoomRow, "id" | "kind" | "task"> | null | undefined,
  options: { mainId?: number; agents?: readonly Pick<AgentRow, "id" | "room" | "dmRoomId">[] | null } = {},
): boolean {
  if (!room) return false;
  const mainId = options.mainId ?? 1;
  if (room.id === 1 || room.id === mainId) return false;
  if (isBounded(room as RoomRow) || room.kind === "direct") return false;
  if ((options.agents ?? []).some((a) => (a.dmRoomId ?? a.room) === room.id)) return false;
  return true;
}

/**
 * The Space's Agents to pick from: the owner's assistant (`main`) first, then every enabled agent belonging to
 * `space` (falling back to all enabled agents when `space` is null/unknown, e.g. on older servers).
 */
export function spaceAgents(
  agents: readonly AgentRow[] | null | undefined,
  assistant: string,
  space?: number | null,
): { id: string; name: string }[] {
  const others = (agents ?? [])
    .filter((a) => {
      if (a.id === "main" || !a.enabled) return false;
      if (space != null && space > 0) return (a.homeSpace ?? 1) === space;
      return true;
    })
    .map((a) => ({ id: a.id, name: a.name }));
  return [{ id: "main", name: assistant }, ...others];
}
