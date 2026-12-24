import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { OpenSecondState } from "@/api";
import { createStateSnapshot, keptRooms, snapshotLimit, writeAfterMs, type SnapshotStorage } from "./stateSnapshot";

const home = "server http://home.test 7";

const state = (room: number, extra: Partial<OpenSecondState> = {}) =>
  ({
    on: true,
    room,
    busy: false,
    unread: false,
    earlier: false,
    rooms: [
      { id: 1, name: "Main", busy: false },
      { id: 2, name: "Garden", busy: false },
    ],
    chat: [{ id: room * 100, mine: false, text: `Hello from ${room}`, time: "" }],
    ...extra,
  }) as unknown as OpenSecondState;

function memory(initial: string | null = null) {
  const disk = { text: initial, writes: 0 };
  const storage: SnapshotStorage = {
    read: async () => disk.text,
    write: async (text) => {
      disk.text = text;
      disk.writes += 1;
    },
    remove: async () => {
      disk.text = null;
    },
  };
  return { disk, storage };
}

describe("the state snapshot", () => {
  beforeEach(() => void vi.useFakeTimers());
  afterEach(() => void vi.useRealTimers());

  it("opens the next launch on the last state, its tag and the rooms shown before", async () => {
    const { disk, storage } = memory();
    const first = createStateSnapshot({ storage, now: () => 1_000 });
    await first.restore(home);
    first.note(home, 2, state(2), 'W/"two"');
    first.note(home, 1, state(1), 'W/"one"');
    await first.flush();
    expect(disk.writes).toBe(1);

    const next = createStateSnapshot({ storage });
    expect(next.ready.getState().ready).toBe(false);
    const kept = await next.restore(home);
    expect(next.ready.getState().ready).toBe(true);
    expect(kept).toMatchObject({ etag: 'W/"one"', state: { room: 1 } });
    expect(kept!.roomStates.map((entry) => [entry.room, entry.etag])).toEqual([
      [2, 'W/"two"'],
      [1, 'W/"one"'],
    ]);
    expect(kept!.chats.map(([room, chat]) => [room, chat[0]!.text])).toEqual([
      [2, "Hello from 2"],
      [1, "Hello from 1"],
    ]);
    expect(next.seed(2)).toMatchObject({ at: 1_000, stale: false, state: { room: 2, chat: [{ text: "Hello from 2" }] } });
    expect(next.seed(3)).toBeUndefined();
  });

  it("marks restored and preview-lagging rooms stale until refreshed by note()", async () => {
    const { storage } = memory();
    const snapshot = createStateSnapshot({ storage, now: () => 5_000 });
    snapshot.note(
      home,
      2,
      state(2, {
        rooms: [
          { id: 1, name: "Main", busy: false, lastId: 10 },
          { id: 2, name: "Garden", busy: false, lastId: 200 },
        ] as never,
      }),
      null,
    );
    expect(snapshot.seed(2)?.stale).toBe(false);

    // Room 1's state reports a newer lastId for Room 2 than Room 2's cached chat (id 200).
    snapshot.note(
      home,
      1,
      state(1, {
        rooms: [
          { id: 1, name: "Main", busy: false, lastId: 100 },
          { id: 2, name: "Garden", busy: false, lastId: 201 },
        ] as never,
      }),
      null,
    );
    expect(snapshot.seed(2)?.stale).toBe(true);

    // Explicit markStale forces revalidation until the room is noted fresh again (including 304 same-object confirmation).
    const same = state(1);
    snapshot.note(home, 1, same, null);
    snapshot.markStale(1);
    expect(snapshot.seed(1)?.stale).toBe(true);
    snapshot.note(home, 1, same, null);
    expect(snapshot.seed(1)?.stale).toBe(false);

    snapshot.markStale();
    expect(snapshot.seed(1)?.stale).toBe(true);
    expect(snapshot.seed(2)?.stale).toBe(true);

    await snapshot.flush();
    const restored = createStateSnapshot({ storage });
    restored.preload();
    await restored.restore(home);
    // Restored rooms retain fresh status when previews match so launch skips refetching all cached rooms.
    expect(restored.seed(1)?.stale).toBe(false);
    expect(restored.seed(2)?.stale).toBe(false);
  });

  it("switches to a room shown before with its own chat and everyone's newest lists", () => {
    const snapshot = createStateSnapshot({ storage: memory().storage });
    snapshot.note(home, 1, state(1), null);
    snapshot.note(home, 2, state(2, { needs: { total: 3 } as never }), null);
    expect(snapshot.seed(1)!.state).toMatchObject({ room: 1, chat: [{ text: "Hello from 1" }], needs: { total: 3 } });
  });

  it("shows no turn, queue or unread mark that ended while nobody looked", async () => {
    const { storage } = memory();
    const running = state(1, {
      busy: true,
      unread: true,
      live: { doing: "Reading", text: "" } as never,
      queued: [{ id: 9, text: "next" }] as never,
      executions: [{ task: 4 }] as never,
      rooms: [{ id: 1, name: "Main", busy: true, doing: "Reading", working: ["assistant"] }] as never,
    });
    const first = createStateSnapshot({ storage });
    first.note(home, 1, running, null);
    expect(first.seed(1)!.state).toMatchObject({ busy: false, live: null, unread: false, queued: [] });
    await first.flush();
    const next = createStateSnapshot({ storage });
    // Its tag is for the state as the server sent it, so that is what is handed back with it.
    expect((await next.restore(home))!.state).toEqual(running);
    expect(next.seed(1)!.state).toMatchObject({ executions: [], rooms: [{ busy: false, doing: null, working: [] }] });
  });

  it("gives a room never opened the names around it, and none of another room's chat", () => {
    const snapshot = createStateSnapshot({ storage: memory().storage });
    expect(snapshot.around()).toBeUndefined();
    snapshot.note(home, 1, state(1, { busy: true, thread: { task: 3 } as never }), null);
    expect(snapshot.around()).toMatchObject({
      room: 1,
      chat: [],
      busy: false,
      thread: null,
      rooms: [{ name: "Main" }, { name: "Garden" }],
    });
  });

  it("is another server's or sign-in's never", async () => {
    const { disk, storage } = memory();
    const first = createStateSnapshot({ storage });
    first.note(home, 1, state(1), null);
    await first.flush();
    expect(await createStateSnapshot({ storage }).restore("server http://home.test 8")).toBeNull();
    expect(disk.text).toBeNull();

    first.note("server http://other.test 1", 2, state(2), null);
    expect(first.seed(1)).toBeUndefined();
  });

  it("clears memory and disk, also what was about to be written", async () => {
    const { disk, storage } = memory();
    const snapshot = createStateSnapshot({ storage });
    snapshot.note(home, 1, state(1), null);
    const writing = snapshot.flush();
    snapshot.note(home, 1, state(1), null);
    await snapshot.clear();
    await writing;
    await vi.advanceTimersByTimeAsync(writeAfterMs * 2);
    expect(disk.text).toBeNull();
    expect(snapshot.seed(1)).toBeUndefined();
  });

  it("writes a run of changes once, and an unchanged state not at all", async () => {
    const { disk, storage } = memory();
    const snapshot = createStateSnapshot({ storage });
    const same = state(1);
    for (let i = 0; i < 10; i += 1) snapshot.note(home, 1, state(1), null);
    snapshot.note(home, 1, same, null);
    await vi.advanceTimersByTimeAsync(writeAfterMs);
    expect(disk.writes).toBe(1);
    snapshot.note(home, 1, same, null);
    await snapshot.flush();
    expect(disk.writes).toBe(1);
  });

  it("stays bounded: the most recent rooms, and fewer when they are long", async () => {
    const { disk, storage } = memory();
    const snapshot = createStateSnapshot({ storage });
    for (let room = 1; room <= keptRooms + 3; room += 1) snapshot.note(home, room, state(room), null);
    expect(snapshot.seed(3)).toBeUndefined();
    expect(snapshot.seed(4)).toBeDefined();

    const long = "x".repeat(snapshotLimit / 4);
    for (let room = 1; room <= 6; room += 1) {
      snapshot.note(home, room, state(room, { chat: [{ id: room, mine: false, text: long, time: "" }] as never }), null);
    }
    await snapshot.flush();
    expect(disk.text!.length).toBeLessThanOrEqual(snapshotLimit);
    expect((await createStateSnapshot({ storage }).restore(home))!.chats.at(-1)![0]).toBe(6);
  });

  it("opens empty on a file it can't read, and removes it", async () => {
    for (const text of ["{ cut off", "null", '{"version":0}']) {
      const { disk, storage } = memory(text);
      const snapshot = createStateSnapshot({ storage });
      expect(await snapshot.restore(home)).toBeNull();
      expect(snapshot.ready.getState().ready).toBe(true);
      expect(disk.text).toBeNull();
    }
  });
});
