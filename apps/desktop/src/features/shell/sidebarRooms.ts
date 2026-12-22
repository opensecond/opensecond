import type { AgentRow, RoomRow } from "@/api/types.ts";

export const MAIN_AGENT_ID = "main";

/** An external agent's Space: its own room row (constructed from agent state when omitted from `rooms`) and the rooms under it. */
export interface AgentRoom {
  room: RoomRow;
  agent: AgentRow;
  channels: RoomRow[];
}

export interface SidebarRoomsPartition {
  mainRoom: RoomRow | undefined;
  openRegularRooms: RoomRow[];
  foldedRegularRooms: RoomRow[];
  regularRooms: RoomRow[];
  agentRooms: AgentRoom[];
}

export const isMain = (r: RoomRow): boolean => r.project === null || r.project === undefined;
export const isTaskThread = (r: RoomRow): boolean => r.task != null;
export const isArchived = (r: RoomRow): boolean => r.status === "archived";
export const isPaused = (r: RoomRow): boolean => r.status === "paused";

/** Open non-thread, non-direct rooms (Main plus active project channels in server order). */
export const openRooms = (rooms: readonly RoomRow[]): RoomRow[] =>
  rooms.filter((r) => !isTaskThread(r) && r.kind !== "direct" && (r.active || isMain(r)));

/** Folded non-thread, non-direct project rooms (paused/inactive, excluding archived rooms). */
export const foldedRooms = (rooms: readonly RoomRow[]): RoomRow[] =>
  rooms.filter((r) => !isTaskThread(r) && r.kind !== "direct" && !r.active && !isMain(r) && !isArchived(r));

/** The private 1:1 DM room id of an agent, or null when headless. */
export const agentDmRoomId = (agent: Pick<AgentRow, "dmRoomId" | "room">): number | null => agent.dmRoomId ?? agent.room ?? null;

/** True when a room is a private 1:1 Agent DM (`kind === "direct"` or referenced by an agent's `dmRoomId`). */
export function isDirectDmRoom(
  room: Pick<RoomRow, "id" | "kind"> | undefined,
  agents: readonly Pick<AgentRow, "id" | "dmRoomId" | "room">[] | null | undefined,
): boolean {
  if (!room) return false;
  if (room.kind === "direct") return true;
  return (agents ?? []).some((a) => agentDmRoomId(a) === room.id);
}

/** The external agent a room belongs to: its own room, or any room under it. Null for the person's own rooms. */
export function roomAgent(
  roomId: number | null | undefined,
  rooms: readonly RoomRow[],
  agents: readonly AgentRow[] | null | undefined,
): AgentRow | null {
  let id = roomId;
  for (let hops = 0; id != null && hops < 5; hops += 1) {
    const at = id;
    const agent = agents?.find((a) => a.id !== MAIN_AGENT_ID && agentDmRoomId(a) === at);
    if (agent) return agent;
    id = rooms.find((r) => r.id === at)?.parent;
  }
  return null;
}

/**
 * Splits the person's own rooms from external agents' rooms: every non-`main` agent owns its room and the rooms under it,
 * which live in that agent's Space and never in `Rooms`.
 */
export function splitAgentRooms(
  rooms: readonly RoomRow[],
  agents: readonly AgentRow[] | null | undefined,
): { rooms: RoomRow[]; agents: AgentRoom[] } {
  const byRoom = new Map<number, AgentRow>();
  for (const agent of agents ?? []) {
    if (agent.id !== MAIN_AGENT_ID) {
      const dmId = agentDmRoomId(agent);
      if (dmId != null) {
        byRoom.set(dmId, agent);
      }
    }
  }

  const owners = new Map(byRoom.size > 0 ? rooms.map((r) => [r.id, roomAgent(r.id, rooms, agents)?.id]) : []);
  const own: AgentRoom[] = [...byRoom.entries()].map(([dmId, agent]) => {
    const row = rooms.find((r) => r.id === dmId);
    const room: RoomRow = row
      ? { ...row, name: agent.name }
      : { id: dmId, name: agent.name, unread: 0, needs: 0, busy: false, active: agent.enabled };
    const channels = rooms.filter(
      (r) => r.id !== dmId && owners.get(r.id) === agent.id && !isTaskThread(r) && r.kind !== "direct" && !isArchived(r),
    );
    return { room, agent, channels };
  });

  return {
    rooms: rooms.filter((r) => !owners.get(r.id) && !isTaskThread(r)),
    agents: own,
  };
}

/** Partitions workspace rooms into Main, regular Rooms (open then paused), and external agents' Spaces. */
export function listSidebarRooms(rooms: readonly RoomRow[], agents: readonly AgentRow[] | null | undefined): SidebarRoomsPartition {
  const split = splitAgentRooms(rooms, agents);
  const mainRoom = split.rooms.find((r) => r.id === 1) ?? split.rooms.find((r) => isMain(r));
  const mainId = mainRoom?.id ?? 1;
  const openRegularRooms = openRooms(split.rooms).filter((r) => r.id !== mainId);
  const foldedRegularRooms = foldedRooms(split.rooms).filter((r) => r.id !== mainId);
  return {
    mainRoom,
    openRegularRooms,
    foldedRegularRooms,
    regularRooms: [...openRegularRooms, ...foldedRegularRooms],
    agentRooms: split.agents,
  };
}

/** Secondary status line for an external agent row (`Working…`, `Works for …`, `Off`, or `Paused`). */
export function agentSubtitle(agent: AgentRow, room: RoomRow): string | undefined {
  if (room.busy) return room.doing ?? "Working…";
  const parts: string[] = [];
  const principal = agent.principal?.trim();
  if (principal) parts.push(`Works for ${principal}`);
  if (!agent.enabled) parts.push("Off");
  else if (isPaused(room)) parts.push("Paused");
  return parts.length > 0 ? parts.join(" · ") : undefined;
}
