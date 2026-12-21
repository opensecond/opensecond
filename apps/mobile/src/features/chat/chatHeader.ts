import type { AgentRow, RoomRow, ScopeAgent, ThreadMeta } from "@/api";
import { channelRoles } from "@/features/team/model";
import type { CastRole } from "@/theme/warm";
import { castRoleFor } from "@/ui/cast";
import type { IconName } from "@/ui/Icon";

export type ChatHeaderLeftState =
  | {
      kind: "threadBack";
      label: string;
      accessibilityLabel: string;
    }
  | {
      kind: "rooms";
      label: "Team";
      unreadCount: number;
      accessibilityLabel: string;
    };

/** Total unread messages in top-level rooms other than the one currently open. */
export function countUnreadOtherRooms(rooms: readonly RoomRow[] | null | undefined, currentRoom: number): number {
  if (!rooms || rooms.length === 0) return 0;
  let total = 0;
  for (const room of rooms) {
    if (room.id === currentRoom || room.parent != null) continue;
    if (room.unread > 0) total += room.unread;
  }
  return total;
}

/** Left header button model: returns back-to-parent inside a task thread, or the button back to your team everywhere else. */
export function chatHeaderLeftState(thread: ThreadMeta | null, unreadOtherRooms: number): ChatHeaderLeftState {
  if (thread) {
    return {
      kind: "threadBack",
      label: thread.parentName,
      accessibilityLabel: `Back to ${thread.parentName}`,
    };
  }
  const unreadCount = Math.max(0, unreadOtherRooms);
  return {
    kind: "rooms",
    label: "Team",
    unreadCount,
    accessibilityLabel: unreadCount > 0 ? `Back to your team, ${unreadCount} unread` : "Back to your team",
  };
}

/** The face the title capsule shows: your lead in the main room, an agent's own face in its room, a channel's bots in a channel. */
export type ChatFace = { kind: "one"; role: CastRole; lead: boolean } | { kind: "group"; roles: CastRole[] };

/**
 * Which face the room's title capsule draws, the same one the home list draws for that row: the lead for your own
 * assistant, the agent's cast member in its room, one face for a task thread (it is one piece of work), and for a channel
 * the bots really in it: its one bot's face, or a huddle of two or three.
 */
export function chatFace(input: {
  main: boolean;
  room: number;
  name: string;
  agent?: { id: string; name: string } | null;
  thread?: boolean;
  /** The channel's roster, and the Space's agents their names are read from. */
  roster?: readonly ScopeAgent[] | null;
  agents?: readonly AgentRow[] | null;
}): ChatFace {
  if (input.agent) return { kind: "one", role: castRoleFor({ id: input.agent.id, name: input.agent.name }), lead: false };
  if (input.main && !input.thread) return { kind: "one", role: "lead", lead: true };
  if (input.thread) return { kind: "one", role: castRoleFor({ id: input.room, name: input.name }), lead: false };
  const roles = channelRoles(input.roster, input.agents);
  const only = roles.length === 1 ? roles[0] : undefined;
  return only ? { kind: "one", role: only, lead: only === "lead" } : { kind: "group", roles };
}

/** One row of the room's menu (the ••• circle): what used to sit in the bar, now behind one glass circle. */
export interface ChatMenuItem {
  id: "agents" | "approvals" | "threads" | "notifications" | "node" | "device";
  label: string;
  icon: IconName;
}

/** The room menu's rows, in the order the bar had them; counts ride in their labels. */
export function chatMenuItems(input: {
  agents?: { count: number; working: number } | null;
  approvals?: { name: string; waiting: number } | null;
  threads: boolean;
  muted: boolean;
  /** The room's notifications differ from your defaults. */
  customized?: boolean;
  links: number;
}): ChatMenuItem[] {
  const items: ChatMenuItem[] = [];
  if (input.agents) {
    const busy = input.agents.working > 0 ? ` · ${input.agents.working} working` : "";
    items.push({ id: "agents", label: `Agents here (${input.agents.count})${busy}`, icon: "people-outline" });
  }
  if (input.approvals) {
    const waiting = input.approvals.waiting > 0 ? ` · ${input.approvals.waiting} waiting` : "";
    items.push({ id: "approvals", label: `${input.approvals.name}'s approvals${waiting}`, icon: "shield-checkmark-outline" });
  }
  if (input.threads) items.push({ id: "threads", label: "Threads and context", icon: "list-outline" });
  items.push({
    id: "notifications",
    label: input.muted ? "Notifications (muted)" : input.customized ? "Notifications (custom)" : "Notifications",
    icon: input.muted ? "notifications-off-outline" : "notifications-outline",
  });
  items.push({
    id: "node",
    label: input.links > 0 ? `Node card and links (${input.links})` : "Node card and links",
    icon: "layers-outline",
  });
  items.push({ id: "device", label: "Run on device", icon: "laptop-outline" });
  return items;
}
