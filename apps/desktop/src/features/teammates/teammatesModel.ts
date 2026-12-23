import type { AgentRow, OpenSecondState, RoomRow } from "@/api/types.ts";
import type { TeammateRole } from "@/design-system/index.ts";
import { castRoleFor } from "@/features/shell/castRole.ts";

/** What one teammate card shows (W4.2). */
export interface TeammateCardModel {
  id: string;
  name: string;
  role: TeammateRole;
  /** What it is for ("Billing, tests and releases"). */
  line: string;
  /** What it is doing now, or what waits on you. */
  status: { tone: "ok" | "sun" | "quiet"; text: string };
  /** The quiet footer ("3 chats · 12 notes · GitHub"). */
  footer: string;
  /** The room the teammate works in, when it has its own. */
  room?: number;
}

/** A teammate the Lead drafted from a description, before you add it. */
export interface TeammateDraft {
  name: string;
  detail: string;
  rows: readonly { k: string; v: string }[];
}

/** What each character is for when its teammate has no description of its own. */
export const ROLE_LINES: Readonly<Record<TeammateRole, string>> = {
  lead: "Lead · plans, hands off, keeps you posted",
  coder: "Code, tests and releases",
  scout: "Prices, quotes and research",
  everyday: "Inbox, bills and calendar",
  guard: "Watches logins, spending and privacy",
};

/** Ready-made teammates to start from (the Template tab). */
export const TEAMMATE_TEMPLATES: readonly { role: Exclude<TeammateRole, "lead">; name: string; description: string }[] = [
  { role: "coder", name: "Coder", description: "Works in my code: fixes bugs, runs the tests and gets releases ready." },
  { role: "scout", name: "Scout", description: "Compares prices and quotes, does the research, and tells me the best option." },
  { role: "everyday", name: "Everyday", description: "Keeps my inbox, bills and calendar in order, and drafts replies for me." },
  { role: "guard", name: "Guard", description: "Watches logins, spending and privacy, and tells me when something looks wrong." },
];

function plural(n: number, word: string): string {
  return `${n} ${word}${n === 1 ? "" : "s"}`;
}

function roomsWith(rooms: readonly RoomRow[], agentId: string, ownRoom: number | undefined): number {
  return rooms.filter((r) => r.id === ownRoom || (r.agents ?? []).some((a) => a.agent === agentId)).length;
}

function statusFor(agent: Pick<AgentRow, "enabled" | "pendingApprovals">, room: RoomRow | undefined): TeammateCardModel["status"] {
  if (!agent.enabled) return { tone: "quiet", text: "Paused" };
  const pending = agent.pendingApprovals ?? 0;
  if (pending > 0 || (room?.needs ?? 0) > 0) {
    const n = Math.max(pending, room?.needs ?? 0);
    return { tone: "sun", text: room?.ask?.trim() || `${plural(n, "thing")} waiting for your yes` };
  }
  if (room?.busy) return { tone: "ok", text: room.last?.trim() || "Working" };
  return { tone: "quiet", text: "All quiet today" };
}

/**
 * The roster from the workspace's own state: the Lead first, then every teammate, each drawn as its character with what
 * waits on you and how many chats it is in. Notes and connected apps per teammate are not in the state yet, so the
 * footer counts chats only.
 */
export function liveTeammates(
  state: OpenSecondState | null | undefined,
  personas: Readonly<Record<string, string>> = {},
): TeammateCardModel[] {
  const rooms = state?.rooms ?? [];
  const main = rooms.find((r) => r.id === 1);
  const lead: TeammateCardModel = {
    id: "main",
    name: state?.emberName?.name?.trim() || "OpenSecond",
    role: "lead",
    line: personas.main?.trim() || ROLE_LINES.lead,
    status: main?.busy
      ? { tone: "ok", text: main.last?.trim() || "Working" }
      : (main?.needs ?? 0) > 0
        ? { tone: "sun", text: main?.ask?.trim() || `${plural(main?.needs ?? 0, "thing")} waiting for your yes` }
        : { tone: "quiet", text: "All quiet today" },
    footer: "Every chat",
    room: main?.id,
  };
  const others = (state?.agents ?? [])
    .filter((a) => a.id !== "main")
    .map<TeammateCardModel>((a) => {
      const role = castRoleFor(a);
      const dmId = a.dmRoomId ?? a.room;
      const room = dmId != null ? rooms.find((r) => r.id === dmId) : undefined;
      return {
        id: a.id,
        name: a.name,
        role,
        line: personas[a.id]?.trim() || ROLE_LINES[role],
        status: statusFor(a, room),
        footer: plural(roomsWith(rooms, a.id, room?.id), "chat"),
        room: room?.id,
      };
    });
  return [lead, ...others];
}

/** W4.2 as the approved frame draws it (`?demo=1`). */
export const DEMO_TEAMMATES: readonly TeammateCardModel[] = [
  {
    id: "main",
    name: "OpenSecond",
    role: "lead",
    line: ROLE_LINES.lead,
    status: { tone: "ok", text: "Writing your evening brief" },
    footer: "Every chat · 41 notes",
    room: 1,
  },
  {
    id: "coder",
    name: "Coder",
    role: "coder",
    line: "Billing, tests and releases",
    status: { tone: "sun", text: "Merge PR #419?" },
    footer: "3 chats · 12 notes · GitHub",
    room: 11,
  },
  {
    id: "scout",
    name: "Scout",
    role: "scout",
    line: "Prices, quotes and research",
    status: { tone: "sun", text: "Book SEA → YYZ for $248?" },
    footer: "4 chats · 8 notes · Browser",
    room: 12,
  },
  {
    id: "everyday",
    name: "Everyday",
    role: "everyday",
    line: "Inbox, bills and calendar",
    status: { tone: "sun", text: "Pay rent, $1,850?" },
    footer: "5 chats · 15 notes · Gmail, Calendar",
    room: 13,
  },
  {
    id: "guard",
    name: "Guard",
    role: "guard",
    line: "Watches logins, spending and privacy",
    status: { tone: "quiet", text: "All quiet today" },
    footer: "2 chats · 4 notes · Bank alerts",
    room: 14,
  },
];

export const DEMO_DESCRIPTION = "Someone who watches Seattle rentals under $2,400 near Capitol Hill and tells me only the good ones.";

export const DEMO_DRAFT: TeammateDraft = {
  name: "Nest",
  detail: "Rentals in Seattle · new teammate",
  rows: [
    { k: "Watches", v: "Zillow and Redfin, Capitol Hill" },
    { k: "Can", v: "Read listings, save favorites" },
    { k: "Asks first", v: "Before contacting any landlord" },
    { k: "Runs", v: "Daily at 8 AM, plus new-listing alerts" },
  ],
};

/** A teammate's id from its name: lowercase words joined by hyphens. */
export function teammateIdFor(name: string): string {
  return name
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "");
}
