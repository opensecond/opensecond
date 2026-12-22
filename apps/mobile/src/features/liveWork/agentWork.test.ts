import { describe, expect, it } from "vitest";
import { ASSISTANT, taskKey, type OpenSecondState, type Execution, type Issue, type RoomRow, type RunnerSession } from "@/api";
import { roomThreadSummary, roomThreads } from "@/features/chat/roomThreads";
import { agentWork } from "./agentWork";

const now = new Date("2026-12-09T12:00:00Z");
const updated = "2026-12-09T11:00:00Z";

function room(id: number, fields: Partial<RoomRow> = {}): RoomRow {
  return { id, name: `Room ${id}`, unread: 0, needs: 0, busy: false, active: true, ...fields };
}

function issue(id: number, fields: Partial<Issue> = {}): Issue {
  return { id, key: taskKey(id), title: `Task ${id}`, owner: ASSISTANT, status: "working", priority: 2, today: false, updated, ...fields };
}

function session(id: string, fields: Partial<RunnerSession> = {}): RunnerSession {
  return {
    id,
    machine: "pc",
    place: "Workstation",
    title: `Session ${id}`,
    project: "",
    status: "running",
    updatedAt: updated,
    doing: "Running: pnpm test",
    tasks: [],
    room: 1,
    direct: false,
    ...fields,
  } as RunnerSession;
}

// Main, and a project's room under it: on a live server every top-level room's parent is Main.
const rooms = [room(1, { name: "Main" }), room(14, { name: "Website", parent: 1, project: 12 })];

describe("one list of agent work (ADR 0044)", () => {
  it("reads the server's list: a room's threads are its part of it, running first", () => {
    const executions: Execution[] = [
      {
        id: "task:501",
        policy: "guarded",
        state: "running",
        task: 501,
        room: 14,
        title: "Worker task",
        step: "Run the tests",
        planDone: 1,
        planTotal: 4,
        updated,
      },
      {
        id: "task:502",
        policy: "coding",
        state: "running",
        task: 502,
        session: "r-502",
        room: 14,
        title: "Coding task",
        step: "Running: cargo build",
        place: "Workstation",
        updated,
      },
      {
        id: "session:r-9",
        policy: "direct",
        state: "running",
        session: "r-9",
        room: 14,
        title: "My session",
        step: "Editing",
        place: "MacBook Pro",
        updated,
      },
      { id: "task:503", policy: "guarded", state: "waiting", task: 503, room: 14, title: "Asks you", updated },
    ];
    const state = { rooms, issues: [issue(501), issue(502), issue(503, { status: "waiting" })], executions } as OpenSecondState;
    expect(agentWork(state, now).map((w) => w.state)).toEqual(["running", "running", "running", "waiting"]);
    const threads = roomThreads(state, 14, now);
    expect(threads.map((t) => t.id)).toEqual(["task:501", "task:502", "session:r-9", "task:503"]);
    expect(roomThreadSummary(threads[1]!)).toBe("Running: cargo build · Workstation");
    expect(roomThreadSummary(threads[2]!)).toBe("Editing · MacBook Pro");
    expect(roomThreadSummary(threads[0]!)).toBe("Run the tests · 1/4");
    expect(threads[2]).toMatchObject({ task: null, session: "r-9", running: true });
    expect(roomThreads(state, 1, now)).toEqual([]);
  });

  it("builds the same list for an older server: a linked session folds into its task, in its project's room", () => {
    const state = {
      rooms,
      issues: [
        issue(701, { pid: 12, threadRoom: 17, plan: { done: 2, total: 5, current: { id: 3, title: "Check contrast", state: "doing" } } }),
        issue(702, { pid: 12, status: "todo" }),
      ],
      sessions: [session("r-a", { tasks: [701] }), session("r-b", { status: "completed" })],
      mySessions: [session("r-me", { direct: true, room: 14, place: "MacBook Pro", doing: "Editing" })],
    } as OpenSecondState;
    const work = agentWork(state, now);
    expect(work.map((w) => w.id).sort()).toEqual(["session:r-me", "task:701"]);
    expect(work.find((w) => w.id === "task:701")).toMatchObject({
      room: 14,
      state: "running",
      policy: "coding",
      session: "r-a",
      place: "Workstation",
      step: "Check contrast",
    });
    expect(work.find((w) => w.id === "session:r-me")).toMatchObject({ room: 14, policy: "direct" });
    expect(roomThreads(state, 14, now)).toHaveLength(2);
  });

  it("keeps active runs at 6/6 and active watch/unit runners in running, routes channelId tasks, and guards stale overlays", () => {
    const state = {
      rooms,
      issues: [
        issue(801, {
          channelId: 14,
          plan: { done: 6, total: 6 },
          live: { state: "running", alarm: false, doing: "Running tests", run: { machine: "pc", thread: "r-801", worker: false } },
        }),
        issue(802, {
          channelId: 14,
          plan: { done: 6, total: 6 },
          live: { state: "running", alarm: false, doing: "Starting worker…" },
        }),
        issue(803, {
          channelId: 14,
          live: {
            state: "scheduled",
            alarm: false,
            runner: "watch:7",
            doing: "Watching: CI checks · pending",
            watch: { id: 7, title: "CI checks", nextAt: "2026-12-09T12:05:00Z", every: 5, note: "pending" },
          },
        }),
        issue(804, {
          channelId: 14,
          live: { state: "running", alarm: false, runner: "unit:deploy-job", doing: "Unit: deploy-job" },
        }),
      ],
      sessions: [],
      mySessions: [],
    } as unknown as OpenSecondState;

    const work = agentWork(state, now);
    const byId = Object.fromEntries(work.map((w) => [w.id, w]));
    expect(byId["task:801"]).toMatchObject({ state: "running", room: 14 });
    expect(byId["task:802"]).toMatchObject({ state: "finished", room: 14 });
    expect(byId["task:803"]).toMatchObject({ state: "running", room: 14, step: "Watching: CI checks · pending" });
    expect(byId["task:804"]).toMatchObject({ state: "running", room: 14, step: "Unit: deploy-job" });
  });

  it("propagates canonical supervision fields straight from server executions", () => {
    const executions: Execution[] = [
      {
        id: "task:901",
        policy: "guarded",
        state: "waiting",
        task: 901,
        room: 14,
        title: "Escalated check",
        updated,
        workState: "escalated",
        threadGroup: "waiting",
        threadState: "waiting",
        surface: "needs_you",
        drawerLead: "eng-lead",
        statusLabel: "Needs you",
        statusSummary: "Approve rollout?",
      },
    ];
    const work = agentWork({ rooms, issues: [], executions } as unknown as OpenSecondState, now);
    expect(work[0]).toMatchObject({
      workState: "escalated",
      threadGroup: "waiting",
      surface: "needs_you",
      drawerLead: "eng-lead",
      statusSummary: "Approve rollout?",
    });
  });
});
