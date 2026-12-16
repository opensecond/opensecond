import type { AgentRow, Live, ScopeAgent } from "@/api";
import { OWN_LIVE_KEY, liveAgentKey } from "@/state/live";

/** The owner's assistant's Agent id. */
export const MAIN_AGENT_ID = "main";

/** Who a live turn belongs to, as its row names it. */
export interface LiveAgentLabel {
  /** Its Agent's id (`main` for the person's assistant). */
  id: string;
  /** Its name, as the row shows it. */
  name: string;
  /** It is the person's assistant. */
  assistant: boolean;
}

export interface LiveAgentNames {
  /** The person's assistant's name (`Your assistant` unless they gave it one). */
  assistant: string;
  /** The Channel's own Agent, for a turn the server sent without one; the assistant when left out. */
  ownAgent?: string | null;
  /** The configured Agents. */
  agents?: readonly AgentRow[] | null;
  /** The Channel's roster, with any names it gives. */
  roster?: readonly Pick<ScopeAgent, "agent" | "name">[] | null;
}

/** The Agent of `live` (the Channel's own when it names none), named the way the app names it everywhere else. */
export function liveAgentLabel(live: Pick<Live, "agentId" | "agentName"> | null | undefined, names: LiveAgentNames): LiveAgentLabel {
  const key = liveAgentKey(live);
  const id = key === OWN_LIVE_KEY ? names.ownAgent?.trim() || MAIN_AGENT_ID : key;
  if (id === MAIN_AGENT_ID) return { id, name: names.assistant, assistant: true };
  const fromRoster = names.roster?.find((r) => r.agent === id)?.name?.trim();
  const name = live?.agentName?.trim() || fromRoster || names.agents?.find((a) => a.id === id)?.name?.trim() || id;
  return { id, name, assistant: false };
}

/** What a live row says: the Agent, then what it is doing (`Research Analyst · Reading files`). */
export function liveRowText(name: string, phase: string): string {
  return `${name} · ${phase}`;
}

/** The roster ids of the Agents working in a Channel, its own unnamed turn read as its own Agent's. */
export function workingRosterIds(active: Iterable<string>, ownAgent: string | null | undefined): Set<string> {
  const own = ownAgent?.trim() || MAIN_AGENT_ID;
  return new Set([...active].map((key) => (key === OWN_LIVE_KEY ? own : key)));
}

/** A roster with the Agents working now first, each group in its own order: the faces a stack leads with. */
export function workingFirst<T extends { agent: string }>(roster: readonly T[], working: ReadonlySet<string>): T[] {
  return [...roster.filter((a) => working.has(a.agent)), ...roster.filter((a) => !working.has(a.agent))];
}

/** Every Agent taking a turn anywhere, from the rooms list (`RoomRow.working`). */
export function workingAgentsAnywhere(rooms: readonly { working?: readonly string[] | null }[] | null | undefined): Set<string> {
  const out = new Set<string>();
  for (const room of rooms ?? []) for (const id of room.working ?? []) out.add(id);
  return out;
}

/**
 * The initials an Agent's emblem shows: the first two words' first letters for a name of several words
 * (`Research Analyst` → `RA`), one letter for a single word (`Researcher` → `R`), `A` for no name.
 */
export function agentInitial(name: string): string {
  const words = name
    .trim()
    .split(/[\s_-]+/)
    .filter(Boolean);
  const letters = words.slice(0, 2).map((w) => [...w][0] ?? "");
  const out = letters.join("").toUpperCase();
  return out || "A";
}
