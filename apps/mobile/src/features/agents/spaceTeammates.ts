import type { Agent, AgentRow, OpenSecondState, Policy, RoomRow, SpaceView } from "@/api";
import { customEmberName } from "@/features/ember/name";
import { mainRoomOf } from "@/features/chat/rooms";
import type { ChatTeammateContext } from "@/navigation/types";
import type { CastRole } from "@/theme";
import { castRoleFor } from "@/ui/cast";
import { CONFIGURABLE_KINDS, policyTarget } from "./model";

export interface ChiefOfStaff {
  id: string;
  name: string;
  room: number;
}

export interface SpaceTeammateGroup {
  spaceId: number;
  spaceName: string;
  personal: boolean;
  accent?: string | null;
  teammates: Agent[];
}

export type CalmStatus = { tone: "needs" | "paused"; label: string } | null;

export const PERSONAL_SPACE_ID = 1;

export const MONTHLY_LIMIT_PRESETS: readonly { label: string; cents: number | null }[] = [
  { label: "No limit", cents: null },
  { label: "$10", cents: 1000 },
  { label: "$25", cents: 2500 },
  { label: "$50", cents: 5000 },
];

const ACTION_VERBS: Readonly<Record<(typeof CONFIGURABLE_KINDS)[number], string>> = {
  post: "posting",
  send: "messaging",
  merge: "merging",
  deploy: "deploying",
  create: "creating",
  other: "other actions",
};

const ROLE_SUMMARIES: Readonly<Record<string, string>> = {
  coder: "Code, tests, and releases",
  scout: "Research, prices, and options",
  everyday: "Inbox, calendar, and everyday tasks",
  guard: "Privacy, logins, and spending checks",
};

/** Resolves an agent's private 1:1 DM room id, or null when headless. */
export function agentDmRoomId(agent: Pick<AgentRow, "dmRoomId" | "room">): number | null {
  return agent.dmRoomId ?? agent.room ?? null;
}

/** Resolves the Space's/Personal Chief of Staff name and direct room for conversational setup. */
export function chiefOfStaffOf(state?: OpenSecondState, agents?: readonly AgentRow[]): ChiefOfStaff {
  const list = agents ?? state?.agents ?? [];
  const main = list.find((a) => a.id === "main");
  const room = (main ? agentDmRoomId(main) : null) ?? mainRoomOf(state?.rooms ?? [], list);
  const name = customEmberName(state)?.trim() || main?.name?.trim() || "Ember";
  return { id: "main", name, room: room != null && room > 0 ? room : 1 };
}

/** Pre-filled Chief of Staff composer prompt scoped to adjusting an existing teammate. */
export function adjustTeammatePrompt(agent: Pick<AgentRow, "id" | "name">): string {
  return agent.id === "main" ? "Adjust how you work: " : `Adjust ${agent.name}: `;
}

/** Pre-filled Chief of Staff composer prompt for creating a new teammate inside a Space. */
export function newTeammatePrompt(spaceName: string): string {
  return `Create a new teammate in ${spaceName}: `;
}

/** Conversational context banner metadata when asking the Chief of Staff to adjust an existing teammate. */
export function adjustTeammateContext(agent: Pick<AgentRow, "id" | "name">, spaceName: string): ChatTeammateContext {
  return { kind: "adjust", agentId: agent.id, agentName: agent.name, spaceName };
}

/** Conversational context banner metadata when asking the Chief of Staff to create a teammate in a Space. */
export function newTeammateContext(spaceName: string): ChatTeammateContext {
  return { kind: "create", spaceName };
}

const AVATAR_TILE_LIGHT: Readonly<Record<CastRole, string>> = {
  lead: "#FDF0D8",
  scout: "#ECE8FB",
  everyday: "#FCEAE7",
  coder: "#E6F2FC",
  guard: "#E7F5EE",
};

const AVATAR_TILE_DARK: Readonly<Record<CastRole, string>> = {
  lead: "rgba(244, 185, 66, 0.16)",
  scout: "rgba(155, 135, 245, 0.16)",
  everyday: "rgba(239, 115, 98, 0.15)",
  coder: "rgba(92, 168, 242, 0.15)",
  guard: "rgba(74, 186, 125, 0.14)",
};

/** Warm rounded-square tile tint behind each teammate's avatar matching W11.1/W11.2. */
export function avatarTileBg(role: CastRole, scheme: "light" | "dark"): string {
  return scheme === "dark" ? AVATAR_TILE_DARK[role] : AVATAR_TILE_LIGHT[role];
}

/** Generates a safe slug id from a human teammate name. */
export function teammateSlugFromName(name: string): string {
  return name
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "");
}

/** Returns user-visible Spaces (excluding pseudo `agent` spaces), Personal first. */
export function userSpaces(spaces: readonly SpaceView[]): SpaceView[] {
  return spaces
    .filter((s) => s.kind !== "agent")
    .slice()
    .sort((a, b) => Number(b.personal || b.id === PERSONAL_SPACE_ID) - Number(a.personal || a.id === PERSONAL_SPACE_ID) || a.id - b.id);
}

/** Resolves which Space a teammate belongs to (`main` always lives in Personal). */
export function resolveAgentSpaceId(agent: Pick<AgentRow, "id" | "homeSpace" | "room" | "dmRoomId">, rooms: readonly RoomRow[]): number {
  if (agent.id === "main") return PERSONAL_SPACE_ID;
  if (agent.homeSpace != null && agent.homeSpace > 0) return agent.homeSpace;
  const dmId = agent.dmRoomId ?? agent.room;
  const roomSpace = dmId != null ? rooms.find((r) => r.id === dmId)?.space : undefined;
  return roomSpace != null && roomSpace > 0 ? roomSpace : PERSONAL_SPACE_ID;
}

/** Human-friendly label for a Space ID. */
export function spaceNameOf(spaceId: number, spaces: readonly SpaceView[]): string {
  const match = spaces.find((s) => s.id === spaceId);
  if (match?.name?.trim()) return match.name.trim();
  return "Personal";
}

/** Groups teammates cleanly by Space (Personal first with Chief of Staff calmly at the top). */
export function groupTeammatesBySpace(
  agents: readonly Agent[],
  spaces: readonly SpaceView[],
  rooms: readonly RoomRow[],
  selectedSpaceId: number | null = null,
): SpaceTeammateGroup[] {
  const visibleSpaces = userSpaces(spaces);
  const buckets = new Map<number, Agent[]>();
  const sortAgents = (list: Agent[]) =>
    list.sort((a, b) => Number(b.id === "main") - Number(a.id === "main") || a.name.localeCompare(b.name) || a.id.localeCompare(b.id));

  for (const agent of agents) {
    const sid = resolveAgentSpaceId(agent, rooms);
    const list = buckets.get(sid) ?? [];
    list.push(agent);
    buckets.set(sid, list);
  }

  const orderedIds: number[] = [];
  const pushId = (id: number) => {
    if (!orderedIds.includes(id)) orderedIds.push(id);
  };

  if (selectedSpaceId !== null) {
    pushId(selectedSpaceId);
  } else {
    pushId(PERSONAL_SPACE_ID);
    for (const space of visibleSpaces) pushId(space.id);
    for (const sid of [...buckets.keys()].sort((a, b) => a - b)) pushId(sid);
  }

  return orderedIds
    .filter((id) => selectedSpaceId !== null || id === PERSONAL_SPACE_ID || (buckets.get(id)?.length ?? 0) > 0)
    .map((id) => {
      const meta = visibleSpaces.find((s) => s.id === id);
      const teammates = sortAgents([...(buckets.get(id) ?? [])]);
      return {
        spaceId: id,
        spaceName: spaceNameOf(id, visibleSpaces),
        personal: id === PERSONAL_SPACE_ID || meta?.personal === true,
        accent: meta?.accent ?? null,
        teammates,
      };
    });
}

function shortSingleLine(text: string, max: number): string {
  const clean = text.replace(/\s+/g, " ").trim();
  if (clean.length <= max) return clean;
  const cut = clean.slice(0, max - 1);
  const idx = cut.lastIndexOf(" ");
  return `${(idx > max * 0.55 ? cut.slice(0, idx) : cut).trimEnd()}…`;
}

/** One short plain-English summary line for a teammate (never dumps raw multi-line system prompts). */
export function humanRoleSummary(agent: Pick<Agent, "id" | "name" | "persona">, spaceName?: string): string {
  if (agent.persona?.trim()) {
    const lines = agent.persona
      .split(/\r?\n/)
      .map((line) => line.trim())
      .filter((line) => line.length > 0);
    const prose = lines.find((line) => !line.startsWith("#")) ?? lines[0] ?? "";
    const firstLine = prose.replace(/^[#>*\-\d.\s]+/, "").trim();
    const firstSentence = firstLine.split(/(?<=[.!?])\s+/)[0] ?? firstLine;
    if (firstSentence) return shortSingleLine(firstSentence, 78);
  }
  if (agent.id === "main") {
    return "Coordinates your spaces, schedules, and teammates";
  }
  const role = castRoleFor({ id: agent.id, name: agent.name });
  return ROLE_SUMMARIES[role] ?? `Helps in ${spaceName ?? "this Space"}`;
}

/** Subtle calm status indicator — returns null when active and quiet (no badge clutter). */
export function calmStatus(agent: Pick<AgentRow, "enabled" | "pendingApprovals" | "escalationNote" | "budget">): CalmStatus {
  if (!agent.enabled) return { tone: "paused", label: "Paused" };
  if (agent.budget?.brake === "hard_brake") return { tone: "needs", label: "Monthly limit reached" };
  if (agent.escalationNote?.trim()) return { tone: "needs", label: shortSingleLine(agent.escalationNote, 48) };
  if ((agent.pendingApprovals ?? 0) > 0) {
    return {
      tone: "needs",
      label: agent.pendingApprovals === 1 ? "1 waiting for your OK" : `${agent.pendingApprovals} waiting for your OK`,
    };
  }
  return null;
}

/** Formats integer USD cents concisely (`$25`, `$12.50`). */
export function formatCompactUsd(cents: number): string {
  const safe = Number.isFinite(cents) ? Math.max(0, Math.round(cents)) : 0;
  if (safe % 100 === 0) return `$${safe / 100}`;
  return `$${(safe / 100).toFixed(2)}`;
}

/** One calm summary line for the teammate profile's Monthly limit row. */
export function monthlyLimitSummary(agent: Pick<AgentRow, "budget" | "budgetLimitCents" | "budgetSpentCents">): string {
  const limit = agent.budget?.limitCents ?? agent.budgetLimitCents ?? null;
  const spent = agent.budget?.subtreeSpentCents ?? agent.budgetSpentCents ?? 0;
  if (limit == null) {
    return spent > 0 ? `No limit · ${formatCompactUsd(spent)} used` : "No limit";
  }
  if (agent.budget?.brake === "hard_brake") {
    return `${formatCompactUsd(limit)}/mo · Limit reached`;
  }
  if (agent.budget?.brake === "soft_warn") {
    return `${formatCompactUsd(limit)}/mo · ${formatCompactUsd(spent)} used`;
  }
  return `${formatCompactUsd(limit)}/mo · Pause if reached`;
}

/** One calm summary line for the teammate profile's Approvals row. */
export function approvalsSummary(agent: Pick<AgentRow, "id" | "pendingApprovals">, policies: readonly Policy[]): string {
  const pending = agent.pendingApprovals ?? 0;
  if (pending > 0) {
    return pending === 1 ? "1 waiting for your OK" : `${pending} waiting for your OK`;
  }
  if (agent.id === "main") {
    return "Asks before spending, passwords, or acting as you";
  }
  const ownerKinds = CONFIGURABLE_KINDS.filter((kind) => policyTarget(policies, kind).mode === "owner").map((k) => ACTION_VERBS[k]);
  if (ownerKinds.length === 0) {
    return "Only asks before spending, passwords, or acting as you";
  }
  const picks = ownerKinds.slice(0, 2);
  return `Asks before ${picks.join(", ")}, or spending`;
}
