import { createStore } from "zustand/vanilla";
import type { ChatMsg, OpenSecondState } from "@/api";
import { inBackground } from "@/log";
import { isRoomChatStale } from "./roomSync";

/** Rooms whose own part of the state is kept: the ones most recently on screen. */
export const keptRooms = 8;
/** The longest snapshot written, in characters: past it the oldest rooms are left out. */
export const snapshotLimit = 4_000_000;
/** A change is written this long after the first one not yet on disk (and at once when the app leaves the screen). */
export const writeAfterMs = 60_000;
/** What the snapshot holds changed shape: an older one is left alone. */
const version = 1;

/** Where the snapshot is kept: one text, replaced whole. */
export interface SnapshotStorage {
  read: () => Promise<string | null>;
  write: (text: string) => Promise<void>;
  remove: () => Promise<void>;
}

/** The fields of a state that are the open room's; the rest is everyone's, the same from any room. */
const roomFields = [
  "room",
  "busy",
  "live",
  "unread",
  "chat",
  "earlier",
  "roomTarget",
  "roomNotifications",
  "roomContext",
  "thread",
  "nodeCard",
  "nodeLinks",
  "pinned",
  "queued",
  "t3Running",
] as const satisfies readonly (keyof OpenSecondState)[];
type RoomPart = Pick<OpenSecondState, (typeof roomFields)[number]>;

interface KeptRoom {
  /** When the server last answered with it. */
  at: number;
  part: RoomPart;
  etag?: string | null;
}

interface Snapshot {
  version: number;
  /** Whose it is: the server and this phone's sign-in on it. */
  server: string;
  /** The last state answered, whole, with its tag: an unchanged one needn't come again after a launch. */
  state: OpenSecondState;
  etag: string | null;
  at: number;
  /** Each kept room's part, the most recent last. */
  rooms: [number, KeptRoom][];
}

/** The room a state is for, without what is over by the time it is shown again: a turn, a queue, unread answers. */
function partOf(state: OpenSecondState): RoomPart {
  const part = Object.fromEntries(roomFields.filter((key) => key in state).map((key) => [key, state[key]])) as unknown as RoomPart;
  return { ...part, busy: false, live: null, unread: false, queued: [] };
}

/** `state` as it may be shown from disk: what was running when it was written may have ended long since. */
function atRest(state: OpenSecondState): OpenSecondState {
  return {
    ...state,
    ...(state.agentsNow ? { agentsNow: [] } : {}),
    ...(state.executions ? { executions: [] } : {}),
    ...(state.rooms ? { rooms: state.rooms.map((row) => ({ ...row, busy: false, doing: null, working: [] })) } : {}),
  };
}

export interface StateSnapshotDeps {
  storage: SnapshotStorage;
  now?: () => number;
  timers?: Pick<typeof globalThis, "setTimeout" | "clearTimeout">;
}

export interface RestoredRoomState {
  room: number;
  etag: string;
  state: OpenSecondState;
}

export interface RestoredState {
  state: OpenSecondState;
  etag: string | null;
  /** Each kept room's chat. */
  chats: [number, ChatMsg[]][];
  /** Every kept room that had a saved ETag so cold launch avoids refetching unchanged rooms. */
  roomStates: RestoredRoomState[];
}

/**
 * The last state the server answered, for the app to open on: a room shown before shows again at once, at launch and on
 * switching to it, while the state is asked for again behind it. Kept in memory as it comes and written now and then.
 */
export function createStateSnapshot({ storage, now = Date.now, timers = globalThis }: StateSnapshotDeps) {
  const ready = createStore<{ ready: boolean }>()(() => ({ ready: false }));
  let server: string | null = null;
  let latest: { state: OpenSecondState; raw: OpenSecondState; etag: string | null; at: number } | null = null;
  const rooms = new Map<number, KeptRoom>();
  const staleRooms = new Set<number>();
  let timer: ReturnType<typeof setTimeout> | undefined;
  let dirty = false;
  // One write or removal at a time, in order: a removal never loses to a write begun before it.
  let disk: Promise<void> = Promise.resolve();
  let preloaded: Promise<string | null> | null = null;
  const onDisk = (work: () => Promise<void>): Promise<void> => {
    disk = disk.then(work).catch(() => undefined);
    return disk;
  };

  const forget = () => {
    if (timer !== undefined) timers.clearTimeout(timer);
    timer = undefined;
    dirty = false;
    preloaded = null;
    server = null;
    latest = null;
    rooms.clear();
    staleRooms.clear();
  };

  const text = (): string | null => {
    if (server === null || latest === null) return null;
    const kept = [...rooms.entries()];
    for (;;) {
      const snapshot: Snapshot = { version, server, state: latest.raw, etag: latest.etag, at: latest.at, rooms: kept };
      const written = JSON.stringify(snapshot);
      if (written.length <= snapshotLimit) return written;
      if (kept.length === 0) return null;
      kept.splice(0, Math.ceil(kept.length / 2));
    }
  };

  function flush(): Promise<void> {
    if (timer !== undefined) timers.clearTimeout(timer);
    timer = undefined;
    if (!dirty) return disk;
    dirty = false;
    const written = text();
    return onDisk(() => (written === null ? storage.remove() : storage.write(written)));
  }

  return {
    /** Read from disk, or found to have nothing: until then the app doesn't know what it can open on. */
    ready,

    /** Starts reading the snapshot file early so disk I/O runs in parallel with Keychain hydration. */
    preload(): void {
      if (preloaded !== null || latest !== null) return;
      preloaded = storage.read().catch(() => null);
    },

    /** Reads what is on disk for `asked` (null: signed in nowhere). Another server's, or an unreadable one, is removed. */
    async restore(asked: string | null): Promise<RestoredState | null> {
      try {
        const readPromise = preloaded ?? storage.read();
        preloaded = null;
        const kept = await readPromise;
        if (kept === null || latest !== null) return null;
        const snapshot = JSON.parse(kept) as Snapshot;
        if (snapshot.version !== version || snapshot.server !== asked) {
          await onDisk(() => storage.remove());
          return null;
        }
        server = asked;
        latest = { state: atRest(snapshot.state), raw: snapshot.state, etag: snapshot.etag, at: snapshot.at };
        const roomStates: RestoredRoomState[] = [];
        for (const [room, entry] of snapshot.rooms) {
          rooms.set(room, entry);
          const etag = entry.etag ?? (room === snapshot.state.room ? snapshot.etag : null);
          if (etag) {
            const roomState = room === snapshot.state.room ? snapshot.state : { ...snapshot.state, ...entry.part };
            roomStates.push({ room, etag, state: roomState });
          }
        }
        return {
          state: snapshot.state,
          etag: snapshot.etag,
          chats: snapshot.rooms.map(([room, { part }]) => [room, part.chat]),
          roomStates,
        };
      } catch {
        forget();
        await onDisk(() => storage.remove());
        return null;
      } finally {
        ready.setState({ ready: true });
      }
    },

    /** Keeps a state `from` answered for its `room`, with its tag. */
    note(from: string, room: number, state: OpenSecondState, etag: string | null): void {
      if (from !== server) forget();
      if (latest?.raw === state) {
        // A 304 Not Modified confirms the held snapshot is current again.
        staleRooms.delete(room);
        return;
      }
      server = from;
      const at = now();
      latest = { state, raw: state, etag, at };
      rooms.delete(room);
      rooms.set(room, { at, part: partOf(state), etag });
      staleRooms.delete(room);
      for (const oldest of rooms.keys()) {
        if (rooms.size <= keptRooms) break;
        rooms.delete(oldest);
      }
      dirty = true;
      timer ??= timers.setTimeout(() => inBackground(flush(), "stateSnapshot: write"), writeAfterMs);
    },

    /** Marks one kept room (or all kept rooms when omitted) stale so the next seed triggers an immediate refetch. */
    markStale(room?: number): void {
      if (room === undefined) {
        for (const id of rooms.keys()) staleRooms.add(id);
      } else {
        staleRooms.add(room);
      }
    },

    /** The state to open `room` on, when it was the server's, and whether it must revalidate immediately. */
    seed(room: number): { state: OpenSecondState; at: number; stale: boolean } | undefined {
      const kept = rooms.get(room);
      if (!latest || !kept) return undefined;
      const row = latest.state.rooms?.find((r) => r.id === room);
      const stale = staleRooms.has(room) || isRoomChatStale(row, kept.part.chat);
      return { state: { ...latest.state, ...kept.part }, at: kept.at, stale };
    },

    /**
     * What to show around a room never opened, until it answers: the rooms, tasks and names of the last state, with nothing
     * of the room that state was for (its `room` still says which).
     */
    around(): OpenSecondState | undefined {
      if (latest === null) return undefined;
      return {
        ...latest.state,
        busy: false,
        live: null,
        unread: false,
        chat: [],
        earlier: false,
        roomTarget: null,
        roomNotifications: null,
        roomContext: null,
        thread: null,
        nodeCard: null,
        nodeLinks: [],
        pinned: [],
        queued: [],
        t3Running: [],
      };
    },

    /** Writes what isn't on disk yet: the app is leaving the screen, and may not come back. */
    flush,

    /** Removes a deleted room and any child rooms from the persisted snapshot cache. */
    forgetRoom(room: number): void {
      const removed = new Set<number>([room]);
      let grew = true;
      while (grew) {
        grew = false;
        for (const [id, entry] of rooms) {
          if (entry.part.thread?.parent != null && removed.has(entry.part.thread.parent) && !removed.has(id)) {
            removed.add(id);
            grew = true;
          }
        }
        if (latest) {
          for (const r of [...(latest.state.rooms ?? []), ...(latest.raw.rooms ?? [])]) {
            if (r.parent != null && removed.has(r.parent) && !removed.has(r.id)) {
              removed.add(r.id);
              grew = true;
            }
          }
        }
      }
      for (const id of removed) {
        rooms.delete(id);
        staleRooms.delete(id);
      }
      if (latest) {
        const filterRooms = (list: OpenSecondState["rooms"]) =>
          list?.filter((r) => !removed.has(r.id) && (r.parent == null || !removed.has(r.parent)));
        const filterStarred = (list: OpenSecondState["starred"]) => list?.filter((id) => !removed.has(id));
        const filterTaskThreads = (list: OpenSecondState["taskThreads"]) => list?.filter((t) => !removed.has(t.room));
        const nextRooms = filterRooms(latest.state.rooms);
        const nextRawRooms = filterRooms(latest.raw.rooms);
        latest = {
          ...latest,
          state: {
            ...latest.state,
            ...(nextRooms !== undefined ? { rooms: nextRooms } : {}),
            ...(latest.state.starred ? { starred: filterStarred(latest.state.starred) } : {}),
            ...(latest.state.taskThreads ? { taskThreads: filterTaskThreads(latest.state.taskThreads) } : {}),
          },
          raw: {
            ...latest.raw,
            ...(nextRawRooms !== undefined ? { rooms: nextRawRooms } : {}),
            ...(latest.raw.starred ? { starred: filterStarred(latest.raw.starred) } : {}),
            ...(latest.raw.taskThreads ? { taskThreads: filterTaskThreads(latest.raw.taskThreads) } : {}),
          },
        };
        dirty = true;
        timer ??= timers.setTimeout(() => inBackground(flush(), "stateSnapshot: write"), writeAfterMs);
      }
    },

    /** Forgets it all, here and on disk: signed out, or another server. */
    clear(): Promise<void> {
      forget();
      return onDisk(() => storage.remove());
    },
  };
}

export type StateSnapshot = ReturnType<typeof createStateSnapshot>;
