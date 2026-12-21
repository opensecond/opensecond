import { useSyncExternalStore } from "react";

// What you hid of each room's island. Hiding remembers the live keys of that moment; the island stays away until something
// new goes live there (a run starts, a thread turns to wait on you).

interface RoomHide {
  /** The live keys when it was hidden; null: not hidden. */
  keys: ReadonlySet<string> | null;
}

const EMPTY: RoomHide = { keys: null };
let byRoom: Readonly<Record<number, RoomHide>> = {};
const listeners = new Set<() => void>();

function emit(): void {
  for (const l of listeners) l();
}

/** Whether the island shows: always unless hidden, and again once a key appears that wasn't there when it was hidden. */
export function islandVisible(liveKeys: readonly string[], hiddenKeys: ReadonlySet<string> | null): boolean {
  if (!hiddenKeys) return true;
  return liveKeys.some((k) => !hiddenKeys.has(k));
}

export const islandStore = {
  get(room: number): RoomHide {
    return byRoom[room] ?? EMPTY;
  },
  /** Hide the room's island: remember what is live now. */
  hide(room: number, liveKeys: readonly string[]): void {
    byRoom = { ...byRoom, [room]: { keys: new Set(liveKeys) } };
    emit();
  },
  /** Bring it back (the header's ring, or something new going live). */
  show(room: number): void {
    const prev = byRoom[room];
    if (!prev?.keys) return;
    byRoom = { ...byRoom, [room]: { keys: null } };
    emit();
  },
  subscribe(listener: () => void): () => void {
    listeners.add(listener);
    return () => listeners.delete(listener);
  },
  /** For tests. */
  reset(): void {
    byRoom = {};
    emit();
  },
};

/** A room's hide state, live. */
export function useIslandHide(room: number): RoomHide {
  return useSyncExternalStore(
    islandStore.subscribe,
    () => islandStore.get(room),
    () => islandStore.get(room),
  );
}
