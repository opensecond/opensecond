import { formatLocationLine } from "@opensecond/client-sync/unifiedList";
import type { AgentRow, RoomNotificationIcon, RoomRow, ScopeAgent, ThreadMeta } from "@/api";
import type { CastRole } from "@/theme/warm";
import { castRoleFor } from "@/ui/coreCast";
import { resolveGroupFaces, type GroupAvatarFace } from "@/ui/groupAvatarModel";
import type { IconName } from "@/ui/Icon";

export interface SessionMetaLine {
  locationLabel: string | null;
  branch: string | null;
  diffLabel: string | null;
  prLabel: string | null;
  prState: string | null;
  deviceOnline: boolean | null;
  deviceIsCloud: boolean;
}

export type SessionMetaRoomInput = Pick<
  RoomRow,
  "projectName" | "deviceName" | "deviceIsCloud" | "deviceOnline" | "branch" | "diffAdded" | "diffRemoved" | "prNumber" | "prState"
>;

/** Formats the compact in-session metadata strip shown under a thread's title. */
export function formatSessionMetaLine(room: SessionMetaRoomInput | null | undefined): SessionMetaLine {
  if (!room) {
    return {
      locationLabel: null,
      branch: null,
      diffLabel: null,
      prLabel: null,
      prState: null,
      deviceOnline: null,
      deviceIsCloud: false,
    };
  }

  const deviceIsCloud = Boolean(room.deviceIsCloud);
  const deviceOnline = typeof room.deviceOnline === "boolean" ? room.deviceOnline : null;
  const locationLabel = formatLocationLine({
    projectName: room.projectName ?? null,
    deviceName: room.deviceName ?? null,
    deviceIsCloud,
  });

  const rawBranch = typeof room.branch === "string" ? room.branch.trim() : "";
  const branch = rawBranch.length > 0 ? rawBranch : null;

  const added =
    typeof room.diffAdded === "number" && Number.isFinite(room.diffAdded) && room.diffAdded > 0 ? Math.floor(room.diffAdded) : 0;
  const removed =
    typeof room.diffRemoved === "number" && Number.isFinite(room.diffRemoved) && room.diffRemoved > 0 ? Math.floor(room.diffRemoved) : 0;
  const diffParts: string[] = [];
  if (added > 0) diffParts.push(`+${added}`);
  if (removed > 0) diffParts.push(`-${removed}`);
  const diffLabel = diffParts.length > 0 ? diffParts.join(" ") : null;

  const prLabel =
    typeof room.prNumber === "number" && Number.isFinite(room.prNumber) && room.prNumber > 0 ? `#${Math.floor(room.prNumber)}` : null;
  const rawPrState = typeof room.prState === "string" ? room.prState.trim().toLowerCase() : "";
  const prState = rawPrState.length > 0 ? rawPrState : null;

  return {
    locationLabel,
    branch,
    diffLabel,
    prLabel,
    prState,
    deviceOnline,
    deviceIsCloud,
  };
}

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

/** What the title capsule shows: your lead in the main room, an agent's own face in its room, or a channel's group faces. */
export type ChatFace =
  | { kind: "one"; role: CastRole; lead: boolean }
  | { kind: "channel"; room: number; faces: readonly GroupAvatarFace[]; icon: RoomNotificationIcon | null };

/**
 * Which face the room's title capsule draws, the same one the home list draws for that row: the lead for your own
 * assistant, the agent's cast member in its room, one face for a task thread (it is one piece of work), and a channel's
 * ordered group faces (up to 4, or `#` when empty).
 */
export function chatFace(input: {
  main: boolean;
  room: number;
  name: string;
  agent?: { id: string; name: string } | null;
  thread?: boolean;
  /** The channel's icon as you set it. */
  icon?: RoomNotificationIcon | null;
  /** The channel's roster members in stored order (omit or empty for `#`). */
  members?: readonly ScopeAgent[] | null;
  /** The channel's designated lead agent id. */
  leadAgentId?: string | null;
  /** Configured agents for display-name resolution. */
  agents?: readonly Pick<AgentRow, "id" | "name">[] | null;
  /** Owner's assistant display name when `"main"` is a member. */
  assistantName?: string | null;
}): ChatFace {
  if (input.agent) return { kind: "one", role: castRoleFor({ id: input.agent.id, name: input.agent.name }), lead: false };
  if (input.main && !input.thread) return { kind: "one", role: "lead", lead: true };
  if (input.thread) return { kind: "one", role: castRoleFor({ id: input.room, name: input.name }), lead: false };
  return {
    kind: "channel",
    room: input.room,
    faces: resolveGroupFaces({
      members: input.members,
      leadAgentId: input.leadAgentId,
      agents: input.agents,
      assistantName: input.assistantName,
    }),
    icon: input.icon ?? null,
  };
}

/** One row of the conversation's settings, the sheet its title capsule opens (inside a thread, its ••• circle). */
export interface ChatMenuItem {
  id:
    | "group_info"
    | "agent_info"
    | "plan"
    | "details"
    | "agent"
    | "spin_thread"
    | "runtime"
    | "agents"
    | "approvals"
    | "context"
    | "usage"
    | "notifications"
    | "node"
    | "device"
    | "delete";
  label: string;
  icon: IconName;
  destructive?: boolean;
}

/**
 * The settings sheet's rows: who answers here first (the room's own agent, then everyone in it), then what it runs on and
 * the rest; counts and what is picked ride in their labels.
 */
export function chatMenuItems(input: {
  /** The agent the room belongs to, or your own assistant in its room: its configuration. */
  agent?: { name: string } | null;
  /** What the room runs on: its model and its device, as picked (null: not known yet). */
  runtime?: { model: string; device: string; limited?: boolean } | null;
  /** How full its context window is, in percent; null where that isn't known, or you hid it. */
  context?: number | null;
  agents?: { count: number; working: number } | null;
  approvals?: { name: string; waiting: number } | null;
  /**
   * Inside a thread: in-place Plan and Outputs & details sheets lead, keeping you in the thread conversation.
   * `asks`: the thread waits on your answer.
   */
  thread?: { asks: boolean } | null;
  muted: boolean;
  /** The room's notifications differ from your defaults. */
  customized?: boolean;
  links: number;
  /** True only for deletable channels (never Main, 1:1 agent rooms, or task threads). */
  canDelete?: boolean;
  /** True in a 1:1 Agent DM to offer starting a bounded Thread directly under the DM. */
  canSpinThread?: boolean;
  /** Opens the W13 Group Info screen for ongoing group channels. */
  groupInfo?: boolean;
  /** Opens the W13 Agent Info screen for direct DMs. */
  agentInfo?: { name: string } | null;
}): ChatMenuItem[] {
  const items: ChatMenuItem[] = [];
  if (input.groupInfo) {
    items.push({ id: "group_info", label: "Group info", icon: "people-outline" });
  }
  if (input.agentInfo) {
    items.push({ id: "agent_info", label: `Agent info (${input.agentInfo.name})`, icon: "person-outline" });
  }
  if (input.thread) {
    items.push({ id: "plan", label: `Plan & progress${input.thread.asks ? " · waits on you" : ""}`, icon: "list-outline" });
    items.push({ id: "details", label: "Outputs & details", icon: "document-text-outline" });
  }
  if (input.canSpinThread && input.agent) {
    items.push({ id: "spin_thread", label: `Start thread with ${input.agent.name}`, icon: "git-branch-outline" });
  }
  if (input.agent) items.push({ id: "agent", label: `Agent configuration (${input.agent.name})`, icon: "options-outline" });
  if (input.agents) {
    const busy = input.agents.working > 0 ? ` · ${input.agents.working} working` : "";
    items.push({ id: "agents", label: `Agents here (${input.agents.count})${busy}`, icon: "people-outline" });
  }
  if (input.approvals) {
    const waiting = input.approvals.waiting > 0 ? ` · ${input.approvals.waiting} waiting` : "";
    items.push({ id: "approvals", label: `${input.approvals.name}'s approvals${waiting}`, icon: "shield-checkmark-outline" });
  }
  if (input.runtime) {
    const { model, device, limited } = input.runtime;
    items.push({
      id: "runtime",
      label: `Model & device (${model}, ${device}${limited ? ", limited" : ""})`,
      icon: "hardware-chip-outline",
    });
  }
  if (input.thread) items.push({ id: "context", label: "Pins, files and context", icon: "list-outline" });
  if (input.context != null) items.push({ id: "usage", label: `Context usage (${input.context}%)`, icon: "speedometer-outline" });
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
  if (input.canDelete) {
    items.push({ id: "delete", label: "Delete channel", icon: "trash-outline", destructive: true });
  }
  return items;
}
