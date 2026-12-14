import { useEffect, useMemo, useSyncExternalStore } from "react";
import type { FocusRoomStateResponse, PluginLiveEvent } from "@/api/types.ts";
import { useWorkspace } from "@/state/WorkspaceContext.tsx";

const EMPTY_EVENTS: readonly PluginLiveEvent[] = [];

// One copy of each room's Focus state, shared by the Focus rail and the room's work strip: the rail publishes every
// state it loads or a change returns, and the strip reads the same copy, so both always agree.
const byRoom = new Map<number, FocusRoomStateResponse>();
const loading = new Map<number, Promise<void>>();
const listeners = new Set<() => void>();

function emit(): void {
  for (const l of listeners) l();
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/** Sets a room's Focus state for everyone reading it. */
export function publishRoomFocusState(roomId: number, state: FocusRoomStateResponse | null): void {
  if (state) byRoom.set(roomId, state);
  else byRoom.delete(roomId);
  emit();
}

/** Forgets every room's Focus state (tests). */
export function resetRoomFocusStates(): void {
  byRoom.clear();
  loading.clear();
  emit();
}

/** Preview Mode: one demo frame with only the fields the rail reads, used when there is no server. */
export function previewFocusState(roomId: number): FocusRoomStateResponse {
  return {
    roomId,
    activeFrameId: "p",
    returnStack: [],
    frames: [
      {
        id: "p",
        title: "Alpha 14 release notes",
        summary: "Draft the notes and group the changelog by area.",
        status: "active",
        pinned: true,
        progress: 0.5,
      },
    ],
    steps: ["Collect merged changes", "Group by area", "Write the summary", "Ask for approval"].map((title, i) => ({
      id: `s${i}`,
      frameId: "p",
      title,
      status: i < 2 ? "done" : i > 2 ? "todo" : "doing",
    })),
    extraction: { enabled: true },
  } as unknown as FocusRoomStateResponse;
}

/** The newest Focus event for a room (or for every room), as a key that changes whenever a new one arrives. */
export function latestRoomEventKey(events: readonly PluginLiveEvent[], roomId: number): string {
  for (let i = events.length - 1; i >= 0; i -= 1) {
    const evt = events[i];
    if (!evt || evt.pluginId !== "focus") continue;
    const evtRoom = (evt.payload as { roomId?: unknown } | null)?.roomId;
    if (typeof evtRoom === "number" && evtRoom !== roomId) continue;
    return `${evt.emittedAt}:${evt.topic}:${i}`;
  }
  return "";
}

/**
 * A room's Focus state, loaded once per new Focus event and shared with the Focus rail; null while Focus is off, still
 * loading, or unreachable.
 */
export function useRoomFocusState(roomId: number, enabled: boolean): FocusRoomStateResponse | null {
  const client = useWorkspace((s) => s.getClient());
  const preview = useWorkspace((s) => s.connectionMode === "preview");
  const events = useWorkspace((s) => s.pluginEvents ?? EMPTY_EVENTS);
  const eventKey = useMemo(() => latestRoomEventKey(events, roomId), [events, roomId]);
  const state = useSyncExternalStore(subscribe, () => byRoom.get(roomId) ?? null);

  useEffect(() => {
    if (!enabled) return;
    if (preview) {
      if (!byRoom.has(roomId)) publishRoomFocusState(roomId, previewFocusState(roomId));
      return;
    }
    if (!client || loading.has(roomId)) return;
    const run = client
      .getFocusState(roomId)
      .then((next) => publishRoomFocusState(roomId, next))
      .catch(() => undefined)
      .finally(() => loading.delete(roomId));
    loading.set(roomId, run);
  }, [client, enabled, eventKey, preview, roomId]);

  return enabled ? state : null;
}
