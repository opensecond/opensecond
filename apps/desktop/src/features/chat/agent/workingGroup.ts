import type { Live, LiveActivityGroup, LiveStep, LiveTypingState } from "@/api/types.ts";
import { LIVE_STEP_KIND } from "@/api/wire.ts";
import { phaseWord } from "./agentSurfaces.ts";
import type { LiveAgentLabel } from "./liveAgents.ts";

/** A live turn and the Agent whose it is (`null` when the list was not told whose). */
export interface AttributedLive {
  live: Live;
  agent: LiveAgentLabel | null;
  typingState?: LiveTypingState | null;
}

/** A live turn known to be a named Agent's. */
export interface WorkingTurn {
  live: Live;
  agent: LiveAgentLabel;
  typingState?: LiveTypingState | null;
}

/** How many circles the grouped typing bubble stacks before it shows `+N`. */
export const WORKING_FACES = 3;

/** Avoids flicker on instant cache/ack replies before showing the typing bubble. */
export const TYPING_DEBOUNCE_MS = 150;

/** Shows a plain muted tool hint line beneath the typing dots after this delay. */
export const TOOL_HINT_DELAY_MS = 400;

/** Aligns with mobile `liveActivity.ts` `LONG_TURN_MS`: shows elapsed reassurance after 20s. */
export const LONG_TURN_MS = 20_000;

/**
 * Splits a room's live turns:
 * - In 1:1 direct chats (`streamLive: true`), turns that already have non-empty reply text stream live via `LiveTurnView`
 *   while turns still thinking/tooling stay in `working` (`WorkingGroupRow`).
 * - In multi-agent group channels (`streamLive: false`, default), every attributed turn stays buffered in the calm
 *   WhatsApp-style `WorkingGroupRow` typing bubble until its complete message lands.
 */
export function splitLiveTurns(
  turns: readonly AttributedLive[],
  options?: { streamLive?: boolean },
): { streaming: AttributedLive[]; working: WorkingTurn[] } {
  const streamLive = options?.streamLive === true;
  const streaming: AttributedLive[] = [];
  const working: WorkingTurn[] = [];
  for (const turn of turns) {
    if (streamLive && turn.live.text.trim().length > 0) {
      streaming.push(turn);
    } else if (turn.agent) {
      working.push({ live: turn.live, agent: turn.agent, typingState: turn.typingState ?? null });
    } else {
      streaming.push(turn);
    }
  }
  return { streaming, working };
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

/** Legacy compact pill names helper (`A`, `A & B`, `A, B +N`). */
export function workingNames(names: readonly string[]): string {
  if (names.length <= 1) return names[0] ?? "";
  if (names.length === 2) return `${names[0]} & ${names[1]}`;
  return `${names[0]}, ${names[1]} +${names.length - 2}`;
}

/** Plain lowercase tool hint shown after >400ms, or null when only generic `"Thinking"` / `"Working"` is present. */
export function toolHintFor(live: Pick<Live, "doing" | "thinkingHeading" | "steps" | "groups" | "text">): string | null {
  const word = phaseWord(live);
  if (!word || word.toLowerCase() === "thinking" || word.toLowerCase() === "working") {
    return null;
  }
  const clean = word.trim().replace(/(?:…|\.\.\.)$/, "");
  return clean ? `${clean.charAt(0).toLowerCase()}${clean.slice(1)}…` : null;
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
