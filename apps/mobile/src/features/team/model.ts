import type { AgentRow, OpenSecondState, RoomRow, ScopeAgent } from "@/api";
import { mainAgent, visible } from "@/features/approvals/model";
import { assistantName } from "@/features/chat/channels";
import { isArchived, isTaskThread, mainRoomOf, roomNeeds, roomNeedsTo, roomPreview, splitAgentRooms } from "@/features/chat/rooms";
import { needsRows, needsSummary } from "@/features/needsYou/model";
import type { CastRole } from "@/theme/warm";
import { castRoleFor, type CastState } from "@/ui/cast";

/**
 * The home list: your teammates first (your own assistant, the lead, then each agent), then the channels you share
 * with them. A row that waits on you carries a warm sun dot and a short line of what it waits on; the Waiting pill at
 * the top counts them all and opens the deck. There are no Needs you or Tasks tabs: what waits on you is here.
 */

export interface HomeRow {
  key: string;
  /** The room a tap opens. */
  room: number;
  name: string;
  kind: "teammate" | "channel";
  /** The faces it is drawn with: a teammate's own, or a channel's bots (one alone, two or three huddled). */
  roles: readonly CastRole[];
  /** The first of them, and what that face is doing. */
  role: CastRole;
  state: CastState;
  /** Its last line ("You: …" when it was yours). */
  preview: string | null;
  /** How many things in it wait on you, and the first one's words, short. */
  waiting: number;
  waitingPreview: string | null;
  unread: number;
  lastAt: string | null;
  /** Its Space (null: an older server that has none). */
  space: number | null;
}

/** What Home has to show: your team, or why not (still reaching it, no computer linked, or yours out of reach). */
export type HomeStage = "ready" | "loading" | "noServer" | "offline";

/**
 * Which of them it is. With no server the state is never asked for, so waiting on it would never end; what was read
 * before stays on screen while your computer sleeps.
 */
export function homeStage(s: { hasState: boolean; starting: boolean; hasServer: boolean; offline: boolean }): HomeStage {
  if (s.hasState) return "ready";
  if (s.starting) return "loading";
  if (!s.hasServer) return "noServer";
  return s.offline ? "offline" : "loading";
}

/** The longest a waiting line gets on a row before it is cut with an ellipsis. */
export const WAITING_PREVIEW_MAX = 60;

/** A waiting line, short: one line, its first `max` characters, cut at a word where it can be. */
export function shortWaiting(text: string | null | undefined, max = WAITING_PREVIEW_MAX): string | null {
  if (!text) return null;
  const line = text.replace(/\s+/g, " ").trim();
  if (line === "") return null;
  if (line.length <= max) return line;
  const cut = line.slice(0, max - 1);
  // A cut that ends a word keeps it; one in the middle of a word goes back to the last whole one.
  if (line[max - 1] === " ") return `${cut.trimEnd()}…`;
  const space = cut.lastIndexOf(" ");
  return `${(space > max * 0.6 ? cut.slice(0, space) : cut).trimEnd()}…`;
}

function stateOf(room: RoomRow, waiting: number, agent?: AgentRow): CastState {
  if (agent && !agent.enabled) return "sleep";
  if (waiting > 0) return "waiting";
  if (room.busy || (room.working?.length ?? 0) > 0) return "working";
  return "idle";
}

/** The rows the home list shows, for `space` (null: every Space), teammates first. */
export function homeRows(state: OpenSecondState | undefined, gone: ReadonlySet<number>, space: number | null = null): HomeRow[] {
  if (!state) return [];
  const all = state.rooms ?? [];
  const agents = state.agents ?? [];
  const byRoom = roomNeeds(all, needsRows(state, gone), undefined, state.approvals ?? [], agents);
  const total = state.needs ? needsSummary(state, gone).total : null;
  const mainId = mainRoomOf(all, agents);
  const needs = roomNeedsTo(byRoom, total, mainId);
  const split = splitAgentRooms(all, agents);

  const row = (room: RoomRow, kind: HomeRow["kind"], roles: readonly CastRole[], agent?: AgentRow): HomeRow => {
    const waiting = needs.get(room.id) ?? 0;
    return {
      key: `${kind}:${room.id}`,
      room: room.id,
      name: room.name,
      kind,
      roles,
      role: roles[0] ?? "lead",
      state: stateOf(room, waiting, agent),
      preview: roomPreview(room),
      waiting,
      waitingPreview:
        waiting > 0 ? shortWaiting(room.ask ?? (agent && agent.pendingApprovals > 0 ? "An approval waits on you" : null)) : null,
      unread: room.unread,
      lastAt: room.lastAt ?? null,
      space: room.space ?? null,
    };
  };

  const main = all.find((r) => r.id === mainId);
  const teammates: HomeRow[] = [
    ...(main ? [row({ ...main, name: assistantName(state) }, "teammate", ["lead"])] : []),
    ...split.agents.map(({ room, agent }) =>
      row({ ...room, name: visible(agent.name) }, "teammate", [castRoleFor({ id: agent.id, name: agent.name })], agent),
    ),
  ];
  const channels = split.rooms
    .filter((r) => r.id !== mainId && !isArchived(r) && !isTaskThread(r) && (r.active || r.unread > 0 || (needs.get(r.id) ?? 0) > 0))
    .map((r) => row(r, "channel", channelRoles(r.agents, agents)));
  const inSpace = (r: HomeRow) => space === null || r.space === null || r.space === space;
  // Your own assistant stays at the top in every Space: it is the one that answers for all of them.
  return [...teammates.filter((r) => r.role === "lead" || inSpace(r)), ...channels.filter(inSpace)];
}

/** Everything waiting on you, as the old Needs you badge counted it (the server's one count when it sends one). */
export function waitingCount(state: OpenSecondState | undefined, gone: ReadonlySet<number>): number {
  return needsSummary(state, gone).total;
}

/** The Waiting pill shows only while something waits: at zero there is nothing at the top of the list at all. */
export function waitingPill(count: number): { label: string; accessibilityLabel: string } | null {
  if (!Number.isFinite(count) || count <= 0) return null;
  const n = count > 99 ? "99+" : String(count);
  return {
    label: `Waiting (${n})`,
    accessibilityLabel: `${count} ${count === 1 ? "thing waits" : "things wait"} on you. Opens them one by one.`,
  };
}

/**
 * The Waiting pill's short list after its count: the first few rows that wait on you, by name ("Coder, Calendar &
 * Renewals"), and how many more. Null while nothing on the list waits (the server's count may still be above zero).
 */
export function waitingSummary(rows: readonly HomeRow[], max = 3): string | null {
  const names = rows.filter((r) => r.waiting > 0).map((r) => r.name);
  if (names.length === 0) return null;
  const shown = names.slice(0, max).join(", ");
  return names.length > max ? `${shown} +${names.length - max}` : shown;
}

/** The home greeting's part of the day: morning until noon, afternoon until five, then evening (and through the night). */
export function partOfDay(hour: number): "morning" | "afternoon" | "evening" {
  if (hour >= 5 && hour < 12) return "morning";
  if (hour >= 12 && hour < 17) return "afternoon";
  return "evening";
}

/** The rows whose name, last line or waiting line has every word of `query` in it (any case); all of them for none. */
export function searchRows(rows: readonly HomeRow[], query: string): HomeRow[] {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  if (words.length === 0) return [...rows];
  return rows.filter((r) => {
    const text = `${r.name} ${r.preview ?? ""} ${r.waitingPreview ?? ""}`.toLowerCase();
    return words.every((w) => text.includes(w));
  });
}

/** The most faces a channel's huddle draws. */
const HUDDLE_MAX = 3;

/**
 * The faces a channel is drawn with: the bots really in it, each once, in its roster's order, three at most. Your own
 * assistant is the lead; a room with no roster (an older server) is the assistant's alone. One face is drawn by itself,
 * two or more as a huddle.
 */
export function channelRoles(roster: readonly ScopeAgent[] | null | undefined, agents: readonly AgentRow[] | null | undefined): CastRole[] {
  const ids = [...new Set((roster ?? []).map((a) => a.agent))].slice(0, HUDDLE_MAX);
  if (ids.length === 0) return ["lead"];
  return ids.map((id) => {
    const name = agents?.find((a) => a.id === id)?.name ?? roster?.find((a) => a.agent === id)?.name;
    return castRoleFor({ id, name, lead: id === mainAgent });
  });
}

/** The floating dock's two controls. Waiting lives at the top of the list, and only while something waits. */
export const DOCK_ITEMS = [
  { id: "apps", label: "Apps", icon: "grid-outline" as const },
  { id: "search", label: "Search", icon: "search-outline" as const },
] as const;

export type DockItemId = (typeof DOCK_ITEMS)[number]["id"];
