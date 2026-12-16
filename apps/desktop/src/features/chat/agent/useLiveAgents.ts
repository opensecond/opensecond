import { useMemo } from "react";
import type { Live } from "@/api/types.ts";
import { useWorkspace } from "@/state/WorkspaceContext.tsx";
import { liveAgentOf } from "./liveAgents.ts";

const NO_LANES: Readonly<Record<string, Live>> = {};

/**
 * The Agents running a live turn in `roomId` now, by id, each with its live turn when the room's stream carries it (the
 * open Channel), else `null` from what the rooms list says (`working`).
 */
export function useChannelLiveAgents(roomId: number): ReadonlyMap<string, Live | null> {
  const state = useWorkspace((s) => s.state);
  const following = useWorkspace((s) => Boolean(s.liveState.following[roomId]));
  const own = useWorkspace((s) => (s.liveState.following[roomId] ? (s.liveState.byRoom[roomId] ?? null) : null));
  const lanes = useWorkspace((s) => (s.liveState.following[roomId] ? s.liveState.lanes[roomId] : undefined) ?? NO_LANES);
  return useMemo(() => {
    const out = new Map<string, Live | null>();
    for (const live of [...(own ? [own] : []), ...Object.values(lanes)]) out.set(liveAgentOf(live, state, roomId).id, live);
    if (!following) {
      for (const id of state?.rooms?.find((r) => r.id === roomId)?.working ?? []) if (!out.has(id)) out.set(id, null);
    }
    return out;
  }, [following, own, lanes, state, roomId]);
}

/**
 * Every Agent running a live turn anywhere, by id, with the rooms it works in: the rooms list's `working`, and the open
 * Channel's stream (fresher than the last poll). It changes only when who works where does, not on every streamed word.
 */
export function useWorkingAgents(): ReadonlyMap<string, readonly number[]> {
  const signature = useWorkspace((s) => {
    const pairs: string[] = [];
    const active = s.activeRoom;
    const followed = Boolean(s.liveState.following[active]);
    for (const room of s.state?.rooms ?? []) {
      if (followed && room.id === active) continue;
      for (const id of room.working ?? []) pairs.push(`${id}@${room.id}`);
    }
    if (followed) {
      const own = s.liveState.byRoom[active] ?? null;
      for (const live of [...(own ? [own] : []), ...Object.values(s.liveState.lanes[active] ?? {})]) {
        pairs.push(`${liveAgentOf(live, s.state, active).id}@${active}`);
      }
    }
    return pairs.join(" ");
  });
  return useMemo(() => {
    const out = new Map<string, number[]>();
    for (const pair of signature.split(" ").filter(Boolean)) {
      const at = pair.lastIndexOf("@");
      const id = pair.slice(0, at);
      const room = Number(pair.slice(at + 1));
      const rooms = out.get(id) ?? [];
      if (!rooms.includes(room)) rooms.push(room);
      out.set(id, rooms);
    }
    return out;
  }, [signature]);
}
