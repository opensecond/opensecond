import type { Agent, AgentRow, OpenSecondState, Policy, RoomRow, SpaceView } from "@/api/types.ts";
import { castRoleFor } from "@/features/shell/castRole.ts";
import { setTeammateChatContext, type TeammateChatContext } from "./teammateChatContext.ts";

interface DraftStore {
  getState(): { setDraft(roomId: number, text: string): void; selectRoom(roomId: number): void };
}

export const PERSONAL_SPACE_ID = 1;
export const EXT_PERSONAL_MSG = "External-principal agents cannot belong to the Personal Space. Select a Shared or External Space.";

export interface ChiefOfStaff {
  id: string;
  name: string;
  room: number;
}

export interface SpaceTeammateGroup {
  spaceId: number;
  spaceName: string;
  personal: boolean;
  teammates: Agent[];
}

export type CalmStatus = { tone: "needs" | "paused"; label: string } | null;

export const CORE_LOCKED_POLICIES = [
  { kind: "payment", label: "Payments & billing" },
  { kind: "credential_read", label: "Passwords & secrets" },
  { kind: "auth_change", label: "Account security" },
  { kind: "as_owner", label: "Acting as you" },
] as const;

export const CONFIGURABLE_POLICY_KINDS = [
  { kind: "post", label: "Post publicly", verb: "posting" },
  { kind: "send", label: "Send message / email", verb: "messaging" },
  { kind: "deploy", label: "Deploy or push", verb: "deploying" },
  { kind: "create", label: "Create PR / issue", verb: "creating" },
  { kind: "schedule", label: "Schedule jobs", verb: "scheduling" },
  { kind: "file_export", label: "Export files", verb: "exporting" },
] as const;

export const MONTHLY_LIMIT_PRESETS: readonly { label: string; cents: number | null }[] = [
  { label: "No limit", cents: null },
  { label: "$10", cents: 1000 },
  { label: "$25", cents: 2500 },
  { label: "$50", cents: 5000 },
];

const ROLE_SUMMARIES: Readonly<Record<string, string>> = {
  coder: "Code, tests, and releases",
  scout: "Research, prices, and options",
  everyday: "Inbox, calendar, and everyday tasks",
  guard: "Privacy, logins, and spending checks",
};

/** Resolves the Space's/Personal Chief of Staff name and direct room for conversational setup. */
export function chiefOfStaffOf(state: OpenSecondState | null | undefined, agents?: readonly AgentRow[]): ChiefOfStaff {
  const list = agents ?? state?.agents ?? [];
  const main = list.find((a) => a.id === "main");
  const mainRoom = state?.rooms?.find((r) => r.id === (main?.room ?? 1)) ?? state?.rooms?.[0];
  const custom = state?.emberName?.custom ? state.emberName.name?.trim() : "";
  const name = custom || main?.name?.trim() || state?.emberName?.name?.trim() || "Ember";
  return { id: "main", name, room: main?.room ?? mainRoom?.id ?? 1 };
}

/** Pre-filled Chief of Staff composer prompt scoped to adjusting an existing teammate. */
export function adjustTeammatePrompt(agent: Pick<AgentRow, "id" | "name">): string {
  return agent.id === "main" ? "Adjust how you work: " : `Adjust ${agent.name}: `;
}

/** Pre-filled Chief of Staff composer prompt for creating a new teammate in a Space. */
export function newTeammatePrompt(spaceName: string): string {
  return `Create a new teammate in ${spaceName}: `;
}

export function adjustTeammateContext(agent: Pick<AgentRow, "id" | "name">, spaceName: string): TeammateChatContext {
  return { kind: "adjust", agentId: agent.id, agentName: agent.name, spaceName };
}

export function newTeammateContext(spaceName: string): TeammateChatContext {
  return { kind: "create", spaceName };
}

/** Prefills the Chief of Staff's chat composer and navigates to their room without auto-sending. */
export function openChiefWithDraft(
  store: DraftStore,
  chief: ChiefOfStaff,
  prompt: string,
  onAfter?: () => void,
  context?: TeammateChatContext,
): void {
  if (context) setTeammateChatContext(chief.room, context);
  store.getState().setDraft(chief.room, prompt);
  store.getState().selectRoom(chief.room);
  onAfter?.();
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

/** Groups teammates cleanly by Space (Personal first with Chief of Staff at top). */
export function groupAgentsBySpace(
  agents: readonly Agent[],
  spaces: readonly SpaceView[],
  rooms: readonly RoomRow[],
  selectedSpaceId: number | null = null,
): SpaceTeammateGroup[] {
  const visible = userSpaces(spaces);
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
  const push = (id: number) => {
    if (!orderedIds.includes(id)) orderedIds.push(id);
  };
  if (selectedSpaceId !== null) {
    push(selectedSpaceId);
  } else {
    push(PERSONAL_SPACE_ID);
    for (const s of visible) push(s.id);
    for (const sid of [...buckets.keys()].sort((a, b) => a - b)) push(sid);
  }

  return orderedIds
    .filter((id) => selectedSpaceId !== null || id === PERSONAL_SPACE_ID || (buckets.get(id)?.length ?? 0) > 0)
    .map((id) => {
      const meta = visible.find((s) => s.id === id);
      return {
        spaceId: id,
        spaceName: spaceNameOf(id, visible),
        personal: id === PERSONAL_SPACE_ID || meta?.personal === true,
        teammates: sortAgents([...(buckets.get(id) ?? [])]),
      };
    });
}

function shortLine(text: string, max: number): string {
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
    if (firstSentence) return shortLine(firstSentence, 78);
  }
  if (agent.id === "main") return "Coordinates your spaces, schedules, and teammates";
  const role = castRoleFor({ id: agent.id, name: agent.name });
  return ROLE_SUMMARIES[role] ?? `Helps in ${spaceName ?? "this Space"}`;
}

const waitingCount = (a: Pick<AgentRow, "pendingApprovals">, r?: Pick<RoomRow, "needs">) =>
  Math.max(a.pendingApprovals ?? 0, r?.needs ?? 0);
const waitingLabel = (n: number) => `${n} waiting for your OK`;

/** Amber waiting banner copy for the teammate profile when something awaits the owner's OK. */
export function waitingSummaryOf(
  agent: Pick<AgentRow, "pendingApprovals">,
  room?: Pick<RoomRow, "needs" | "ask">,
): { label: string; detail: string | null } | null {
  const n = waitingCount(agent, room);
  if (n <= 0) return null;
  return { label: waitingLabel(n), detail: room?.ask?.trim() ? shortLine(room.ask, 44) : null };
}

/** Subtle calm status indicator — null when active and quiet. */
export function calmStatusOf(
  agent: Pick<AgentRow, "enabled" | "pendingApprovals" | "escalationNote" | "budget">,
  room?: Pick<RoomRow, "needs">,
): CalmStatus {
  if (!agent.enabled) return { tone: "paused", label: "Paused" };
  if (agent.budget?.brake === "hard_brake") return { tone: "needs", label: "Monthly limit reached" };
  if (agent.escalationNote?.trim()) return { tone: "needs", label: shortLine(agent.escalationNote, 48) };
  const n = waitingCount(agent, room);
  return n > 0 ? { tone: "needs", label: waitingLabel(n) } : null;
}

/** Formats integer USD cents concisely (`$25`, `$12.50`). */
export function formatCompactUsd(cents: number): string {
  const safe = Number.isFinite(cents) ? Math.max(0, Math.round(cents)) : 0;
  return safe % 100 === 0 ? `$${safe / 100}` : `$${(safe / 100).toFixed(2)}`;
}

/** One calm summary line for the Monthly limit row. */
export function monthlyLimitSummary(agent: Pick<AgentRow, "budget" | "budgetLimitCents" | "budgetSpentCents">): string {
  const limit = agent.budget?.limitCents ?? agent.budgetLimitCents ?? null;
  const spent = agent.budget?.subtreeSpentCents ?? agent.budgetSpentCents ?? 0;
  if (limit == null) return spent > 0 ? `No limit · ${formatCompactUsd(spent)} used` : "No limit";
  if (agent.budget?.brake === "hard_brake") return `${formatCompactUsd(limit)}/mo · Limit reached`;
  if (agent.budget?.brake === "soft_warn") return `${formatCompactUsd(limit)}/mo · ${formatCompactUsd(spent)} used`;
  return `${formatCompactUsd(limit)}/mo · Pause if reached`;
}

/** One calm summary line for the Approvals row. */
export function approvalsSummary(agent: Pick<AgentRow, "id" | "pendingApprovals">, policies: readonly Policy[]): string {
  const pending = agent.pendingApprovals ?? 0;
  if (pending > 0) {
    return pending === 1 ? "1 waiting for your OK" : `${pending} waiting for your OK`;
  }
  if (agent.id === "main") return "Asks before spending, passwords, or acting as you";
  const ownerVerbs = CONFIGURABLE_POLICY_KINDS.filter((k) => {
    const found = policies.find((p) => p.kind === k.kind);
    return !found || found.approver === "" || found.approver === "owner";
  }).map((k) => k.verb);
  if (ownerVerbs.length === 0) return "Only asks before spending, passwords, or acting as you";
  return `Asks before ${ownerVerbs.slice(0, 2).join(", ")}, or spending`;
}
