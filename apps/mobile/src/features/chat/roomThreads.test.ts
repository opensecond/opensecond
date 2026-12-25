import { describe, expect, it } from "vitest";
import { ASSISTANT, OWNER, taskKey, type AnchorThread, type OpenSecondState, type Issue, type RoomRow } from "@/api";
import {
  ISSUES_THREAD_GROUPS,
  artifactLabel,
  listedSpaceIssues,
  listedThreads,
  roomThreadSummary,
  roomThreads,
  searchThreads,
  threadAge,
  threadSections,
  threadsTone,
  type ListedThread,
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
        // Done four hours ago: no longer live work.
        issue(21, { status: "done", updated: "2026-12-09T08:00:00Z" }),
        issue(22, { status: "working", live: { state: "running", alarm: false } }),
        issue(23, { owner: OWNER, threadRoom: 33 }),
        issue(25, { threadRoom: 5, status: "waiting", updated: "2026-12-09T10:00:00Z" }),
        // Done ten minutes ago: still shown, briefly.
        issue(26, { threadRoom: 5, status: "done", updated: "2026-12-09T11:50:00Z" }),
        // Every step done but not marked done: ready for review.
        issue(27, { threadRoom: 5, status: "working", plan: { done: 4, total: 4 } }),
        // Not started and paused: the backlog isn't live work.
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
    expect(threads.map((t) => roomThreadSummary(t))).toEqual([
      "Write the intro · 2/5",
      "Waiting for your reply",
      "Done",
      "Ready for review · 4/4",
      "Ready for review · 5/5",
    ]);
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

describe("the Threads page's list", () => {
  const art = (id: number, name: string, caption?: string) => ({ id, kind: "file", name, caption, url: `/api/artifacts/${id}`, at: "" });
  const state = {
    rooms: [
      room(1),
      room(5, { parent: 1 }),
      room(31, { parent: 5, task: 20 }),
      room(32, { parent: 5, task: 21 }),
      room(33, { parent: 5, task: 22 }),
      room(34, { parent: 5, task: 23 }),
      room(35, { parent: 5, task: 24 }),
      room(36, { parent: 5, task: 25 }),
      room(40, { parent: 6, task: 30 }),
    ],
    issues: [
      issue(20, {
        title: "Launch page",
        status: "working",
        live: { state: "running", alarm: false },
        plan: { done: 2, total: 5, current: { id: 1, title: "Write the intro", state: "doing" } },
        updated: "2026-12-09T11:58:00Z",
      }),
      issue(21, {
        title: "Pick a venue",
        status: "waiting",
        action: "Pick **one** of two venues in Toronto",
        updated: "2026-12-09T10:00:00Z",
        artifacts: [art(1, "venues.pdf"), art(2, "photos.zip"), art(3, "browser.log")],
      }),
      issue(22, { title: "Vendor shortlist", last: "Three vendors\n left", artifacts: [art(4, "shortlist.csv")] }),
      issue(23, { title: "Old logo", last: "Moved to working", plan: { done: 4, total: 4 } }),
      issue(24, { title: "Kickoff notes", status: "done", last: "Sent to the team", updated: "2026-12-07T09:00:00Z" }),
      // A plain task with no thread of its own is the backlog, not a thread.
      issue(26, { title: "Backlog item", status: "todo" }),
    ],
    taskThreads: [
      thread(20, 31),
      thread(21, 32, { status: "waiting", lastAt: "2026-12-09T10:30:00Z" }),
      thread(22, 33, { lastAt: "2026-12-07T12:00:00Z" }),
      thread(23, 34),
      thread(24, 35, { status: "done", lastAt: "2026-12-08T09:00:00Z" }),
      // Closed weeks ago: its task has left the state, its thread hasn't.
      thread(25, 36, { status: "done", title: "First draft", lastAt: "2026-11-09T09:00:00Z" }),
      thread(30, 40),
    ],
  } as unknown as OpenSecondState;
  const threads = listedThreads(state, 5, now);
  const titles = (list: readonly ListedThread[]) => list.map((t) => t.title);

  it("groups every thread of the room, and only this room's: Working, Waiting on you, Idle, then Resolved, folded", () => {
    const sections = threadSections(threads);
    expect(sections.map((s) => [s.label, titles(s.threads), s.collapsed])).toEqual([
      ["Working", ["Launch page"], false],
      ["Waiting on you", ["Pick a venue"], false],
      ["Idle", ["Old logo", "Vendor shortlist"], false],
      ["Resolved", ["Kickoff notes", "First draft"], true],
    ]);
    expect(threadSections([])).toEqual([]);
    expect(listedThreads(undefined, 5, now)).toEqual([]);
  });

  it("says each thread's live step, what it asks, or its latest word, never the system's own bookkeeping", () => {
    expect(Object.fromEntries(threads.map((t) => [t.title, t.line]))).toEqual({
      "Launch page": "Write the intro · 2/5",
      "Pick a venue": "Pick one of two venues in Toronto",
      "Vendor shortlist": "Three vendors left",
      "Old logo": "Ready for review",
      "Kickoff notes": "Sent to the team",
      "First draft": "Done",
    });
  });

  it("counts what a thread produced, without its run logs, and knows the conversation it opens", () => {
    const venue = threads.find((t) => t.task === 21)!;
    expect(venue).toMatchObject({ artifacts: 2, threadRoom: 32, lastAt: new Date("2026-12-09T10:30:00Z") });
    expect(threads.find((t) => t.task === 20)).toMatchObject({ artifacts: 0, threadRoom: 31 });
    expect(threads.find((t) => t.task === 25)).toMatchObject({ artifacts: 0, threadRoom: 36 });
    expect([artifactLabel(1), artifactLabel(62)]).toEqual(["1 artifact", "62 artifacts"]);
  });

  it("dots the button amber while one waits on you, even with another at work, blue for work alone, and nothing at rest", () => {
    expect(threadsTone(threads)).toBe("waiting");
    expect(threadsTone(threads.filter((t) => t.group !== "waiting"))).toBe("working");
    expect(threadsTone(threads.filter((t) => t.group === "idle" || t.group === "resolved"))).toBe("idle");
    expect(threadsTone([])).toBe("idle");
  });

  it("finds threads by any words of their title or line", () => {
    expect(titles(searchThreads(threads, "VENUE toronto"))).toEqual(["Pick a venue"]);
    expect(titles(searchThreads(threads, "sent"))).toEqual(["Kickoff notes"]);
    expect(searchThreads(threads, "  ")).toHaveLength(threads.length);
    expect(searchThreads(threads, "nothing like it")).toEqual([]);
  });

  it("keeps a server-confirmed running execution in working even when its plan is complete, and groups finished items cleanly", () => {
    const work = (id: string, st: string, extra: object = {}) => ({
      id,
      policy: "coding",
      state: st,
      room: 5,
      title: id,
      updated: "",
      ...extra,
    });
    const executions = [
      work("task:1", "running", { task: 1, planDone: 7, planTotal: 7, step: "Verifying final checks" }),
      work("task:2", "queued", { task: 2, planDone: 0, planTotal: 2 }),
      work("task:3", "finished", { task: 3, planDone: 5, planTotal: 5 }),
      work("task:4", "running", { task: 4, policy: "guarded", step: "Watching: CI checks · pending" }),
      work("task:5", "running", { task: 5, policy: "guarded", step: "Unit: deploy-job" }),
      work("session:r-1", "finished", { session: "r-1" }),
      work("session:r-2", "running", { session: "r-2", step: "Editing", place: "MacBook Pro" }),
    ];
    const live = listedThreads({ rooms: [room(5)], issues: [], executions } as unknown as OpenSecondState, 5, now);
    expect(Object.fromEntries(live.map((t) => [t.id, t.group]))).toEqual({
      "task:1": "working",
      "task:2": "working",
      "task:3": "idle",
      "task:4": "working",
      "task:5": "working",
      "session:r-1": "resolved",
      "session:r-2": "working",
    });
    expect(live.find((t) => t.id === "task:1")!.line).toBe("Verifying final checks · 7/7");
    expect(live.find((t) => t.id === "task:3")!.line).toBe("Ready for review");
    expect(live.find((t) => t.id === "task:4")!.line).toBe("Watching: CI checks · pending");
    expect(live.find((t) => t.id === "task:5")!.line).toBe("Unit: deploy-job");
    expect(live.find((t) => t.id === "session:r-2")!.line).toBe("Editing · MacBook Pro");
  });

  it("trusts canonical server threadGroup, surface, drawerLead, and statusSummary over local heuristics", () => {
    const canonicalExec = {
      id: "task:42",
      policy: "coding",
      state: "finished",
      task: 42,
      room: 5,
      title: "Canonical task",
      updated: "2026-12-09T11:00:00Z",
      threadGroup: "working",
      surface: "team_drawer",
      drawerLead: "eng-lead",
      statusSummary: "Server-computed live line",
    };
    const canonicalIssue = issue(42, {
      status: "done",
      live: {
        state: "done",
        alarm: false,
        threadGroup: "working",
        surface: "team_drawer",
        drawerLead: "eng-lead",
        statusSummary: "Server-computed live line",
      },
    });
    const canonicalAnchor = thread(43, 44, {
      status: "todo",
      replies: 5,
      threadGroup: "waiting",
      surface: "needs_you",
      statusSummary: "Approve anchor action",
    });
    const listed = listedThreads(
      {
        rooms: [room(5), room(44, { parent: 5, task: 43 })],
        issues: [canonicalIssue],
        taskThreads: [canonicalAnchor],
        executions: [canonicalExec],
      } as unknown as OpenSecondState,
      5,
      now,
    );
    const byId = Object.fromEntries(listed.map((t) => [t.id, t]));
    expect(byId["task:42"]).toMatchObject({
      group: "working",
      surface: "team_drawer",
      drawerLead: "eng-lead",
      line: "Server-computed live line",
    });
    expect(roomThreadSummary(byId["task:42"]!)).toBe("Server-computed live line");
    expect(byId["task:43"]).toMatchObject({
      group: "waiting",
      surface: "needs_you",
      line: "Approve anchor action",
    });
  });

  it("leaves your own waiting task at rest: only the assistant's waits on you", () => {
    const own = {
      ...state,
      issues: [issue(21, { owner: OWNER, status: "waiting" })],
      taskThreads: [thread(21, 32, { status: "waiting", replies: 2 })],
    } as OpenSecondState;
    expect(listedThreads(own, 5, now)).toMatchObject([{ group: "idle", line: "2 replies" }]);
  });

  it("says how long ago in as little as it takes", () => {
    const ago = (minutes: number) => threadAge(new Date(now.getTime() - minutes * 60_000), now);
    expect([0, 2, 60, 2 * 1440, 13 * 1440, 35 * 1440, 400 * 1440].map(ago)).toEqual(["now", "2m", "1h", "2d", "13d", "5w", "1y"]);
    expect(threadAge(null, now)).toBeNull();
  });

  it("lists Space issues grouped for All issues with Waiting on you first, live Working vs Paused, and assignee avatars", () => {
    const spaceState = {
      rooms: [room(1, { name: "Main" }), room(10, { name: "Maya", space: 1 })],
      agents: [{ id: "maya", name: "Maya", principal: "You", room: 10, dmRoomId: 10, enabled: true, pendingApprovals: 0 }],
      issues: [
        issue(1, { title: "Approve copy", status: "waiting", spaceId: 1, assigneeAgentId: "maya" } as Partial<Issue>),
        issue(2, {
          title: "Write tests",
          status: "working",
          spaceId: 1,
          assigneeAgentId: "maya",
          live: { state: "running", alarm: false, run: { machine: "pc", thread: "r-2", worker: true } },
        } as Partial<Issue>),
        issue(7, {
          title: "Stale working task",
          status: "working",
          spaceId: 1,
          assigneeAgentId: "maya",
          live: { state: "stalled", alarm: false },
        } as Partial<Issue>),
        issue(3, { title: "Later cleanup", status: "todo", spaceId: 1, assigneeAgentId: "main" } as Partial<Issue>),
        issue(4, { title: "Old bug", status: "done", spaceId: 1, assigneeAgentId: "maya" } as Partial<Issue>),
        issue(5, { title: "Other space", status: "waiting", spaceId: 2 }),
        issue(6, { title: "Finding", kind: "finding", status: "waiting", spaceId: 1 }),
      ],
    } as unknown as OpenSecondState;

    const all = listedSpaceIssues(spaceState, 1, new Set());
    const sections = threadSections(all, ISSUES_THREAD_GROUPS);
    expect(sections.map((s) => [s.label, s.threads.map((t) => t.title), s.collapsed])).toEqual([
      ["Waiting on you", ["Approve copy"], false],
      ["Working", ["Write tests"], false],
      ["Paused", ["Stale working task"], false],
      ["Up next", ["Later cleanup"], false],
      ["Resolved", ["Old bug"], true],
    ]);
    const pausedRow = all.find((i) => i.task === 7);
    expect(pausedRow).toMatchObject({ running: false, group: "paused", line: "Paused · no active run" });
    expect(all.find((i) => i.task === 1)).toMatchObject({ assigneeRole: "coder", assigneeName: "Maya" });
    expect(all.find((i) => i.task === 3)).toMatchObject({ assigneeRole: "lead", assigneeName: "Main" });
  });
});
