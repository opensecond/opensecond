import type { AgentRow, OpenSecondState, RoomNotificationIcon, RoomRow } from "@/api";
import { visible } from "@/features/approvals/model";
import { assistantName } from "@/features/chat/channels";
import { isArchived, isTaskThread, mainRoomOf, roomNeeds, roomNeedsTo, roomPreview, splitAgentRooms } from "@/features/chat/rooms";
import { ISSUES_CHANNEL_DEFAULT_ICON, isIssuesChannel, issuesChannelSummary } from "@/features/chat/issuesChannel";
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
  /** The cast member a teammate is drawn as (null for a channel, which is drawn with its own icon). */
  role: CastRole | null;
  /** A channel's icon as you set it; null draws the channel's default emblem. */
  icon: RoomNotificationIcon | null;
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
  /** Accountable agent id for teammate rows (`"main"` for lead, slug for configured teammates). */
  agentId?: string | null;
  /** True for the Space's canonical `# issues` tracker channel. */
  isIssues?: boolean;
}

/** What Home has to show: your team, or why not (still reaching it, slow connection, no internet, no computer linked, or yours out of reach). */
export type HomeStage = "ready" | "loading" | "noInternet" | "slowConnecting" | "noServer" | "offline";

/**
 * Which of them it is. With no internet or a slow link the phone says so instead of blaming your computer. With no server
 * the state is never asked for, so waiting on it would never end; what was read before stays on screen while your computer sleeps.
 */
export function homeStage(s: {
  hasState: boolean;
  starting: boolean;
  hasServer: boolean;
  offline: boolean;
  noInternet?: boolean;
  slowConnecting?: boolean;
}): HomeStage {
  if (s.hasState) return "ready";
  if (s.starting) return "loading";
  if (s.noInternet) return "noInternet";
  if (!s.hasServer) return "noServer";
  if (s.slowConnecting) return "slowConnecting";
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

/** Whether an agent stays calmly visible on Home (`needs_you` or `home_direct`). */
export function isCalmHomeAgent(agent: AgentRow): boolean {
  if (agent.surface === "team_drawer") return false;
  if (agent.surface === "needs_you" || agent.surface === "home_direct") return true;
  if (agent.reportsTo && agent.visibilityMode !== "home_direct") return false;
  return true;
}

/** Formats integer USD cents as `$12.50`. */
export function formatUsdCents(cents: number): string {
  const safe = Number.isFinite(cents) ? Math.max(0, Math.round(cents)) : 0;
  return `$${(safe / 100).toFixed(2)}`;
}

/** Rolled-up budget gauge descriptor for an agent row or Team drawer card. */
export function budgetGauge(
  agent: Pick<AgentRow, "budget" | "budgetLimitCents" | "budgetSpentCents">,
): { label: string; pct: number; tone: "ok" | "warn" | "brake" } | null {
  const limit = agent.budget?.limitCents ?? agent.budgetLimitCents ?? null;
  const spent = agent.budget?.subtreeSpentCents ?? agent.budgetSpentCents ?? 0;
  if (limit === null && spent === 0) return null;
  if (limit === null) return { label: `${formatUsdCents(spent)} spent · Uncapped`, pct: 0, tone: "ok" };
  const rawPct = agent.budget?.utilizationPct ?? (limit === 0 ? (spent > 0 ? 100 : 0) : Math.floor((spent * 100) / limit));
  const brake = agent.budget?.brake ?? (rawPct >= 100 ? "hard_brake" : rawPct >= 80 ? "soft_warn" : "ok");
  const tone = brake === "hard_brake" ? "brake" : brake === "soft_warn" ? "warn" : "ok";
  return { label: `${formatUsdCents(spent)} / ${formatUsdCents(limit)} (${rawPct}%)`, pct: Math.min(100, Math.max(0, rawPct)), tone };
}

/** Summary of tucked agents and budget alerts for the calm Team drawer pill. */
export function teamDrawerSummary(state: OpenSecondState | undefined): {
  total: number;
  tucked: number;
  warnings: number;
  brakes: number;
} {
  const agents = state?.agents ?? [];
  let tucked = 0;
  let warnings = 0;
  let brakes = 0;
  for (const agent of agents) {
    if (!isCalmHomeAgent(agent)) tucked += 1;
    if (agent.budget?.brake === "hard_brake") brakes += 1;
    else if (agent.budget?.brake === "soft_warn") warnings += 1;
  }
  return { total: agents.length, tucked, warnings, brakes };
}

export interface OrgTreeNode {
  agent: AgentRow;
  depth: number;
  children: OrgTreeNode[];
  managerCandidates: AgentRow[];
}

function subtreeIds(agents: readonly AgentRow[], rootId: string): Set<string> {
  const excluded = new Set<string>([rootId]);
  const children = new Map<string, string[]>();
  for (const agent of agents) {
    if (!agent.reportsTo) continue;
    const list = children.get(agent.reportsTo) ?? [];
    list.push(agent.id);
    children.set(agent.reportsTo, list);
  }
  const stack = [rootId];
  while (stack.length > 0) {
    const cur = stack.pop()!;
    for (const child of children.get(cur) ?? []) {
      if (!excluded.has(child)) {
        excluded.add(child);
        stack.push(child);
      }
    }
  }
  return excluded;
}

/** Cycle-safe manager -> direct-report hierarchy ordered with `main` first. */
export function buildOrgTree(agents: readonly AgentRow[]): OrgTreeNode[] {
  const byId = new Map(agents.map((a) => [a.id, a]));
  const byParent = new Map<string | null, AgentRow[]>();
  for (const agent of agents) {
    const parentId = agent.reportsTo && agent.reportsTo !== agent.id && byId.has(agent.reportsTo) ? agent.reportsTo : null;
    const list = byParent.get(parentId) ?? [];
    list.push(agent);
    byParent.set(parentId, list);
  }
  const sortAgents = (list: AgentRow[]) =>
    list.sort((a, b) => Number(b.id === "main") - Number(a.id === "main") || a.name.localeCompare(b.name) || a.id.localeCompare(b.id));
  const seen = new Set<string>();
  const build = (parentId: string | null, depth: number): OrgTreeNode[] => {
    const out: OrgTreeNode[] = [];
    for (const agent of sortAgents([...(byParent.get(parentId) ?? [])])) {
      if (seen.has(agent.id)) continue;
      seen.add(agent.id);
      const excluded = subtreeIds(agents, agent.id);
      out.push({
        agent,
        depth,
        children: build(agent.id, depth + 1),
        managerCandidates: sortAgents(agents.filter((c) => !excluded.has(c.id))),
      });
    }
    return out;
  };
  const roots = build(null, 0);
  for (const agent of sortAgents([...agents])) {
    if (seen.has(agent.id)) continue;
    seen.add(agent.id);
    const excluded = subtreeIds(agents, agent.id);
    roots.push({
      agent,
      depth: 0,
      children: build(agent.id, 1),
      managerCandidates: sortAgents(agents.filter((c) => !excluded.has(c.id))),
    });
  }
  return roots;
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

  const row = (room: RoomRow, role: CastRole | null, agent?: AgentRow): HomeRow => {
    const brake = agent?.budget?.brake === "hard_brake";
    const escalated = Boolean(agent?.escalationNote) || Boolean(brake);
    const isIssues = role === null && isIssuesChannel(room);
    const issueSum = isIssues ? issuesChannelSummary(state.issues, gone, space) : null;
    const waiting = isIssues ? issueSum!.needsCount : Math.max(needs.get(room.id) ?? 0, escalated ? 1 : 0);
    const kind = role ? "teammate" : "channel";
    const descendants = agent?.workSummary?.descendants ?? 0;
    const basePreview = isIssues ? issueSum!.preview : roomPreview(room);
    const preview =
      waiting === 0 && descendants > 0 && !room.busy
        ? `${descendants} ${descendants === 1 ? "report" : "reports"}${basePreview ? ` · ${basePreview}` : ""}`
        : basePreview;
    return {
      key: `${kind}:${room.id}`,
      room: room.id,
      name: room.name,
      kind,
      role,
      icon: role ? null : (room.notifications?.icon ?? (isIssues ? ISSUES_CHANNEL_DEFAULT_ICON : null)),
      state: stateOf(room, waiting, agent),
      preview,
      waiting,
      waitingPreview: isIssues
        ? waiting > 0
          ? issueSum!.preview
          : null
        : waiting > 0
          ? shortWaiting(
              agent?.escalationNote ??
                (brake ? "Budget brake reached" : room.ask) ??
                (agent && (agent.pendingApprovals ?? 0) > 0 ? "An approval waits on you" : null),
            )
          : null,
      unread: room.unread,
      lastAt: room.lastAt ?? null,
      space: room.space ?? null,
      agentId: role === "lead" ? "main" : (agent?.id ?? null),
      isIssues,
    };
  };

  const main = all.find((r) => r.id === mainId);
  const teammates: HomeRow[] = [
    ...(main ? [row({ ...main, name: assistantName(state) }, "lead")] : []),
    ...split.agents
      .filter(({ agent }) => isCalmHomeAgent(agent))
      .map(({ room, agent }) => row({ ...room, name: visible(agent.name) }, castRoleFor({ id: agent.id, name: agent.name }), agent)),
  ];
  const channels = split.rooms
    .filter((r) => r.id !== mainId && !isArchived(r) && !isTaskThread(r) && (r.active || r.unread > 0 || (needs.get(r.id) ?? 0) > 0))
    .map((r) => row(r, null));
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

/** The floating dock's two controls. Waiting lives at the top of the list, and only while something waits. */
export const DOCK_ITEMS = [
  { id: "apps", label: "Apps", icon: "grid-outline" as const },
  { id: "search", label: "Search", icon: "search-outline" as const },
] as const;

export type DockItemId = (typeof DOCK_ITEMS)[number]["id"];
