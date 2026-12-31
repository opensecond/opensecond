import type { AgentRow, RoomRow } from "@opensecond/api-types";

export type UnifiedProviderLogo = "claude" | "openai" | "gemini" | "openrouter" | "ollama" | "generic";
export type UnifiedRowStatus = "needs_you" | "working" | "done" | "idle";
export type UnifiedRowKind = "direct_thread" | "bot_chat" | "bot_thread" | "channel";

export interface UnifiedListRow {
  roomId: number;
  room: RoomRow;
  kind: UnifiedRowKind;
  /** Who appears in the left circle: bot face if `circleAgentId` is set, else AI `circleProvider` logo, else group avatar. */
  circleOwner: "bot" | "model" | "group";
  circleAgentId: string | null;
  circleProvider: UnifiedProviderLogo | null;
  title: string;
  status: UnifiedRowStatus;
  /** For `needs_you`, prefers `room.ask`; when `working`, prefers `room.doing`; otherwise `room.last`. */
  subtitle: string | null;
  projectName: string | null;
  deviceName: string | null;
  deviceOnline: boolean | null;
  deviceIsCloud: boolean;
  branch: string | null;
  worktree: boolean;
  prNumber: number | null;
  prState: "open" | "merged" | "closed" | null;
  diffAdded: number | null;
  diffRemoved: number | null;
  diffFiles: number | null;
  lastAt: string | null;
  unread: number;
  needs: number;
  settled: boolean;
  spaceId: number | null;
}

export interface UnifiedListPartition {
  /** Main pinned room (OpenSecond, roomId === 1), if present. */
  main: UnifiedListRow | null;
  /** Active unified rows (direct 1:1 threads + active bot chats + channels), sorted by attention & recency. */
  active: UnifiedListRow[];
  /** Quiet bots folded into `[faces] N more bots` (idle > quietDays & no unread/needs/working). */
  quietBots: UnifiedListRow[];
  /** Settled/resolved threads folded into `Finished (N)`. */
  finished: UnifiedListRow[];
}

export interface UnifiedListOptions {
  rooms: readonly RoomRow[];
  agents: readonly AgentRow[];
  /** `null` means All Spaces; otherwise filter to that Space id. */
  spaceId: number | null;
  /** Optional search query (matches title, subtitle/ask, projectName, deviceName, branch, agent name, #PR). */
  query?: string;
  /** Current timestamp ms (default `Date.now()`). */
  nowMs?: number;
  /** Inactivity days before an idle bot DM folds into `quietBots` (default `7`). */
  quietDays?: number;
  /** Optional live working room IDs override (from client-live). */
  workingRoomIds?: ReadonlySet<number>;
}

const DEFAULT_QUIET_DAYS = 7;
const MS_PER_DAY = 24 * 60 * 60 * 1000;
const MAIN_ROOM_ID = 1;

function trimToNull(value: string | null | undefined): string | null {
  if (typeof value !== "string") return null;
  const trimmed = value.trim();
  return trimmed.length > 0 ? trimmed : null;
}

function finiteNumberOrNull(value: number | null | undefined): number | null {
  return typeof value === "number" && Number.isFinite(value) ? value : null;
}

function finiteNumberOrZero(value: number | null | undefined): number {
  return typeof value === "number" && Number.isFinite(value) ? value : 0;
}

function normalizePrState(raw: string | null | undefined): "open" | "merged" | "closed" | null {
  const normalized = trimToNull(raw)?.toLowerCase();
  if (normalized === "open" || normalized === "merged" || normalized === "closed") return normalized;
  return null;
}

/** Normalizes a raw AI provider driver string into a canonical {@link UnifiedProviderLogo}. */
export function normalizeProviderLogo(raw: string | null | undefined): UnifiedProviderLogo | null {
  const normalized = trimToNull(raw)?.toLowerCase();
  if (!normalized) return null;
  if (normalized.includes("claude") || normalized.includes("anthropic")) return "claude";
  if (normalized.includes("openai") || normalized.includes("codex") || normalized.includes("chatgpt") || normalized === "gpt") {
    return "openai";
  }
  if (normalized.includes("gemini") || normalized.includes("google") || normalized.includes("vertex")) return "gemini";
  if (normalized.includes("openrouter")) return "openrouter";
  if (normalized.includes("ollama") || normalized === "local") return "ollama";
  return "generic";
}

/** Formats the compact location line shown under unified list rows (e.g. `"calico-billing · MacBook"` or `"Cloud"`). */
export function formatLocationLine(row: Pick<UnifiedListRow, "projectName" | "deviceName" | "deviceIsCloud">): string | null {
  const project = trimToNull(row.projectName);
  const device = trimToNull(row.deviceName) ?? (row.deviceIsCloud ? "Cloud" : null);
  if (project && device) return `${project} · ${device}`;
  if (project) return project;
  if (device) return device;
  return null;
}

/** Returns true when a unified list row matches the case-insensitive search query. */
export function matchesUnifiedQuery(row: UnifiedListRow, query: string): boolean {
  const needle = query.trim().toLowerCase();
  if (needle.length === 0) return true;

  if (row.title.toLowerCase().includes(needle)) return true;
  if (row.subtitle?.toLowerCase().includes(needle)) return true;
  if (row.room.ask?.toLowerCase().includes(needle)) return true;
  if (row.room.last?.toLowerCase().includes(needle)) return true;
  if (row.projectName?.toLowerCase().includes(needle)) return true;
  if (row.deviceName?.toLowerCase().includes(needle)) return true;
  if (row.branch?.toLowerCase().includes(needle)) return true;
  if (row.circleAgentId?.toLowerCase().includes(needle)) return true;
  if (row.circleProvider?.toLowerCase().includes(needle)) return true;

  if (row.prNumber !== null) {
    const prDigits = String(row.prNumber);
    if (prDigits.includes(needle) || `#${prDigits}`.includes(needle)) return true;
  }

  return false;
}

function deriveStatus(room: RoomRow, workingRoomIds?: ReadonlySet<number>): UnifiedRowStatus {
  const needs = finiteNumberOrZero(room.needs);
  if (needs > 0 || trimToNull(room.ask) !== null) return "needs_you";
  if (room.busy || (room.working?.length ?? 0) > 0 || workingRoomIds?.has(room.id) === true) return "working";
  if (room.settled) return "done";
  return "idle";
}

function deriveSubtitle(room: RoomRow, status: UnifiedRowStatus): string | null {
  if (status === "needs_you") return trimToNull(room.ask) ?? trimToNull(room.last);
  if (status === "working") return trimToNull(room.doing) ?? trimToNull(room.last);
  return trimToNull(room.last);
}

function parseTimestampMs(raw: string | null | undefined): number {
  const trimmed = trimToNull(raw);
  if (!trimmed) return Number.NEGATIVE_INFINITY;
  const ms = Date.parse(trimmed);
  return Number.isFinite(ms) ? ms : Number.NEGATIVE_INFINITY;
}

function isOlderThanDays(raw: string | null | undefined, nowMs: number, quietDays: number): boolean {
  const ms = parseTimestampMs(raw);
  if (ms === Number.NEGATIVE_INFINITY) return true;
  return nowMs - ms > quietDays * MS_PER_DAY;
}

function attentionRank(status: UnifiedRowStatus): number {
  if (status === "needs_you") return 0;
  if (status === "working") return 1;
  return 2;
}

function compareActiveRows(a: UnifiedListRow, b: UnifiedListRow): number {
  const rankDiff = attentionRank(a.status) - attentionRank(b.status);
  if (rankDiff !== 0) return rankDiff;
  return compareByRecencyThenTitle(a, b);
}

function compareByRecencyThenTitle(a: UnifiedListRow, b: UnifiedListRow): number {
  const aMs = parseTimestampMs(a.lastAt);
  const bMs = parseTimestampMs(b.lastAt);
  if (aMs !== bMs) return bMs > aMs ? 1 : -1;
  const titleDiff = a.title.localeCompare(b.title);
  if (titleDiff !== 0) return titleDiff;
  return a.roomId - b.roomId;
}

function buildAgentIndexes(agents: readonly AgentRow[]): {
  agentById: Map<string, AgentRow>;
  dmAgentByRoomId: Map<number, AgentRow>;
} {
  const agentById = new Map<string, AgentRow>();
  const dmAgentByRoomId = new Map<number, AgentRow>();

  // Prefer explicit `dmRoomId`; only fall back to legacy `agent.room` when an agent has no `dmRoomId`.
  for (const agent of agents) {
    agentById.set(agent.id, agent);
    const dmRoomId = finiteNumberOrNull(agent.dmRoomId);
    if (dmRoomId !== null && !dmAgentByRoomId.has(dmRoomId)) {
      dmAgentByRoomId.set(dmRoomId, agent);
    }
  }
  for (const agent of agents) {
    if (finiteNumberOrNull(agent.dmRoomId) !== null) continue;
    const legacyRoom = finiteNumberOrNull(agent.room);
    if (legacyRoom !== null && !dmAgentByRoomId.has(legacyRoom)) {
      dmAgentByRoomId.set(legacyRoom, agent);
    }
  }

  return { agentById, dmAgentByRoomId };
}

function classifyRoom(
  room: RoomRow,
  dmAgent: AgentRow | null,
): {
  kind: UnifiedRowKind;
  circleOwner: "bot" | "model" | "group";
  circleAgentId: string | null;
  circleProvider: UnifiedProviderLogo | null;
} {
  if (dmAgent !== null && room.id !== MAIN_ROOM_ID) {
    return {
      kind: "bot_chat",
      circleOwner: "bot",
      circleAgentId: dmAgent.id,
      circleProvider: null,
    };
  }

  const assignedAgentId = trimToNull(room.assignedAgentId);
  const hasAssignedBot = assignedAgentId !== null && assignedAgentId !== "main";
  const isBounded = room.task != null || room.kind === "bounded";

  if (isBounded) {
    if (hasAssignedBot) {
      return {
        kind: "bot_thread",
        circleOwner: "bot",
        circleAgentId: assignedAgentId,
        circleProvider: null,
      };
    }
    return {
      kind: "direct_thread",
      circleOwner: "model",
      circleAgentId: null,
      circleProvider: normalizeProviderLogo(room.providerDriver) ?? "claude",
    };
  }

  if (hasAssignedBot) {
    return {
      kind: "channel",
      circleOwner: "bot",
      circleAgentId: assignedAgentId,
      circleProvider: null,
    };
  }

  return {
    kind: "channel",
    circleOwner: "group",
    circleAgentId: null,
    circleProvider: null,
  };
}

/** Projects rooms and agents into the unified, partitioned home list view-model. */
export function buildUnifiedList(options: UnifiedListOptions): UnifiedListPartition {
  const { rooms, agents, spaceId, query = "", nowMs = Date.now(), quietDays = DEFAULT_QUIET_DAYS, workingRoomIds } = options;
  const trimmedQuery = query.trim();
  const normalizedQuery = trimmedQuery.toLowerCase();
  const isSearching = trimmedQuery.length > 0;

  const { agentById, dmAgentByRoomId } = buildAgentIndexes(agents);

  let main: UnifiedListRow | null = null;
  const active: UnifiedListRow[] = [];
  const quietBots: UnifiedListRow[] = [];
  const finished: UnifiedListRow[] = [];

  for (const room of rooms) {
    const dmAgent = dmAgentByRoomId.get(room.id) ?? null;

    if (spaceId !== null) {
      const roomSpace = finiteNumberOrNull(room.space) ?? 1;
      const agentInSpace = dmAgent !== null && finiteNumberOrNull(dmAgent.homeSpace) === spaceId;
      if (roomSpace !== spaceId && !agentInSpace) continue;
    }

    const identity = classifyRoom(room, dmAgent);
    const status = deriveStatus(room, workingRoomIds);
    const unread = finiteNumberOrZero(room.unread);
    const needs = finiteNumberOrZero(room.needs);
    const settled = Boolean(room.settled);
    const title = trimToNull(room.name) ?? (dmAgent ? (trimToNull(dmAgent.name) ?? dmAgent.id) : "");

    const row: UnifiedListRow = {
      roomId: room.id,
      room,
      kind: identity.kind,
      circleOwner: identity.circleOwner,
      circleAgentId: identity.circleAgentId,
      circleProvider: identity.circleProvider,
      title,
      status,
      subtitle: deriveSubtitle(room, status),
      projectName: trimToNull(room.projectName),
      deviceName: trimToNull(room.deviceName),
      deviceOnline: typeof room.deviceOnline === "boolean" ? room.deviceOnline : null,
      deviceIsCloud: Boolean(room.deviceIsCloud),
      branch: trimToNull(room.branch),
      worktree: Boolean(room.worktree),
      prNumber: finiteNumberOrNull(room.prNumber),
      prState: normalizePrState(room.prState),
      diffAdded: finiteNumberOrNull(room.diffAdded),
      diffRemoved: finiteNumberOrNull(room.diffRemoved),
      diffFiles: finiteNumberOrNull(room.diffFiles),
      lastAt: trimToNull(room.lastAt),
      unread,
      needs,
      settled,
      spaceId: finiteNumberOrNull(room.space),
    };

    if (isSearching) {
      const linkedAgent = row.circleAgentId !== null ? agentById.get(row.circleAgentId) : undefined;
      const agentNameMatches = linkedAgent !== undefined && linkedAgent.name.toLowerCase().includes(normalizedQuery);
      if (!matchesUnifiedQuery(row, trimmedQuery) && !agentNameMatches) continue;
    }

    if (room.id === MAIN_ROOM_ID) {
      main = row;
      continue;
    }

    const isThreadKind = row.kind === "direct_thread" || row.kind === "bot_thread";
    const isFinished = row.settled || (isThreadKind && room.status === "archived");
    if (isFinished && row.status !== "needs_you" && row.status !== "working") {
      finished.push(row);
      continue;
    }

    if (row.kind === "bot_chat" && row.status === "idle" && row.unread === 0 && row.needs === 0 && room.starred !== true) {
      const tuckedInDrawer = dmAgent?.visibilityMode === "team_drawer";
      const inactiveTooLong = isOlderThanDays(dmAgent?.lastActiveAt ?? room.lastAt, nowMs, quietDays);
      if (tuckedInDrawer || inactiveTooLong) {
        if (isSearching) {
          active.push(row);
        } else {
          quietBots.push(row);
        }
        continue;
      }
    }

    active.push(row);
  }

  active.sort(compareActiveRows);
  quietBots.sort(compareByRecencyThenTitle);
  finished.sort(compareByRecencyThenTitle);

  return { main, active, quietBots, finished };
}
