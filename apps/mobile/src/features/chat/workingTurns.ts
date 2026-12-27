import type { LiveActivityGroup, LiveStep, LiveSubagent, LiveTypingState, ThinkingStep } from "@/api";
import { phaseWord } from "./agentSurfaces";
import { resolveActivityGroups, visibleTrailSteps } from "./liveSteps";

export const TYPING_DEBOUNCE_MS = 150;
export const TOOL_HINT_DELAY_MS = 400;
export const LONG_TURN_MS = 20_000;

/** How many Agents' faces the working pill stacks before it folds the rest into a `+N` disc. */
export const MAX_STACKED_FACES = 3;

/** One Agent's live turn, as the chat's working rows read it. */
export interface WorkingTurn {
  /** Stable per Agent and turn. */
  key: string;
  agent: { id: string; name: string };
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
  /** The reply buffered so far (not rendered char-by-char in room chats). */
  text: string;
  /** Latest server typing state (`"thinking"`, `"tooling"`, `"composing"`) when known. */
  typingState?: LiveTypingState | null;
}

/**
 * Splits a room's live turns:
 * - In 1:1 direct chats (`streamLive: true`), turns with non-empty reply text stream live (`streaming`)
 *   while turns still thinking/tooling stay in `waiting`.
 * - In multi-agent group channels (`streamLive: false`, default), every turn stays calmly buffered in
 *   `waiting` (the Hair Bot typing bubble) until its complete message lands.
 */
export function splitLiveTurns<T extends { text: string }>(
  turns: readonly T[],
  options?: { streamLive?: boolean },
): { streaming: T[]; waiting: T[] } {
  if (!options?.streamLive) {
    return { streaming: [], waiting: [...turns] };
  }
  const streaming: T[] = [];
  const waiting: T[] = [];
  for (const turn of turns) {
    if (turn.text.trim().length > 0) streaming.push(turn);
    else waiting.push(turn);
  }
  return { streaming, waiting };
}

/** The faces a stack shows, and how many more the `+N` disc stands for. */
export function stackedFaces<T>(items: readonly T[], max = MAX_STACKED_FACES): { shown: T[]; overflow: number } {
  if (items.length <= max) return { shown: [...items], overflow: 0 };
  return { shown: items.slice(0, max), overflow: items.length - max };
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

/** Who is working, said short: `A`, `A & B`, or `A, B +1`. */
export function groupNames(names: readonly string[]): string {
  if (names.length <= 1) return names[0] ?? "";
  if (names.length === 2) return `${names[0]} & ${names[1]}`;
  return `${names[0]}, ${names[1]} +${names.length - 2}`;
}

/** What a turn's own row says it is doing. */
export function turnPhase(turn: Pick<WorkingTurn, "doing" | "thinkingHeading" | "steps" | "groups">): string {
  return phaseWord(turn.doing, turn.thinkingHeading, turn.steps, turn.groups);
}

/** Plain muted tool hint line shown after >400ms, or null for generic `"Thinking"`/`"Working"`. */
export function toolHintFor(turn: Pick<WorkingTurn, "doing" | "thinkingHeading" | "steps" | "groups">): string | null {
  const word = turnPhase(turn);
  if (!word || word.toLowerCase() === "thinking" || word.toLowerCase() === "working") return null;
  const clean = word.trim().replace(/(?:…|\.\.\.)$/, "");
  return clean ? `${clean.charAt(0).toLowerCase()}${clean.slice(1)}…` : null;
}

/** The pill's words: one Agent says what it does (`Your assistant · Thinking`); several say who (`A & B`). */
export function groupLabel(turns: readonly Pick<WorkingTurn, "agent" | "doing" | "thinkingHeading" | "steps" | "groups">[]): string {
  const only = turns.length === 1 ? turns[0] : undefined;
  if (only) return `${only.agent.name} · ${turnPhase(only)}`;
  return groupNames(turns.map((t) => t.agent.name));
}

/** The steps one turn has done or is doing, as its disclosure counts them. */
export function turnStepCount(turn: Pick<WorkingTurn, "steps" | "groups">): number {
  const clean = visibleTrailSteps(turn.steps);
  const groups = resolveActivityGroups(turn.groups, turn.steps);
  if (groups.length === 0) return 0;
  return clean.length > 0 ? clean.length : groups.length;
}

/** Every working Agent's steps, together. */
export function groupStepCount(turns: readonly Pick<WorkingTurn, "steps" | "groups">[]): number {
  return turns.reduce((n, t) => n + turnStepCount(t), 0);
}

/** What a screen reader says for the pill. */
export function groupSpoken(names: readonly string[], expanded: boolean): string {
  const who = names.length <= 1 ? (names[0] ?? "Your assistant") : names.length === 2 ? `${names[0]} and ${names[1]}` : groupNames(names);
  return `${who} typing, ${expanded ? "hide steps" : "show steps"}`;
}
