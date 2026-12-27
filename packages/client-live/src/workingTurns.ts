import type { Live, LiveActivityGroup, LiveStep, LiveSubagent, LiveTypingState, ThinkingStep } from "@opensecond/api-types";
import { LIVE_STEP_KIND } from "@opensecond/client-api";

/** Avoids flicker on instant cache/ack replies before showing the typing bubble. */
export const TYPING_DEBOUNCE_MS = 150;

/** Shows a plain muted tool hint line beneath the typing dots after this delay. */
export const TOOL_HINT_DELAY_MS = 400;

/** Shows elapsed reassurance after 20s on long-running turns. */
export const LONG_TURN_MS = 20_000;

/** How many Agents' faces the working pill stacks before folding the rest into a `+N` disc. */
export const MAX_STACKED_FACES = 3;

/** Desktop alias for {@link MAX_STACKED_FACES}. */
export const WORKING_FACES = MAX_STACKED_FACES;

/** Minimal Agent identity label attached to a working turn. */
export interface LiveAgentLabel {
  id: string;
  name: string;
}

/** A live turn and the Agent whose it is (`null` when the list was not told whose). */
export interface AttributedLive<TAgent extends LiveAgentLabel = LiveAgentLabel> {
  live: Live;
  agent: TAgent | null;
  typingState?: LiveTypingState | null;
}

/** An attributed live turn known to belong to a named Agent. */
export interface AttributedWorkingTurn<TAgent extends LiveAgentLabel = LiveAgentLabel> {
  live: Live;
  agent: TAgent;
  typingState?: LiveTypingState | null;
}

/** One Agent's flattened live turn, as Mobile's working rows read it. */
export interface WorkingTurn {
  /** Stable per Agent and turn. */
  key: string;
  agent: LiveAgentLabel;
  doing: string | null;
  doingSeq?: number;
  steps: readonly LiveStep[];
  groups: readonly LiveActivityGroup[];
  subagents: readonly LiveSubagent[];
  /** Server-sanitized plain human step lines for the Tap-to-Peek Thinking sheet. */
  thinkingSteps: readonly ThinkingStep[];
  thinking: string | null;
  thinkingHeading: string | null;
  startedAt: string | null;
  turnId: number | null;
  /** The reply buffered so far (not rendered char-by-char in group chats). */
  text: string;
  /** Latest server typing state (`"thinking"`, `"tooling"`, `"composing"`) when known. */
  typingState?: LiveTypingState | null;
}

export interface SplitLiveTurnsOptions {
  /** True in 1:1 direct chats to stream non-empty reply text live; false/omitted in multi-agent group channels. */
  streamLive?: boolean;
}

export interface TurnPhaseInput {
  doing?: string | null;
  thinkingHeading?: string | null;
  steps?: readonly Pick<LiveStep, "kind" | "label">[];
  groups?: readonly Pick<LiveActivityGroup, "summary">[];
}

/** What a live turn can show beneath its phase: its thinking, its activity groups, else its steps. */
export interface LiveDetails {
  thinking: string;
  groups: readonly LiveActivityGroup[];
  steps: readonly LiveStep[];
  /** The groups, else the steps: what `· N` counts. */
  count: number;
  hasDetails: boolean;
}

/** Shared channel delivery policy: stream live only in direct 1:1 chats once non-whitespace text has arrived. */
export function shouldStreamLiveTurn(text: string, options?: SplitLiveTurnsOptions): boolean {
  return options?.streamLive === true && text.trim().length > 0;
}

/**
 * Splits a room's live turns:
 * - In 1:1 direct chats (`streamLive: true`), turns with non-empty reply text stream live (`streaming`)
 *   while turns still thinking/tooling stay in `waiting`.
 * - In multi-agent group channels (`streamLive: false`, default), every turn stays calmly buffered in
 *   `waiting` until its complete message lands.
 */
export function splitLiveTurns<T extends { text: string }>(
  turns: readonly T[],
  options?: SplitLiveTurnsOptions,
): { streaming: T[]; waiting: T[] } {
  if (!options?.streamLive) {
    return { streaming: [], waiting: [...turns] };
  }
  const streaming: T[] = [];
  const waiting: T[] = [];
  for (const turn of turns) {
    if (shouldStreamLiveTurn(turn.text, options)) streaming.push(turn);
    else waiting.push(turn);
  }
  return { streaming, waiting };
}

/**
 * Desktop-compatible attributed turn splitter:
 * - In 1:1 direct chats (`streamLive: true`), turns with non-empty reply text stream live while
 *   turns still thinking/tooling stay in `working`.
 * - In multi-agent group channels (`streamLive: false`, default), every attributed turn stays buffered
 *   in `working` until its complete message lands; unattributed turns (`agent: null`) remain in `streaming`.
 */
export function splitAttributedLiveTurns<TAgent extends LiveAgentLabel = LiveAgentLabel>(
  turns: readonly AttributedLive<TAgent>[],
  options?: SplitLiveTurnsOptions,
): { streaming: AttributedLive<TAgent>[]; working: AttributedWorkingTurn<TAgent>[] } {
  const streaming: AttributedLive<TAgent>[] = [];
  const working: AttributedWorkingTurn<TAgent>[] = [];
  for (const turn of turns) {
    if (shouldStreamLiveTurn(turn.live.text, options)) {
      streaming.push(turn);
    } else if (turn.agent) {
      working.push({ live: turn.live, agent: turn.agent, typingState: turn.typingState ?? null });
    } else {
      streaming.push(turn);
    }
  }
  return { streaming, working };
}

/** The faces a stack shows, and how many more the `+N` disc stands for. */
export function stackedFaces<T>(items: readonly T[], max = MAX_STACKED_FACES): { shown: T[]; overflow: number } {
  if (items.length <= max) return { shown: [...items], overflow: 0 };
  return { shown: items.slice(0, max), overflow: items.length - max };
}

/** Desktop alias for {@link stackedFaces} returning `{ shown, more }`. */
export function stackFaces<T>(items: readonly T[], max = WORKING_FACES): { shown: T[]; more: number } {
  const { shown, overflow } = stackedFaces(items, max);
  return { shown, more: overflow };
}

/** WhatsApp-style typing caption: `"Maya is typing…"`, `"Maya and Designer are typing…"`, `"Maya, Designer, and 2 others are typing…"`. */
export function typingCaption(names: readonly string[]): string {
  const clean = names.map((n) => n.trim()).filter(Boolean);
  if (clean.length === 0) return "Typing…";
  if (clean.length === 1) return `${clean[0]} is typing…`;
  if (clean.length === 2) return `${clean[0]} and ${clean[1]} are typing…`;
  const rest = clean.length - 2;
  return `${clean[0]}, ${clean[1]}, and ${rest} ${rest === 1 ? "other" : "others"} are typing…`;
}

/** Who is working, said short: `""`, `A`, `A & B`, or `A, B +N`. */
export function groupNames(names: readonly string[]): string {
  if (names.length <= 1) return names[0] ?? "";
  if (names.length === 2) return `${names[0]} & ${names[1]}`;
  return `${names[0]}, ${names[1]} +${names.length - 2}`;
}

/** Desktop alias for {@link groupNames}. */
export const workingNames = groupNames;

const GENERIC_PHASES = new Set(["", "working", "working…", "working...", "thinking", "thinking…", "thinking..."]);

function stripEllipsis(value: string | null | undefined): string {
  return (value?.trim() ?? "").replace(/(?:…|\.\.\.)$/, "").trim();
}

function concrete(value: string | null | undefined): string | null {
  const word = stripEllipsis(value);
  return GENERIC_PHASES.has(word.toLowerCase()) ? null : word;
}

function latestConcrete(values: readonly (string | null | undefined)[]): string | null {
  for (let i = values.length - 1; i >= 0; i -= 1) {
    const word = concrete(values[i]);
    if (word) return word;
  }
  return null;
}

/**
 * The one phase word shown while a turn runs: the reasoning heading when there is one, else what
 * the agent says it is doing. When both are generic, it holds the latest concrete step (or step
 * group) rather than snapping back to "Thinking" between fast tool calls; with none, "Thinking".
 */
export function turnPhase(turn: TurnPhaseInput): string {
  return (
    concrete(turn.thinkingHeading) ??
    concrete(turn.doing) ??
    latestConcrete((turn.steps ?? []).filter((s) => s.kind !== LIVE_STEP_KIND.thinking).map((s) => s.label)) ??
    latestConcrete((turn.groups ?? []).map((g) => g.summary)) ??
    "Thinking"
  );
}

/** Plain muted lowercase tool hint line shown after {@link TOOL_HINT_DELAY_MS}, or null for generic `"Thinking"` / `"Working"`. */
export function toolHintFor(turn: TurnPhaseInput): string | null {
  const word = turnPhase(turn);
  if (!word || word.toLowerCase() === "thinking" || word.toLowerCase() === "working") return null;
  const clean = word.trim().replace(/(?:…|\.\.\.)$/, "");
  return clean ? `${clean.charAt(0).toLowerCase()}${clean.slice(1)}…` : null;
}

/** The pill's words: one Agent says what it does (`Your assistant · Thinking`); several say who (`A & B`). */
export function groupLabel(turns: readonly ({ agent: Pick<LiveAgentLabel, "name"> } & TurnPhaseInput)[]): string {
  const only = turns.length === 1 ? turns[0] : undefined;
  if (only) return `${only.agent.name} · ${turnPhase(only)}`;
  return groupNames(turns.map((t) => t.agent.name));
}

/** Filters out legacy `thinking` filler rows that duplicate the primary thinking header. */
export function visibleTrailSteps(steps: readonly LiveStep[] | undefined): LiveStep[] {
  return (steps ?? []).filter((step) => step.kind !== LIVE_STEP_KIND.thinking);
}

/** The steps one turn has done or is doing, as Mobile's disclosure counts them. */
export function turnStepCount(turn: { steps?: readonly LiveStep[]; groups?: readonly LiveActivityGroup[] }): number {
  const clean = visibleTrailSteps(turn.steps);
  const groups = turn.groups ?? [];
  if (groups.length === 0 && clean.length === 0) return 0;
  return clean.length > 0 ? clean.length : groups.length;
}

/** Every working Agent's steps, together. */
export function groupStepCount(turns: readonly { steps?: readonly LiveStep[]; groups?: readonly LiveActivityGroup[] }[]): number {
  return turns.reduce((n, t) => n + turnStepCount(t), 0);
}

/** What a screen reader says for the working pill. */
export function groupSpoken(names: readonly string[], expanded: boolean): string {
  const who = names.length <= 1 ? (names[0] ?? "Your assistant") : names.length === 2 ? `${names[0]} and ${names[1]}` : groupNames(names);
  return `${who} typing, ${expanded ? "hide steps" : "show steps"}`;
}

/** Desktop disclosure summary: prefers server `groups.length` first, else non-thinking `steps.length`. */
export function liveDetails(live: Live): LiveDetails {
  const thinking = live.thinking?.trim() ?? "";
  const groups = live.groups ?? [];
  const steps = visibleTrailSteps(live.steps);
  const count = groups.length > 0 ? groups.length : steps.length;
  return { thinking, groups, steps, count, hasDetails: Boolean(thinking) || count > 0 };
}
