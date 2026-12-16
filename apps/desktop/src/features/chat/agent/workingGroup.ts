import type { Live, LiveActivityGroup, LiveStep } from "@/api/types.ts";
import { LIVE_STEP_KIND } from "@/api/wire.ts";
import type { LiveAgentLabel } from "./liveAgents.ts";

/** A live turn and the Agent whose it is (`null` when the list was not told whose). */
export interface AttributedLive {
  live: Live;
  agent: LiveAgentLabel | null;
}

/** A live turn known to be a named Agent's. */
export interface WorkingTurn {
  live: Live;
  agent: LiveAgentLabel;
}

/** How many circles the grouped working row stacks before it shows `+N`. */
export const WORKING_FACES = 3;

/**
 * Splits a Channel's live turns: those already streaming a reply (or not known to be whose) keep their own readable row;
 * the rest, still thinking or working, share one grouped working row.
 */
export function splitLiveTurns(turns: readonly AttributedLive[]): { streaming: AttributedLive[]; working: WorkingTurn[] } {
  const streaming: AttributedLive[] = [];
  const working: WorkingTurn[] = [];
  for (const turn of turns) {
    if (turn.agent && turn.live.text.trim().length === 0) working.push({ live: turn.live, agent: turn.agent });
    else streaming.push(turn);
  }
  return { streaming, working };
}

/** The pill's names: `A`, `A & B`, or `A, B +N`. */
export function workingNames(names: readonly string[]): string {
  if (names.length <= 1) return names[0] ?? "";
  if (names.length === 2) return `${names[0]} & ${names[1]}`;
  return `${names[0]}, ${names[1]} +${names.length - 2}`;
}

/** The circles a stack shows, and how many more hide behind `+N`. */
export function stackFaces<T>(items: readonly T[], max = WORKING_FACES): { shown: T[]; more: number } {
  if (items.length <= max) return { shown: [...items], more: 0 };
  return { shown: items.slice(0, max), more: items.length - max };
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

export function liveDetails(live: Live): LiveDetails {
  const thinking = live.thinking?.trim() ?? "";
  const groups = live.groups ?? [];
  const steps = (live.steps ?? []).filter((s) => s.kind !== LIVE_STEP_KIND.thinking);
  const count = groups.length > 0 ? groups.length : steps.length;
  return { thinking, groups, steps, count, hasDetails: Boolean(thinking) || count > 0 };
}
