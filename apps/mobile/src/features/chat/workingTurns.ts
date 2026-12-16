import type { LiveActivityGroup, LiveStep, LiveSubagent } from "@/api";
import { phaseWord } from "./agentSurfaces";
import { resolveActivityGroups, visibleTrailSteps } from "./liveSteps";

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
  thinking: string | null;
  thinkingHeading: string | null;
  startedAt: string | null;
  turnId: number | null;
  /** The reply streamed so far. */
  text: string;
}

/** The turns already streaming reply prose (each keeps its own row), and those still working before a word (one pill). */
export function splitLiveTurns<T extends { text: string }>(turns: readonly T[]): { streaming: T[]; waiting: T[] } {
  const streaming: T[] = [];
  const waiting: T[] = [];
  for (const turn of turns) (turn.text.trim() !== "" ? streaming : waiting).push(turn);
  return { streaming, waiting };
}

/** The faces a stack shows, and how many more the `+N` disc stands for. */
export function stackedFaces<T>(items: readonly T[], max = MAX_STACKED_FACES): { shown: T[]; overflow: number } {
  if (items.length <= max) return { shown: [...items], overflow: 0 };
  return { shown: items.slice(0, max), overflow: items.length - max };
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
  return `${who} working, ${expanded ? "hide steps" : "show steps"}`;
}
