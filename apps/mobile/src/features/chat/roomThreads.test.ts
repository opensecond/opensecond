import { describe, expect, it } from "vitest";
import { ASSISTANT, OWNER, taskKey, type AnchorThread, type OpenSecondState, type Issue, type RoomRow } from "@/api";
import {
  activeRoomThreads,
  liveKeys,
  roomIslandTone,
  roomThreadStep,
  roomThreadSummary,
  roomThreads,
  roomThreadsLine,
} from "./roomThreads";

const now = new Date("2026-12-09T12:00:00Z");

function issue(id: number, fields: Partial<Issue> = {}): Issue {
  return {
    id,
    key: taskKey(id),
    title: `Task ${id}`,
    owner: ASSISTANT,
    status: "todo",
    priority: 2,
    today: false,
    updated: "2026-12-09T11:00:00Z",
    ...fields,
  };
}

function room(id: number, fields: Partial<RoomRow> = {}): RoomRow {
  return { id, name: `Room ${id}`, unread: 0, needs: 0, busy: false, active: true, ...fields };
}

function thread(task: number, roomId: number, fields: Partial<AnchorThread> = {}): AnchorThread {
  return {
    room: roomId,
    task,
    key: taskKey(task),
    title: `Thread ${task}`,
    status: "todo",
    replies: 0,
    lastAt: "2026-12-09T11:00:00Z",
    ...fields,
  };
}

describe("a room's agent threads", () => {
  it("is empty for a room with none", () => {
    expect(roomThreads(undefined, 1, now)).toEqual([]);
    expect(roomThreads({ rooms: [room(1)], issues: [], taskThreads: [] } as unknown as OpenSecondState, 1, now)).toEqual([]);
  });

  it("lists only live work: running, then waiting on you, then just finished — never the backlog", () => {
    const state = {
      rooms: [room(5), room(31, { parent: 5, task: 20 }), room(32, { parent: 5, task: 21 }), room(40, { parent: 6, task: 22 })],
      issues: [
        issue(20, {
          status: "working",
          live: { state: "running", alarm: false },
          plan: { done: 2, total: 5, current: { id: 1, title: "Write the intro", state: "doing" } },
        }),
        // Done four hours ago: gone from the island.
        issue(21, { status: "done", updated: "2026-12-09T08:00:00Z" }),
        issue(22, { status: "working", live: { state: "running", alarm: false } }),
        issue(23, { owner: OWNER, threadRoom: 33 }),
        issue(25, { threadRoom: 5, status: "waiting", updated: "2026-12-09T10:00:00Z" }),
        // Done ten minutes ago: still shown, briefly.
        issue(26, { threadRoom: 5, status: "done", updated: "2026-12-09T11:50:00Z" }),
        // Every step done but not marked done: ready for review.
        issue(27, { threadRoom: 5, status: "working", plan: { done: 4, total: 4 } }),
        // Not started and paused: the backlog stays off the island.
        issue(28, { threadRoom: 5, status: "todo", plan: { done: 0, total: 4 } }),
        issue(30, { threadRoom: 5, status: "working", plan: { done: 2, total: 4 } }),
        // A run that says it runs with every step done is finished, not running.
        issue(29, {
          threadRoom: 5,
          status: "working",
          live: { state: "running", alarm: false },
          plan: { done: 5, total: 5 },
          updated: "2026-12-09T10:30:00Z",
        }),
      ],
      taskThreads: [thread(20, 31), thread(21, 32, { status: "done" }), thread(22, 40), thread(23, 5)],
    } as unknown as OpenSecondState;
    const threads = roomThreads(state, 5, now);
    expect(threads.map((t) => t.task)).toEqual([20, 25, 26, 27, 29]);
    expect(threads[0]).toMatchObject({ running: true, finished: false, planDone: 2, planTotal: 5, threadRoom: 31 });
    expect(threads[1]).toMatchObject({ waiting: true, finished: false, threadRoom: null });
    expect(threads.slice(2).every((t) => t.finished && !t.running && !t.waiting)).toBe(true);
    expect(roomThreadsLine(threads)).toBe("1 working · 5 threads");
    expect(roomThreadStep(threads[0]!)).toBe("2/5 · Write the intro");
    expect(roomThreadStep(threads[1]!)).toBe("Waiting on you");
    expect(roomThreadStep(threads[2]!)).toBe("Done");
    expect(roomThreadStep(threads[3]!)).toBe("4/4 · Ready for review");
    expect(threads.map((t) => roomThreadStep(t)).join("|")).not.toContain("Not started");
    expect(liveKeys(threads)).toEqual(["r:20", "w:25"]);
    // A thread waiting on you turns the island amber, even while another runs.
    expect(roomIslandTone(threads)).toBe("waiting");
    expect(roomIslandTone(threads.slice(0, 1))).toBe("working");
    expect(roomIslandTone(threads.slice(2))).toBe("idle");
    // The island keeps only what runs or waits; the finished stay in the Threads sheet.
    expect(activeRoomThreads(threads).map((t) => t.task)).toEqual([20, 25]);
  });

  it("puts nothing on the island for finished work: a finished plan never closed as done, or one a stale run still claims", () => {
    const work = (id: number, state: string, planDone: number, planTotal: number) => ({
      id: `task:${id}`,
      policy: "guarded",
      state,
      task: id,
      room: 5,
      title: `Task ${id}`,
      planDone,
      planTotal,
      updated: "2026-11-01T11:00:00Z",
    });
    const state = (executions: ReturnType<typeof work>[]) => ({ rooms: [room(5)], issues: [], executions }) as unknown as OpenSecondState;
    const old = [work(1, "finished", 7, 7), work(2, "finished", 3, 5), work(3, "running", 7, 7), work(4, "waiting", 7, 7)];
    expect(roomThreads(state(old), 5, now)).toHaveLength(4);
    expect(activeRoomThreads(roomThreads(state(old), 5, now))).toEqual([]);
    // Among them, what is under way still shows, running before waiting.
    const mixed = [...old, work(5, "waiting", 1, 4), work(6, "queued", 0, 2), work(7, "running", 2, 6), work(8, "running", 0, 0)];
    const shown = activeRoomThreads(roomThreads(state(mixed), 5, now));
    expect(shown.map((t) => t.waiting)).toEqual([false, false, false, true]);
    expect(shown.map((t) => t.task).sort()).toEqual([5, 6, 7, 8]);
  });

  it("formats conversational thread summaries without zeroed checklist counts", () => {
    expect(roomThreadSummary({ waiting: true, running: false, status: "waiting", step: null, planDone: 0, planTotal: 7 })).toBe(
      "Waiting for your reply",
    );
    expect(roomThreadSummary({ waiting: true, running: false, status: "waiting", step: null, planDone: null, planTotal: null })).toBe(
      "Waiting for your reply",
    );
    expect(roomThreadSummary({ waiting: true, running: false, status: "waiting", step: null, planDone: 1, planTotal: 3 })).toBe(
      "Waiting for your reply · 1/3",
    );
    expect(
      roomThreadSummary({ waiting: false, running: true, status: "working", step: "Write the intro", planDone: 2, planTotal: 5 }),
    ).toBe("Write the intro · 2/5");
    expect(roomThreadSummary({ waiting: false, running: true, status: "working", step: "Checking PRs", planDone: 0, planTotal: 5 })).toBe(
      "Checking PRs",
    );
    expect(
      roomThreadSummary({
        waiting: false,
        running: true,
        status: "working",
        step: "Editing",
        planDone: null,
        planTotal: null,
        place: "MacBook Pro",
        policy: "coding",
      }),
    ).toBe("Editing · MacBook Pro");
    expect(roomThreadSummary({ waiting: false, running: false, status: "working", step: null, planDone: 4, planTotal: 4 })).toBe(
      "Ready for review · 4/4",
    );
    expect(roomThreadSummary({ waiting: false, running: false, status: "done", step: null, planDone: null, planTotal: null })).toBe("Done");
  });
});
