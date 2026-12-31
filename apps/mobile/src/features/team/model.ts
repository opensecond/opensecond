import {
  buildUnifiedList,
  matchesUnifiedQuery,
  type UnifiedListRow,
  type UnifiedProviderLogo,
  type UnifiedRowKind,
  type UnifiedRowStatus,
} from "@opensecond/client-sync/unifiedList";
import type { AgentRow, ChatMsg, OpenSecondState, RoomNotificationIcon, RoomRow, SpaceView } from "@/api";
import type { MirrorMessageSearchHit } from "@/mirror";
import type { TeammateRingSummary } from "./rings";
import { agentsByRoom, visible } from "@/features/approvals/model";
import { assistantName } from "@/features/chat/channels";
import { isArchived, mainRoomOf, roomNeeds, roomNeedsTo, roomPreview } from "@/features/chat/rooms";
import { ISSUES_CHANNEL_DEFAULT_ICON, isIssuesChannel, issuesChannelSummary } from "@/features/chat/issuesChannel";
import { needsRows, needsSummary } from "@/features/needsYou/model";
import type { CastRole } from "@/theme/warm";
import { castRoleFor, type CastState } from "@/ui/cast";
import { orderGroupMembers, selectGroupFaces, type GroupAvatarFace } from "@/ui/groupAvatarModel";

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
  /** Up to 4 ordered agent faces shown inside a group avatar ring. */
  groupFaces?: readonly GroupAvatarFace[];
  /** Full ordered list of member display names for group avatar accessibility labels. */
  groupMemberNames?: readonly string[];
  /** Unified list circle owner ("bot" face, "model" provider mark, or "group" cluster). */
  circleOwner?: "bot" | "model" | "group";
  /** AI provider logo family when `circleOwner === "model"`. */
  circleProvider?: UnifiedProviderLogo | null;
  /** Unified row kind from `@opensecond/client-sync/unifiedList`. */
  unifiedKind?: UnifiedRowKind;
  /** Unified inline status (`needs_you`, `working`, `done`, `idle`). */
  unifiedStatus?: UnifiedRowStatus;
  /** Short project/repo label shown on row bottom metadata line. */
  projectName?: string | null;
  /** Execution device name (e.g. `MacBook`, `Office PC`, `Cloud`). */
  deviceName?: string | null;
  /** Whether the execution device is currently online, when known. */
  deviceOnline?: boolean | null;
  /** Whether the thread runs on the always-on Cloud host. */
  deviceIsCloud?: boolean;
  /** Active git branch name for search and metadata. */
  branch?: string | null;
  /** Whether the thread runs in an isolated git worktree. */
  worktree?: boolean;
  /** Linked pull request number (e.g. `412`), when known. */
  prNumber?: number | null;
  /** Linked pull request state (`open`, `merged`, `closed`), when known. */
  prState?: "open" | "merged" | "closed" | null;
  /** Cumulative lines added in the active workspace diff. */
  diffAdded?: number | null;
  /** Cumulative lines removed in the active workspace diff. */
  diffRemoved?: number | null;
  /** Number of modified files in the active workspace diff. */
  diffFiles?: number | null;
  /** Whether this thread is settled and belongs in the `Finished (N)` fold. */
  settled?: boolean;
  /** Underlying unified list row used for `matchesUnifiedQuery` search matching. */
  unified?: UnifiedListRow;
}

/** Partitioned unified Chats list: pinned Main assistant, active rows, quiet bot fold, and finished thread fold. */
export interface UnifiedHomePartition {
  main: HomeRow | null;
  active: HomeRow[];
  quietBots: HomeRow[];
  finished: HomeRow[];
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

/**
 * Projects rooms and agents via `@opensecond/client-sync/unifiedList`, enriched with mobile-local
 * waiting counts, `# issues` summaries, group avatar clusters, and calm Home supervision rules.
 * Direct 1:1 threads sit alongside bot chats in `active`; idle tucked/quiet bots go to `quietBots`;
 * settled or archived threads go to `finished`.
 */
export function buildUnifiedHomePartition(
  state: OpenSecondState | undefined,
  gone: ReadonlySet<number>,
  space: number | null = null,
  options?: { nowMs?: number; quietDays?: number; workingRoomIds?: ReadonlySet<number> },
): UnifiedHomePartition {
  if (!state) return { main: null, active: [], quietBots: [], finished: [] };
  const rawRooms = state.rooms ?? [];
  const agents = state.agents ?? [];
  const byRoom = agentsByRoom(agents);
  const agentById = new Map(agents.map((a) => [a.id, a]));
  const roomIds = new Set(rawRooms.map((r) => r.id));

  // Synthesize placeholder rows for agents whose DM room is absent from `state.rooms`, matching `splitAgentRooms`.
  const syntheticAgentRooms: RoomRow[] = [];
  for (const [dmId, agent] of byRoom.entries()) {
    if (!roomIds.has(dmId)) {
      syntheticAgentRooms.push({ id: dmId, name: visible(agent.name), unread: 0, needs: 0, busy: false, active: agent.enabled });
    }
  }
  const all = syntheticAgentRooms.length > 0 ? [...rawRooms, ...syntheticAgentRooms] : rawRooms;

  const needsList = roomNeeds(all, needsRows(state, gone), undefined, state.approvals ?? [], agents);
  const total = state.needs ? needsSummary(state, gone).total : null;
  const mainId = mainRoomOf(all, agents);
  const needs = roomNeedsTo(needsList, total, mainId);
  const leadName = assistantName(state);

  const partition = buildUnifiedList({
    rooms: all,
    agents,
    spaceId: null,
    nowMs: options?.nowMs,
    quietDays: options?.quietDays,
    workingRoomIds: options?.workingRoomIds,
  });

  const enrich = (u: UnifiedListRow): HomeRow => {
    const isMain = mainId != null ? u.roomId === mainId : u.roomId === partition.main?.roomId;
    const room = u.room;
    const dmAgent = byRoom.get(u.roomId);
    const agent = isMain ? undefined : (dmAgent ?? (u.circleAgentId ? agentById.get(u.circleAgentId) : undefined));
    const brake = agent?.budget?.brake === "hard_brake";
    const escalated = Boolean(agent?.escalationNote) || Boolean(brake);
    const isBotCircle = isMain || u.circleOwner === "bot";
    const isBotChat = isMain || u.kind === "bot_chat";
    const isIssues = !isBotCircle && u.kind === "channel" && isIssuesChannel(room);
    const issueSpace = room.space ?? space;
    const issueSum = isIssues ? issuesChannelSummary(state.issues, gone, issueSpace) : null;
    const waiting = isIssues ? issueSum!.needsCount : Math.max(needs.get(room.id) ?? 0, u.needs, escalated ? 1 : 0);
    const kind: HomeRow["kind"] = isBotChat ? "teammate" : "channel";
    const role: CastRole | null = isMain
      ? "lead"
      : isBotCircle && u.circleAgentId
        ? castRoleFor({ id: u.circleAgentId, name: agent?.name ?? room.name })
        : null;
    const name = isMain ? leadName : isBotChat && agent ? visible(agent.name) : u.title;
    const orderedGroup =
      !isBotCircle && u.circleOwner === "group"
        ? orderGroupMembers({
            members: room.agents,
            leadAgentId: room.leadAgentId,
            agents,
            assistantName: leadName,
          })
        : null;
    const descendants = agent?.workSummary?.descendants ?? 0;
    const basePreview = isIssues ? issueSum!.preview : (roomPreview(room) ?? u.subtitle);
    const preview =
      waiting === 0 && descendants > 0 && !room.busy
        ? `${descendants} ${descendants === 1 ? "report" : "reports"}${basePreview ? ` · ${basePreview}` : ""}`
        : basePreview;
    const waitingPreview = isIssues
      ? waiting > 0
        ? issueSum!.preview
        : null
      : waiting > 0
        ? shortWaiting(
            agent?.escalationNote ??
              (brake ? "Budget brake reached" : room.ask) ??
              (agent && (agent.pendingApprovals ?? 0) > 0 ? "An approval waits on you" : null),
          )
        : null;
    const derivedState = stateOf(room, waiting, dmAgent);
    const unifiedStatus: UnifiedRowStatus =
      !isIssues && waiting > 0
        ? "needs_you"
        : derivedState === "working" || u.status === "working"
          ? "working"
          : u.settled
            ? "done"
            : "idle";

    return {
      key: `${kind}:${room.id}`,
      room: room.id,
      name,
      kind,
      role,
      icon: isBotChat ? null : (room.notifications?.icon ?? (isIssues ? ISSUES_CHANNEL_DEFAULT_ICON : null)),
      state: unifiedStatus === "working" && derivedState === "idle" ? "working" : derivedState,
      preview,
      waiting,
      waitingPreview,
      unread: room.unread,
      lastAt: u.lastAt ?? null,
      space: room.space ?? null,
      agentId: isMain ? "main" : (u.circleAgentId ?? null),
      isIssues,
      circleOwner: isMain ? "bot" : u.circleOwner,
      circleProvider: isMain ? null : u.circleProvider,
      unifiedKind: u.kind,
      unifiedStatus,
      projectName: u.projectName,
      deviceName: u.deviceName,
      deviceOnline: u.deviceOnline,
      deviceIsCloud: u.deviceIsCloud,
      branch: u.branch,
      worktree: u.worktree,
      prNumber: u.prNumber,
      prState: u.prState,
      diffAdded: u.diffAdded,
      diffRemoved: u.diffRemoved,
      diffFiles: u.diffFiles,
      settled: u.settled,
      unified: { ...u, title: name, status: unifiedStatus, needs: waiting },
      ...(orderedGroup
        ? {
            groupFaces: selectGroupFaces(orderedGroup),
            groupMemberNames: orderedGroup.map((m) => m.name),
          }
        : {}),
    };
  };

  const inSpace = (r: HomeRow) => space === null || r.space === null || r.space === space;
  const allUnified: UnifiedListRow[] = [
    ...(partition.main ? [partition.main] : []),
    ...partition.active,
    ...partition.quietBots,
    ...partition.finished,
  ];
  const quietIdSet = new Set(partition.quietBots.map((u) => u.roomId));
  const finishedIdSet = new Set(partition.finished.map((u) => u.roomId));

  let main: HomeRow | null = null;
  const active: HomeRow[] = [];
  const quietBots: HomeRow[] = [];
  const finished: HomeRow[] = [];

  for (const u of allUnified) {
    const isMain = mainId != null ? u.roomId === mainId : u.roomId === partition.main?.roomId;
    const enriched = enrich(u);

    if (isMain) {
      main = enriched;
      continue;
    }

    if (!inSpace(enriched)) continue;

    const dmAgent = byRoom.get(u.roomId);
    const isThread = u.kind === "direct_thread" || u.kind === "bot_thread";

    if (u.kind === "channel" && !isThread) {
      if (isArchived(u.room)) continue;
      if (!u.room.active && enriched.unread <= 0 && enriched.waiting <= 0 && !u.settled) continue;
    }

    if (
      finishedIdSet.has(u.roomId) ||
      ((u.settled || (isThread && isArchived(u.room))) && enriched.unifiedStatus !== "needs_you" && enriched.unifiedStatus !== "working")
    ) {
      finished.push(enriched);
      continue;
    }

    if (u.kind === "bot_chat") {
      const hasAttention = enriched.waiting > 0 || enriched.unread > 0 || enriched.unifiedStatus === "working";
      const tucked = dmAgent?.surface === "team_drawer" || dmAgent?.visibilityMode === "team_drawer";
      if (!hasAttention && tucked) {
        quietBots.push(enriched);
        continue;
      }
      if (!hasAttention && quietIdSet.has(u.roomId)) {
        // Keep `home_direct` bots visible when timestamps are simply absent (not genuinely stale).
        const noTimestamp = !u.lastAt && !dmAgent?.lastActiveAt;
        if (dmAgent?.surface === "home_direct" && noTimestamp && dmAgent.enabled) {
          active.push(enriched);
        } else {
          quietBots.push(enriched);
        }
        continue;
      }
    }

    active.push(enriched);
  }

  return { main, active, quietBots, finished };
}

/** The rows the home list shows, for `space` (null: every Space), teammates first. */
export function homeRows(state: OpenSecondState | undefined, gone: ReadonlySet<number>, space: number | null = null): HomeRow[] {
  const partition = buildUnifiedHomePartition(state, gone, space);
  return [...(partition.main ? [partition.main] : []), ...partition.active];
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

/** The rows whose name, last line, waiting line, or unified metadata has every word of `query` in it; all of them for none. */
export function searchRows(rows: readonly HomeRow[], query: string): HomeRow[] {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  if (words.length === 0) return [...rows];
  return rows.filter((r) => {
    const pr = r.prNumber != null ? `#${r.prNumber} ${r.prNumber}` : "";
    const text =
      `${r.name} ${r.preview ?? ""} ${r.waitingPreview ?? ""} ${r.projectName ?? ""} ${r.deviceName ?? ""} ${r.branch ?? ""} ${pr}`.toLowerCase();
    return words.every((w) => text.includes(w));
  });
}

/** The floating dock's two controls. Waiting lives at the top of the list, and only while something waits. */
export const DOCK_ITEMS = [
  { id: "apps", label: "Apps", icon: "grid-outline" as const },
  { id: "search", label: "Search", icon: "search-outline" as const },
] as const;

export type DockItemId = (typeof DOCK_ITEMS)[number]["id"];

/** Whether a row represents the owner's singleton main assistant room. */
export function isMainRow(row: Pick<HomeRow, "agentId" | "role" | "room">, mainRoomId?: number): boolean {
  return row.agentId === "main" || row.role === "lead" || (mainRoomId != null && row.room === mainRoomId);
}

/** Attention indicator for one chat row (`# issues` summarizes other rows, so its waiting count does not double-count). */
export type RowAttention = { kind: "waiting"; count: number } | { kind: "unread"; count: number } | null;

export function rowAttention(row: Pick<HomeRow, "isIssues" | "waiting" | "unread">, muted = false): RowAttention {
  if (!row.isIssues && row.waiting > 0) return { kind: "waiting", count: row.waiting };
  if (!muted && row.unread > 0) return { kind: "unread", count: row.unread };
  return null;
}

export interface ChatCountsSummary {
  /** Number of non-main chats with something waiting or unread (matching rows and Space chips). */
  chatsBadge: number;
  /** Non-main attention counts keyed by Space id. */
  bySpace: Map<number, number>;
  /** Main assistant waiting questions count. */
  mainWaiting: number;
  /** Main assistant unread message count (0 when muted). */
  mainUnread: number;
}

/** Computes Chats tab badge, per-Space chip counts, and main-agent shortcut badge from one source of truth. */
export function chatCountsSummary(params: {
  allRows: readonly HomeRow[];
  spaces: readonly Pick<SpaceView, "id">[];
  mainRoomId?: number;
  mainRing?: Pick<TeammateRingSummary, "needsCount"> | null;
  mutedRooms?: ReadonlySet<number>;
}): ChatCountsSummary {
  const { allRows, spaces, mainRoomId, mainRing, mutedRooms } = params;
  const bySpace = new Map<number, number>();
  for (const s of spaces) bySpace.set(s.id, 0);
  let chatsBadge = 0;
  let mainRow: HomeRow | undefined;

  for (const row of allRows) {
    if (isMainRow(row, mainRoomId)) {
      mainRow = row;
      continue;
    }
    const attn = rowAttention(row, mutedRooms?.has(row.room) ?? false);
    if (!attn) continue;
    chatsBadge += 1;
    if (row.space != null) {
      bySpace.set(row.space, (bySpace.get(row.space) ?? 0) + 1);
    }
  }

  const mainWaiting = Math.max(mainRow?.waiting ?? 0, mainRing?.needsCount ?? 0);
  const mainUnread = mainRow && !(mutedRooms?.has(mainRow.room) ?? false) ? mainRow.unread : 0;
  return { chatsBadge, bySpace, mainWaiting, mainUnread };
}

/** Normalized lowercase chat names that appear more than once, so Space tags appear only when needed to tell chats apart. */
export function duplicateChatNames(rows: readonly HomeRow[]): Set<string> {
  const counts = new Map<string, number>();
  for (const row of rows) {
    const key = row.name.trim().toLowerCase();
    counts.set(key, (counts.get(key) ?? 0) + 1);
  }
  const dupes = new Set<string>();
  for (const [key, count] of counts) {
    if (count > 1) dupes.add(key);
  }
  return dupes;
}

/** Sorts chat rows newest-first by `lastAt`, keeping missing timestamps last and preserving order on ties. */
export function sortChatsByRecency(rows: readonly HomeRow[]): HomeRow[] {
  return rows
    .map((row, index) => {
      const parsed = row.lastAt ? Date.parse(row.lastAt) : Number.NaN;
      return { row, index, at: Number.isFinite(parsed) ? parsed : -1 };
    })
    .sort((a, b) => b.at - a.at || a.index - b.index)
    .map((entry) => entry.row);
}

/** Formats a message hit snippet around the matched query term. */
export function formatSearchSnippet(text: string, query: string, mine: boolean): string {
  const clean = text.replace(/\s+/g, " ").trim();
  const q = query.trim().toLowerCase();
  const idx = q ? clean.toLowerCase().indexOf(q) : -1;
  let snippet = clean;
  if (idx > 26) {
    const spaceIdx = clean.indexOf(" ", idx - 20);
    const start = spaceIdx >= 0 && spaceIdx < idx ? spaceIdx + 1 : idx;
    snippet = `…${clean.slice(start)}`;
  }
  return mine ? `You: ${snippet}` : snippet;
}

/** Splits `text` into matched and unmatched segments for case-insensitive highlighting. */
export function splitHighlight(text: string, query: string): { text: string; match: boolean }[] {
  const q = query.trim();
  if (!q) return [{ text, match: false }];
  const lowerText = text.toLowerCase();
  const lowerQuery = q.toLowerCase();
  const parts: { text: string; match: boolean }[] = [];
  let cursor = 0;
  while (cursor < text.length) {
    const idx = lowerText.indexOf(lowerQuery, cursor);
    if (idx < 0) {
      parts.push({ text: text.slice(cursor), match: false });
      break;
    }
    if (idx > cursor) parts.push({ text: text.slice(cursor, idx), match: false });
    parts.push({ text: text.slice(idx, idx + q.length), match: true });
    cursor = idx + q.length;
  }
  return parts.length > 0 ? parts : [{ text, match: false }];
}

export interface ChatListEntry {
  row: HomeRow;
  matchedName: boolean;
  matchedSnippet: string | null;
  matchedMessageId: number | null;
}

export interface ChatListResult {
  entries: ChatListEntry[];
  otherSpacesCount: number;
}

function matchesName(name: string, trimmedLower: string, words: readonly string[]): boolean {
  const lower = name.toLowerCase();
  if (lower.includes(trimmedLower)) return true;
  return words.length > 0 && words.every((w) => lower.includes(w));
}

function matchEntry(
  row: HomeRow,
  trimmed: string,
  lowerQuery: string,
  words: readonly string[],
  chatMessages?: Readonly<Record<number, readonly ChatMsg[] | undefined>>,
  mirrorHits?: ReadonlyMap<number, MirrorMessageSearchHit>,
): ChatListEntry | null {
  if (matchesName(row.name, lowerQuery, words)) {
    return { row, matchedName: true, matchedSnippet: null, matchedMessageId: null };
  }
  const held = chatMessages?.[row.room];
  if (held) {
    for (let i = held.length - 1; i >= 0; i -= 1) {
      const msg = held[i];
      if (!msg || msg.event || !msg.text) continue;
      if (msg.text.toLowerCase().includes(lowerQuery)) {
        return {
          row,
          matchedName: false,
          matchedSnippet: formatSearchSnippet(msg.text, trimmed, msg.mine === true),
          matchedMessageId: msg.id > 0 ? msg.id : null,
        };
      }
    }
  }
  const hit = mirrorHits?.get(row.room);
  if (hit && hit.text.toLowerCase().includes(lowerQuery)) {
    return {
      row,
      matchedName: false,
      matchedSnippet: formatSearchSnippet(hit.text, trimmed, hit.mine),
      matchedMessageId: hit.messageId > 0 ? hit.messageId : null,
    };
  }
  if (row.waitingPreview && row.waitingPreview.toLowerCase().includes(lowerQuery)) {
    return {
      row,
      matchedName: false,
      matchedSnippet: formatSearchSnippet(row.waitingPreview, trimmed, false),
      matchedMessageId: null,
    };
  }
  if (row.preview && row.preview.toLowerCase().includes(lowerQuery)) {
    return {
      row,
      matchedName: false,
      matchedSnippet: formatSearchSnippet(row.preview, trimmed, false),
      matchedMessageId: null,
    };
  }
  // Match deviceName, projectName, branch, #PR, agent id, and provider family via shared helper.
  if (row.unified && matchesUnifiedQuery(row.unified, trimmed)) {
    return {
      row,
      matchedName: false,
      matchedSnippet: null,
      matchedMessageId: null,
    };
  }
  const metaHaystack = [row.projectName, row.deviceName, row.branch, row.prNumber != null ? `#${row.prNumber}` : null, row.circleProvider]
    .filter((v): v is string => Boolean(v))
    .join(" ")
    .toLowerCase();
  if (metaHaystack && words.length > 0 && words.every((w) => metaHaystack.includes(w) || row.name.toLowerCase().includes(w))) {
    return {
      row,
      matchedName: false,
      matchedSnippet: null,
      matchedMessageId: null,
    };
  }
  return null;
}

/**
 * Builds the Chats list for the active Space filter and live search query:
 * - Empty query excludes the main assistant (it lives in the center shortcut) and orders by recency.
 * - Non-empty query includes the main assistant too, respects the active Space chip for other chats,
 *   ranks name hits above message hits, and reports how many matches exist in other Spaces when empty.
 */
export function buildChatList(params: {
  allRows: readonly HomeRow[];
  space: number | null;
  query: string;
  mainRoomId?: number;
  chatMessages?: Readonly<Record<number, readonly ChatMsg[] | undefined>>;
  mirrorHits?: ReadonlyMap<number, MirrorMessageSearchHit>;
}): ChatListResult {
  const { allRows, space, query, mainRoomId, chatMessages, mirrorHits } = params;
  const trimmed = query.trim();
  const inSpace = (row: HomeRow) => space === null || row.space === null || row.space === space;

  if (trimmed === "") {
    const filtered = sortChatsByRecency(allRows.filter((row) => !isMainRow(row, mainRoomId) && inSpace(row)));
    return {
      entries: filtered.map((row) => ({ row, matchedName: false, matchedSnippet: null, matchedMessageId: null })),
      otherSpacesCount: 0,
    };
  }

  const lowerQuery = trimmed.toLowerCase();
  const words = lowerQuery.split(/\s+/).filter(Boolean);
  const candidates = allRows.filter((row) => isMainRow(row, mainRoomId) || inSpace(row));
  const matched: { entry: ChatListEntry; at: number; isMain: boolean }[] = [];

  for (const row of candidates) {
    const entry = matchEntry(row, trimmed, lowerQuery, words, chatMessages, mirrorHits);
    if (!entry) continue;
    const parsed = row.lastAt ? Date.parse(row.lastAt) : Number.NaN;
    matched.push({
      entry,
      at: Number.isFinite(parsed) ? parsed : -1,
      isMain: isMainRow(row, mainRoomId),
    });
  }

  matched.sort((a, b) => Number(b.entry.matchedName) - Number(a.entry.matchedName) || Number(b.isMain) - Number(a.isMain) || b.at - a.at);
  const entries = matched.map((m) => m.entry);
  if (entries.length === 0 && space !== null) {
    const acrossAll = buildChatList({ allRows, space: null, query, mainRoomId, chatMessages, mirrorHits });
    return { entries, otherSpacesCount: acrossAll.entries.length };
  }
  return { entries, otherSpacesCount: 0 };
}
