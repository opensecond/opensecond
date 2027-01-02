import type { ViewStyle } from "react-native";
import type { AgentRow, Approval, ChatMsg, Live, LiveActivityGroup, LiveStep, LiveSubagent, ScopeAgent } from "@/api";
import { waitsOnYou } from "@/features/approvals/model";
import { OWN_LIVE_KEY, liveAgentKey } from "@/state/live";
import type { CastRole } from "@/theme";
import type { Palette } from "@/theme/colors";
import type { RadiusScale } from "@/theme/tokens";
import { CAST_COLORS } from "@/theme/warm";
import type { IconName } from "@/ui/Icon";

/** The owner's primary assistant id. */
export const MAIN_AGENT_ID = "main";

/** The space after your turn: generous, so each exchange reads as one. */
export const USER_TURN_GAP = 40;

/** Lightweight Core thinking indicator phase (mirrors server turn states without bot-icon imports). */
export type CoreThinkingPhase = "thinking" | "typing" | "done";

/** Your bubble: r22 (the house bubble radius), at most 70% of the column, 14.5/22 words. */
export function userBubbleSurface(colors: Pick<Palette, "bubbleMine">, radius: Pick<RadiusScale, "bubble">): ViewStyle {
  return {
    backgroundColor: colors.bubbleMine,
    borderRadius: radius.bubble,
    paddingHorizontal: 16,
    paddingVertical: 10,
  };
}

/** "1m 4s": seconds under a minute, minutes and seconds under an hour, then hours and minutes. */
export function formatWorkedFor(ms: number): string {
  const total = Math.max(1, Math.round(ms / 1000));
  if (total < 60) return `${total}s`;
  const minutes = Math.floor(total / 60);
  const seconds = total % 60;
  if (minutes < 60) return seconds > 0 ? `${minutes}m ${seconds}s` : `${minutes}m`;
  const hours = Math.floor(minutes / 60);
  const rest = minutes % 60;
  return rest > 0 ? `${hours}h ${rest}m` : `${hours}h`;
}

/** The recap's words: "Worked for 1m 4s", or the step count when the time is not known. */
export function recapLabel(workedMs: number | null | undefined, steps: number): string {
  if (typeof workedMs === "number" && workedMs > 0) return `Worked for ${formatWorkedFor(workedMs)}`;
  return `Worked through ${steps} ${steps === 1 ? "step" : "steps"}`;
}

/** How long the reply at `index` took: from your turn before it to the reply. Only for replies with a trace. */
export function workedDurationMs(chat: readonly ChatMsg[], index: number): number | null {
  const reply = chat[index];
  if (!reply || reply.mine || reply.event || !reply.trace) return null;
  const end = reply.at ? Date.parse(reply.at) : Number.NaN;
  if (Number.isNaN(end)) return null;
  for (let i = index - 1; i >= 0; i -= 1) {
    const prev = chat[i]!;
    if (prev.event) continue;
    if (!prev.mine) return null;
    const start = prev.at ? Date.parse(prev.at) : Number.NaN;
    return Number.isNaN(start) || end <= start ? null : end - start;
  }
  return null;
}

const GENERIC = new Set(["", "working", "working…", "working...", "thinking", "thinking…", "thinking..."]);

function stripEllipsis(value: string | null | undefined): string {
  return (value?.trim() ?? "").replace(/(?:…|\.\.\.)$/, "").trim();
}

function concrete(value: string | null | undefined): string | null {
  const word = stripEllipsis(value);
  return GENERIC.has(word.toLowerCase()) ? null : word;
}

function latestConcrete(values: readonly (string | null | undefined)[]): string | null {
  for (let i = values.length - 1; i >= 0; i -= 1) {
    const word = concrete(values[i]);
    if (word) return word;
  }
  return null;
}

/** Plain status word shown while a turn runs. */
export function phaseWord(
  doing: string | null | undefined,
  thinkingHeading: string | null | undefined,
  steps: readonly Pick<LiveStep, "kind" | "label">[] = [],
  groups: readonly Pick<LiveActivityGroup, "summary">[] = [],
): string {
  return (
    concrete(thinkingHeading) ??
    concrete(doing) ??
    latestConcrete(steps.filter((s) => s.kind !== "thinking").map((s) => s.label)) ??
    latestConcrete(groups.map((g) => g.summary)) ??
    "Thinking"
  );
}

export const HELPER_GLYPHS = [
  "sparkles-outline",
  "sunny-outline",
  "flame-outline",
  "bulb-outline",
  "heart",
  "flag",
] as const satisfies readonly IconName[];
export type HelperGlyph = (typeof HELPER_GLYPHS)[number];

/** A helper's identity (hue 1–6 and glyph), stable per id. */
export function helperIdentity(id: string): { hue: 1 | 2 | 3 | 4 | 5 | 6; glyph: HelperGlyph } {
  let h = 0;
  for (let i = 0; i < id.length; i += 1) h = (h * 31 + id.charCodeAt(i)) >>> 0;
  return { hue: ((h % 6) + 1) as 1 | 2 | 3 | 4 | 5 | 6, glyph: HELPER_GLYPHS[Math.floor(h / 6) % HELPER_GLYPHS.length]! };
}

export function helperHueColor(
  colors: Pick<Palette, "agentHue1" | "agentHue2" | "agentHue3" | "agentHue4" | "agentHue5" | "agentHue6">,
  hue: number,
): string {
  const list = [colors.agentHue1, colors.agentHue2, colors.agentHue3, colors.agentHue4, colors.agentHue5, colors.agentHue6];
  return list[(hue - 1) % 6]!;
}

/** The plain word beside a helper chip. */
export function helperStatusWord(status: LiveSubagent["status"]): string {
  if (status === "done") return "finished";
  if (status === "failed") return "stopped";
  return "working";
}

const REVIEW_KINDS = new Set(["payment", "credential", "secret", "account_security"]);

/** Money, credentials, account security and files open the full request instead of deciding from the card. */
export function approvalNeedsFullReview(approval: Pick<Approval, "kind" | "amountCents" | "files">): boolean {
  if (REVIEW_KINDS.has(approval.kind)) return true;
  if (typeof approval.amountCents === "number" && approval.amountCents > 0) return true;
  return Boolean(approval.files && approval.files.length > 0);
}

/** The oldest request waiting on you that asks in this room (an agent's room, else the main room). */
export function roomApprovalAsk(
  approvals: readonly Approval[] | null | undefined,
  agents: readonly Pick<AgentRow, "id" | "room">[] | null | undefined,
  room: number,
  mainRoom: number | undefined,
): Approval | undefined {
  return (approvals ?? [])
    .filter((a) => a.state === "pending" && waitsOnYou(a))
    .filter((a) => (agents?.find((ag) => ag.id === a.agent)?.room ?? mainRoom) === room)
    .sort((a, b) => a.createdAt.localeCompare(b.createdAt))[0];
}

export interface LiveAgentLabel {
  id: string;
  name: string;
  assistant: boolean;
}

export interface LiveAgentNames {
  assistant: string;
  ownAgent?: string | null;
  agents?: readonly AgentRow[] | null;
  roster?: readonly Pick<ScopeAgent, "agent" | "name">[] | null;
}

/** Resolves the live turn speaker label from room & state metadata. */
export function liveAgentLabel(live: Pick<Live, "agentId" | "agentName"> | null | undefined, names: LiveAgentNames): LiveAgentLabel {
  const key = liveAgentKey(live);
  const id = key === OWN_LIVE_KEY ? names.ownAgent?.trim() || MAIN_AGENT_ID : key;
  if (id === MAIN_AGENT_ID) return { id, name: names.assistant, assistant: true };
  const fromRoster = names.roster?.find((r) => r.agent === id)?.name?.trim();
  const name = live?.agentName?.trim() || fromRoster || names.agents?.find((a) => a.id === id)?.name?.trim() || id;
  return { id, name, assistant: false };
}

export function workingRosterIds(active: Iterable<string>, ownAgent: string | null | undefined): Set<string> {
  const own = ownAgent?.trim() || MAIN_AGENT_ID;
  return new Set([...active].map((key) => (key === OWN_LIVE_KEY ? own : key)));
}

export function workingAgentsAnywhere(rooms: readonly { working?: readonly string[] | null }[] | null | undefined): Set<string> {
  const out = new Set<string>();
  for (const room of rooms ?? []) for (const id of room.working ?? []) out.add(id);
  return out;
}

/** Core accent palette for thinking-sheet dots & neutral badges without bot-icon imports. */
export function coreRoleTint(
  role: CastRole,
  scheme: "light" | "dark",
): {
  readonly dot: string;
  readonly badgeBg: string;
  readonly badgeLine: string;
} {
  const dot = CAST_COLORS[scheme][role] ?? CAST_COLORS[scheme].lead;
  return {
    dot,
    badgeBg: scheme === "dark" ? `${dot}26` : `${dot}33`,
    badgeLine: scheme === "dark" ? `${dot}40` : `${dot}55`,
  };
}
