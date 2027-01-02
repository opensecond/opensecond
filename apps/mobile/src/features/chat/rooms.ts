import type { AgentRow, Approval, Goal, RoomRow, WorkRow } from "@/api";
import type { SheetAction } from "@/ui";
import { agentsByRoom, visible, waitsOnYou } from "@/features/approvals/model";
import { parseDay } from "@/format/time";
import type { GoalPalette } from "@/theme";
import type { AgentsPlace } from "@/state/prefs";
import { plainText } from "@/ui/markdownParse";

export const isMain = (r: RoomRow): boolean => r.project === null || r.project === undefined;
export const isTaskThread = (r: RoomRow): boolean => r.task != null;
export const isDirectRoom = (r: Pick<RoomRow, "kind">): boolean => r.kind === "direct";
export const isArchived = (r: RoomRow): boolean => r.status === "archived";
export const isPaused = (r: RoomRow): boolean => r.status === "paused";

/** The switcher's order: Main (when ongoing), then active projects' rooms by last activity, excluding direct DMs & threads. */
export const openRooms = (rooms: readonly RoomRow[]): RoomRow[] =>
  rooms.filter((r) => !isTaskThread(r) && !isDirectRoom(r) && (r.active || isMain(r)));
/** Folded at the bottom: paused and done projects' rooms; archived ones and direct DMs are out of the switcher. */
export const foldedRooms = (rooms: readonly RoomRow[]): RoomRow[] =>
  rooms.filter((r) => !isTaskThread(r) && !isDirectRoom(r) && !r.active && !isMain(r) && !isArchived(r));

/** An agent's room in the switcher: its room's line (or one made from the agent while the state has none) and the agent. */
export interface AgentRoom {
  room: RoomRow;
  agent: AgentRow;
}

/**
 * The switcher's rooms split from the agents' own: every agent but the default one has a room of its own, listed under
 * Agents with the agent's name, in the state's order of agents, and never as Main or a project's room.
 */
export function splitAgentRooms(
  rooms: readonly RoomRow[],
  agents: readonly AgentRow[] | null | undefined,
): { rooms: RoomRow[]; agents: AgentRoom[] } {
  const byRoom = agentsByRoom(agents);
  const own = [...byRoom.entries()].map(([dmId, agent]) => {
    const row = rooms.find((r) => r.id === dmId);
    const room: RoomRow = row
      ? { ...row, name: visible(agent.name) }
      : { id: dmId, name: visible(agent.name), unread: 0, needs: 0, busy: false, active: agent.enabled };
    return { room, agent };
  });
  return { rooms: rooms.filter((r) => !byRoom.has(r.id) && !isTaskThread(r) && r.kind !== "direct"), agents: own };
}

/** A section of the rooms list: the open rooms, the agents' rooms, the paused fold. */
export type RoomsSection = "open" | "agents" | "paused";

/**
 * The rooms list's sections in order: the open rooms first, then the agents' rooms after the paused fold ("below", the
 * default, so agents sit out of the way) or before it ("above"); no agents' section at all while they are hidden.
 */
export function roomsSections(showAgents: boolean, agentsPlace: AgentsPlace): RoomsSection[] {
  if (!showAgents) return ["open", "paused"];
  return agentsPlace === "above" ? ["open", "agents", "paused"] : ["open", "paused", "agents"];
}

/**
 * What waits on you in each room, counted from what the Needs you tab counts (its badge, its project groups and its
 * approvals), so the rooms' counts add up to the badge: a project's asks in its room, the rest (no project, or a project
 * whose room isn't in the switcher, as an archived one's) in Main's; an approval waiting on you in its agent's room, or
 * Main's for the default agent's. Later is left out, as from the badge; a paused project's asks wait with Later, so its
 * room shows none.
 */
export function roomNeeds(
  rooms: readonly RoomRow[],
  rows: readonly WorkRow[],
  now: Date = new Date(),
  approvals: readonly Approval[] = [],
  agents: readonly AgentRow[] = [],
): Map<number, number> {
  const agentRooms = agentsByRoom(agents);
  const main = rooms.find((r) => isMain(r) && !agentRooms.has(r.id))?.id;
  const home = new Map<number, number>();
  for (const r of rooms) if (!isMain(r) && !isArchived(r) && r.project != null) home.set(r.project, r.id);
  const counts = new Map<number, number>();
  const add = (id: number | undefined) => {
    if (id !== undefined) counts.set(id, (counts.get(id) ?? 0) + 1);
  };
  const laterCutoff = new Date(now.getFullYear(), now.getMonth(), now.getDate() + 31).getTime();
  for (const row of rows) {
    if (row.paused) continue;
    const decideBy = parseDay(row.decideBy);
    if (decideBy && decideBy.getTime() >= laterCutoff) continue;
    add((row.pid != null ? home.get(row.pid) : undefined) ?? main);
  }
  const agentRoom = new Map(
    [...agentRooms.values()]
      .map((a) => [a.id, a.dmRoomId ?? a.room] as const)
      .filter((entry): entry is readonly [string, number] => entry[1] != null),
  );
  for (const approval of approvals) if (waitsOnYou(approval)) add(agentRoom.get(approval.agent) ?? main);
  return counts;
}

/**
 * The rooms' counts made to add up to `total`, the server's one needs-you count (what the tab's badge says): what the
 * rooms' split counts short (asks from sessions with no task, say) waits in Main's room; what it counts over is taken from
 * Main's first, then from the other rooms in turn. Unchanged without a total (an older server).
 */
export function roomNeedsTo(counts: ReadonlyMap<number, number>, total: number | null, main: number | undefined): Map<number, number> {
  const out = new Map(counts);
  if (total === null) return out;
  let diff = total - [...out.values()].reduce((n, c) => n + c, 0);
  if (diff > 0 && main !== undefined) out.set(main, (out.get(main) ?? 0) + diff);
  const order = [...(main !== undefined && out.has(main) ? [main] : []), ...[...out.keys()].filter((id) => id !== main)];
  for (const id of order) {
    if (diff >= 0) break;
    const take = Math.min(out.get(id) ?? 0, -diff);
    out.set(id, (out.get(id) ?? 0) - take);
    diff += take;
  }
  return out;
}

/** The Main room's id among `rooms`: the default agent's `dmRoomId`/`room` if present, else the first non-agent Main room. */
export function mainRoomOf(rooms: readonly RoomRow[], agents: readonly AgentRow[] = []): number | undefined {
  const mainAgent = agents.find((a) => a.id === "main");
  const mainDm = mainAgent ? (mainAgent.dmRoomId ?? mainAgent.room) : null;
  if (mainDm != null && rooms.some((r) => r.id === mainDm)) return mainDm;
  const agentRooms = agentsByRoom(agents);
  return rooms.find((r) => isMain(r) && !agentRooms.has(r.id))?.id;
}

/** A room's last line: one line, markdown taken out, "You: " when it was yours. */
export function roomPreview(room: RoomRow): string | null {
  if (!room.last) return null;
  const text = plainText(room.last)
    .replace(/^\s*(#{1,6}|[-*>]|\d+\.)\s+/, "")
    .trim();
  return text === "" ? null : (room.lastMine ? "You: " : "") + text;
}

/** When it was said, short: "now", "2m", "3h", "Fri", "2 Oct". */
export function shortAgo(lastAt: string | null | undefined, now = Date.now()): string | null {
  const at = lastAt ? Date.parse(lastAt) : NaN;
  if (Number.isNaN(at)) return null;
  const s = (now - at) / 1000;
  if (s < 60) return "now";
  if (s < 3_600) return `${Math.floor(s / 60)}m`;
  if (s < 86_400) return `${Math.floor(s / 3_600)}h`;
  const date = new Date(at);
  return s < 6 * 86_400
    ? date.toLocaleDateString("en-GB", { weekday: "short" })
    : date.toLocaleDateString("en-GB", { day: "numeric", month: "short" });
}

/** A day as the server writes it ("2026-12-01"), `days` from now in local time. */
export function dayFromNow(days: number, now = new Date()): string {
  const d = new Date(now.getFullYear(), now.getMonth(), now.getDate() + days);
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
}

/** A project room's dot: its goal's color by rank (the theme's goal palette); gray for one under no goal, or one gone. */
export function roomColor(room: RoomRow, goals: readonly Goal[] | null | undefined, palette: GoalPalette): string {
  const goal = goals?.find((g) => g.id === room.goal);
  return goal ? (palette.ranks[(Math.max(goal.rank, 1) - 1) % palette.ranks.length] ?? palette.none) : palette.none;
}

/** What you can do with a Scope: star it, its agents, its notifications, pause/archive (for project rooms), or delete. */
export function roomActions(
  room: RoomRow,
  on: {
    starred: boolean;
    star: (on: boolean) => void;
    agents?: () => void;
    notifications: () => void;
    apply: (set: { id: number; status: string; pausedUntil?: string }) => void;
    onDelete?: () => void;
  },
): SheetAction[] {
  const actions: SheetAction[] = [
    on.starred
      ? { label: "Unstar", icon: "star", onPress: () => on.star(false) }
      : { label: "Star", icon: "star-outline", onPress: () => on.star(true) },
    ...(on.agents ? [{ label: "Agents in this channel", icon: "people-outline" as const, onPress: on.agents }] : []),
    { label: "Notifications", icon: "notifications-outline", onPress: on.notifications },
  ];
  const deleteAction: SheetAction[] = on.onDelete
    ? [{ label: "Delete channel", icon: "trash-outline", destructive: true, onPress: on.onDelete }]
    : [];
  const id = room.project;
  const { apply } = on;
  if (id === null || id === undefined) return [...actions, ...deleteAction];
  if (isArchived(room)) {
    return [...actions, { label: "Unarchive", icon: "archive-outline", onPress: () => apply({ id, status: "active" }) }, ...deleteAction];
  }
  return [
    ...actions,
    ...(isPaused(room)
      ? [{ label: "Resume now", icon: "play-circle-outline" as const, onPress: () => apply({ id, status: "active" }) }]
      : []),
    { label: "Pause for a week", icon: "pause-circle-outline", onPress: () => apply({ id, status: "paused", pausedUntil: dayFromNow(7) }) },
    {
      label: "Pause for a month",
      icon: "pause-circle-outline",
      onPress: () => apply({ id, status: "paused", pausedUntil: dayFromNow(30) }),
    },
    { label: "Archive", icon: "archive-outline", destructive: true, onPress: () => apply({ id, status: "archived" }) },
    ...deleteAction,
  ];
}
