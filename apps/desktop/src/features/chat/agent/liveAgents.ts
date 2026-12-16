import type { Live, OpenSecondState } from "@/api/types.ts";
import { assistantName } from "@/features/shell/channels.ts";
import { MAIN_AGENT_ID, roomAgent } from "@/features/shell/sidebarRooms.ts";
import { OWN_LIVE_KEY } from "@/state/liveStore.ts";

/** Who a live turn belongs to, as its row names it. */
export interface LiveAgentLabel {
  /** The Agent's id (`main` for the person's assistant). */
  id: string;
  /** Its name, as the apps show it. */
  name: string;
}

type NamingState = Pick<OpenSecondState, "agents" | "emberName" | "rooms"> | null | undefined;

/** The Agent a room's own turns belong to when the server does not name it: the Agent whose room it is, else the assistant. */
export function ownAgentId(state: NamingState, roomId: number): string {
  return roomAgent(roomId, state?.rooms ?? [], state?.agents)?.id ?? MAIN_AGENT_ID;
}

/** The Agent `live` belongs to in `roomId`, with the name its row shows. */
export function liveAgentOf(live: Pick<Live, "agentId" | "agentName">, state: NamingState, roomId: number): LiveAgentLabel {
  const named = live.agentId?.trim();
  const id = named && named !== OWN_LIVE_KEY ? named : ownAgentId(state, roomId);
  if (id === MAIN_AGENT_ID) return { id, name: assistantName(state) };
  const room = state?.rooms?.find((r) => r.id === roomId);
  const name =
    live.agentName?.trim() ||
    state?.agents?.find((a) => a.id === id)?.name?.trim() ||
    room?.agents?.find((a) => a.agent === id)?.name?.trim() ||
    id;
  return { id, name };
}

/**
 * An Agent's initials for its emblem: the first letters of its first two words for a multi-word name (`Research
 * Analyst` → `RA`), else its first letter (`Researcher` → `R`).
 */
export function agentInitials(name: string): string {
  const words = name
    .trim()
    .split(/[\s_-]+/u)
    .filter(Boolean);
  const out = words
    .slice(0, 2)
    .map((w) => Array.from(w)[0] ?? "")
    .join("")
    .toUpperCase();
  return out || "A";
}
