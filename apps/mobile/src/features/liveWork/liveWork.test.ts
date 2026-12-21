import { describe, expect, it } from "vitest";
import { ASSISTANT, OWNER, taskKey, type OpenSecondState, type Issue, type RoomRow, type RunnerSession } from "@/api";
import { liveWork, liveWorkLabel, liveWorkLine, truncate, uncoveredWork } from "./liveWork";

function issue(id: number, fields: Partial<Issue> = {}): Issue {
  return {
    id,
    key: taskKey(id),
    title: `Task ${id}`,
    owner: ASSISTANT,
    status: "working",
    priority: 2,
    today: false,
    updated: "",
    ...fields,
  };
}

function room(id: number, fields: Partial<RoomRow> = {}): RoomRow {
  return { id, name: `Room ${id}`, unread: 0, needs: 0, busy: false, active: true, ...fields };
}

function session(id: string, fields: Partial<RunnerSession> = {}): RunnerSession {
  return {
    id,
    machine: "home",
    place: "home",
    title: `Run ${id}`,
    project: "",
    status: "running",
    updatedAt: "2026-12-09T10:00:00Z",
    doing: null,
    account: null,
    accountName: null,
    cwd: null,
    branch: null,
    ask: null,
    last: null,
    statusLine: null,
    since: "2026-12-09T09:48:00Z",
    direct: false,
    model: null,
    effort: null,
    question: null,
    tasks: [],
    room: 1,
    ...fields,
  } as RunnerSession;
}

const running = { state: "running", alarm: false, since: "2026-12-09T09:30:00Z" };

describe("live agent work", () => {
  it("is empty at rest, so the pill hides", () => {
    const state = {
      issues: [issue(1, { status: "todo" }), issue(2, { owner: OWNER, status: "todo" })],
      rooms: [room(1)],
    } as OpenSecondState;
    expect(liveWork(state)).toEqual([]);
    // Your own task with a session at work on it is work going on, like any other.
    const yours = { ...state, issues: [issue(2, { owner: OWNER, live: running })] } as OpenSecondState;
    expect(liveWork(yours).map((i) => i.key)).toEqual(["task:2"]);
    expect(liveWorkLabel(liveWork(state))).toBeNull();
    expect(liveWork(undefined)).toEqual([]);
  });

  it("lists running assistant tasks with their parent room, plan and step, then uncovered device runs", () => {
    const state = {
      rooms: [room(1, { name: "Main" }), room(5, { name: "Website", project: 2 }), room(30, { name: "Thread", parent: 5, task: 10 })],
      issues: [
        issue(10, {
          title: "Ship the pricing page",
          threadRoom: 30,
          live: running,
          plan: { done: 3, total: 7, current: { id: 4, title: "Write the tests", state: "doing" } },
        }),
        issue(11, { title: "Tidy the inbox", section: "running", pid: 2 }),
        issue(12, { title: "Waiting one", status: "waiting" }),
      ],
      sessions: [
        session("r-a", { tasks: [10] }),
        session("r-b", { title: "Clean up branches", doing: "Pruning" }),
        session("r-c", { status: "done" }),
      ],
      mySessions: [session("r-b")],
    } as OpenSecondState;
    // Newest first; r-a works on task 10, so it shows once, as that task.
    const items = liveWork(state);
    expect(items.map((i) => i.key)).toEqual(["session:r-b", "task:10", "task:11"]);
    const task = items.find((i) => i.key === "task:10")!;
    expect(task).toMatchObject({ room: 5, roomName: "Website", threadRoom: 30, planDone: 3, planTotal: 7, step: "Write the tests" });
    expect(items.find((i) => i.key === "task:11")).toMatchObject({ room: 5, roomName: "Website", threadRoom: null });
    expect(items[0]).toMatchObject({ kind: "session", room: 1, roomName: "Main", step: "Pruning", task: null });
    expect(liveWorkLabel(items)).toBe("3 working");
    expect(liveWorkLine(task, new Date("2026-12-09T10:00:00Z"))).toBe("3/7 · Write the tests · 30 min");
    // What the room's island already shows is not said again in the header.
    expect(uncoveredWork(items, ["task:10", "task:11"]).map((i) => i.key)).toEqual(["session:r-b"]);
    expect(
      uncoveredWork(
        items,
        items.map((i) => i.key),
      ),
    ).toEqual([]);
  });

  it("names the step when only one thing runs", () => {
    const state = {
      rooms: [room(1)],
      issues: [
        issue(1, {
          live: running,
          plan: { done: 1, total: 4, current: { id: 2, title: "Reading the codebase carefully", state: "doing" } },
        }),
      ],
    } as OpenSecondState;
    expect(liveWorkLabel(liveWork(state), 12)).toBe("1 working · Reading the…");
    expect(liveWorkLabel([{ ...liveWork(state)[0]!, step: null }])).toBe("1 working");
    const one = (step: string) => liveWorkLabel([{ ...liveWork(state)[0]!, step }], 16);
    expect(one("Running: Locate git repository and inspect status")).toBe("1 working · Locate git repo…");
    expect(one("running:  cargo test")).toBe("1 working · cargo test");
    expect(one("Running:")).toBe("1 working");
  });

  it("truncates with an ellipsis", () => {
    expect(truncate("short", 10)).toBe("short");
    expect(truncate("a much longer line", 8)).toBe("a much…");
  });
});
