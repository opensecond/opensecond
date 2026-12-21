import { describe, expect, it, vi } from "vitest";
import { createStore } from "zustand/vanilla";
import { ASSISTANT, taskKey, type Issue, type LiveActivityRegistration, type OpenSecondState, type RoomRow } from "@/api";
import type { SessionState } from "@/state/session";
import { fakeApi, json } from "@/test/fakes";
import {
  DONE_STAYS,
  createLiveActivitySync,
  startable,
  workFor,
  type LiveActivityContent,
  type LiveActivityKept,
  type LiveActivityListener,
  type LiveActivityPlatform,
} from "./liveActivity";

const NOW = Date.parse("2026-12-01T10:00:00Z");
const ago = (minutes: number) => new Date(NOW - minutes * 60_000).toISOString();

function issue(id: number, fields: Partial<Issue> = {}): Issue {
  return {
    id,
    key: taskKey(id),
    title: `Task ${id}`,
    owner: ASSISTANT,
    status: "working",
    priority: 0,
    today: false,
    updated: ago(1),
    ...fields,
  };
}

const running = { state: "running", alarm: false };
const plan = (done: number, title: string) => ({ done, total: 7, current: { id: done + 1, title, state: "doing" } });

function room(id: number, fields: Partial<RoomRow> = {}): RoomRow {
  return { id, name: `Room ${id}`, unread: 0, needs: 0, busy: false, active: true, ...fields };
}

const prefs = (more: Partial<NonNullable<RoomRow["notifications"]>>) => ({
  mode: "all",
  priority: "normal",
  sound: "default",
  preview: "full",
  ...more,
});

function stateOf(fields: Partial<OpenSecondState> = {}): OpenSecondState {
  const rooms = [room(1, { name: "OpenSecond" }), room(4, { name: "Northstar" }), room(9, { name: "API Migration", parent: 4 })];
  return { on: true, busy: false, room: 1, rooms, issues: [], features: ["live_activities"], ...fields } as OpenSecondState;
}

const measuring = issue(12, {
  title: "API Migration",
  channelId: 4,
  threadRoom: 9,
  agent: "Scout",
  live: running,
  plan: plan(3, "Measure `/api/state` payload & cache"),
});

interface Phone {
  enabled: boolean;
  refuses: boolean;
  screen: Map<string, LiveActivityContent | null>;
  calls: string[];
  platform: LiveActivityPlatform;
  readonly listener: LiveActivityListener;
  /** What was asked since the last look. */
  asked: () => string[];
}

/** An iPhone as the sync sees it: the activities on its screen, and what was asked of it in order. */
function iPhone({ enabled = true, shown = [] as string[] } = {}): Phone {
  const screen = new Map<string, LiveActivityContent | null>(shown.map((key) => [key, null]));
  const calls: string[] = [];
  let listener: LiveActivityListener | null = null;
  const phone: Phone = {
    enabled,
    refuses: false,
    screen,
    calls,
    platform: {
      enabled: () => phone.enabled,
      watch: (given) => {
        listener = given;
      },
      shown: () => [...screen.keys()],
      show: async (attributes, content) => {
        const key = attributes.taskId === undefined ? `room-${attributes.roomId}` : `task-${attributes.taskId}`;
        if (phone.refuses) return false;
        calls.push(`${screen.has(key) ? "update" : "start"} ${key} ${content.status}`);
        screen.set(key, content);
        return true;
      },
      end: async (key, content, keepSeconds) => {
        calls.push(`end ${key} ${content?.status ?? "-"} ${keepSeconds}`);
        screen.delete(key);
      },
      endAll: async () => {
        calls.push("end all");
        screen.clear();
      },
      env: async () => "production",
    },
    get listener() {
      return listener!;
    },
    asked: () => calls.splice(0),
  };
  return phone;
}

function setup({ phone = iPhone(), kept = null as LiveActivityKept | null, status = "signedIn" as SessionState["status"] } = {}) {
  const session = createStore(() => ({ status, serverUrl: "https://home.example.com", device: 1 }) as SessionState);
  const register = vi.fn(async (_: LiveActivityRegistration): Promise<unknown> => ({ ok: true }));
  const remove = vi.fn(async (_: string): Promise<unknown> => ({ ok: true }));
  const front = { active: true };
  let stored = kept;
  const sync = createLiveActivitySync({
    platform: phone.platform,
    register,
    remove,
    session,
    keep: {
      load: async () => stored,
      save: async (next) => {
        stored = next;
      },
    },
    active: () => front.active,
    now: () => NOW,
  });
  const settle = () => new Promise((resolve) => setTimeout(resolve, 0));
  return { sync, phone, session, register, remove, front, settle, stored: () => stored };
}

describe("what an activity shows", () => {
  it("is a task's name, the step it is on and how far it is, opening its thread", () => {
    expect(workFor(stateOf({ issues: [measuring] }), "task-12", NOW)).toEqual({
      key: "task-12",
      attributes: {
        roomId: 4,
        threadId: "9",
        taskId: 12,
        channelTitle: "Northstar",
        agentName: "Scout",
        deepLinkUrl: "opensecond://chat?room=9",
      },
      content: {
        title: "API Migration",
        stepTitle: "Measure /api/state payload & cache",
        status: "working",
        stepsDone: 3,
        stepsTotal: 7,
        updatedAtEpochSeconds: NOW / 1000,
      },
      over: null,
      starts: true,
    });
  });

  it("follows where the work is, the same way the server does", () => {
    const blocker = { done: 1, total: 3, blocker: "No access" };
    const cases: [Partial<Issue>, string, number | null, string | undefined][] = [
      [{ live: running }, "working", null, undefined],
      [{ live: { ...running, doing: "Reading the logs" } }, "working", null, "Reading the logs"],
      [{ live: { ...running, state: "stalled" } }, "working", null, undefined],
      [{ live: { ...running, state: "parked" } }, "done", 0, undefined],
      [{ live: { ...running, state: "scheduled" } }, "done", 0, undefined],
      [{ plan: blocker }, "blocked", null, "No access"],
      [{ live: { ...running, state: "between", blocked: true, waitingOn: "the build" } }, "blocked", null, "the build"],
      [{ status: "waiting", action: "Approve production deploy" }, "waiting", null, "Approve production deploy"],
      [{ status: "waiting", agent: "Scout" }, "working", null, undefined],
      [{ status: "done", plan: { done: 7, total: 7 } }, "done", DONE_STAYS, undefined],
      [{ status: "canceled" }, "done", 0, undefined],
      [{ status: "todo" }, "done", 0, undefined],
      [{ status: "todo", live: running }, "working", null, undefined],
      [{ kind: "finding" }, "done", 0, undefined],
    ];
    for (const [fields, status, over, step] of cases) {
      const work = workFor(stateOf({ issues: [issue(1, fields)] }), "task-1", NOW);
      if (work === undefined || work === "gone") throw new Error("no work");
      expect([work.content.status, work.over, work.content.stepTitle], JSON.stringify(fields)).toEqual([status, over, step]);
    }
  });

  it("is on one line, cut at 160 characters", () => {
    const work = workFor(stateOf({ issues: [issue(1, { title: `Two\n  lines ${"a".repeat(200)}` })] }), "task-1", NOW);
    const { title } = (work as { content: LiveActivityContent }).content;
    expect(title.startsWith("Two lines a")).toBe(true);
    expect([...title]).toHaveLength(160);
    expect(title.endsWith("…")).toBe(true);
  });

  it("hides what the room's preview hides", () => {
    const rooms = (preview: string) => [room(4, { name: "Northstar", notifications: prefs({ preview }) }), room(9)];
    const show = (preview: string) => workFor(stateOf({ issues: [measuring], rooms: rooms(preview) }), "task-12", NOW);
    expect(show("room_only")).toMatchObject({ attributes: { channelTitle: "Northstar" }, content: { title: "Northstar", stepsDone: 3 } });
    expect(show("hidden")).toMatchObject({
      attributes: { channelTitle: "OpenSecond", agentName: "OpenSecond" },
      content: { title: "OpenSecond", stepsDone: 3 },
    });
    for (const preview of ["room_only", "hidden"]) {
      expect(JSON.stringify(show(preview))).not.toMatch(/Measure|API Migration/);
    }
  });

  it("knows nothing of work the state doesn't speak of, and that work it lists no more is gone", () => {
    expect(workFor(stateOf({ issues: undefined }), "task-12", NOW)).toBeUndefined();
    expect(workFor(stateOf(), "task-12", NOW)).toBe("gone");
    expect(workFor(stateOf({ rooms: undefined }), "room-4", NOW)).toBeUndefined();
  });
});

describe("what gets an activity", () => {
  const keys = (state: OpenSecondState) => startable(state, NOW).map((work) => work.key);

  it("is what waits on you first, then what is blocked, then the newest work", () => {
    const issues = [
      issue(1, { live: running, updated: ago(9) }),
      issue(2, { live: running, updated: ago(2) }),
      issue(3, { plan: { done: 0, total: 2, blocker: "No access" } }),
      issue(4, { status: "waiting" }),
    ];
    expect(keys(stateOf({ issues }))).toEqual(["task-4", "task-3", "task-2", "task-1"]);
  });

  it("is not work that is over, has nothing to show, or stopped moving hours ago", () => {
    const issues = [
      issue(1, { status: "done" }),
      issue(2),
      issue(3, { status: "waiting", updated: ago(9 * 60) }),
      issue(4, { plan: plan(1, "Build"), updated: ago(9 * 60) }),
    ];
    expect(keys(stateOf({ issues }))).toEqual([]);
    expect(keys(stateOf({ issues: [issue(4, { plan: plan(1, "Build"), live: running, updated: ago(9 * 60) })] }))).toEqual(["task-4"]);
  });

  it("is not in a muted room, and only what matters in a room set to that", () => {
    const issues = [measuring, issue(13, { status: "waiting", channelId: 4 })];
    const inRoom = (notifications: RoomRow["notifications"]) => stateOf({ issues, rooms: [room(4, { notifications }), room(9)] });
    expect(keys(inRoom(prefs({ mode: "muted" })))).toEqual([]);
    expect(keys(inRoom(prefs({ mode: "important" })))).toEqual(["task-13"]);
    expect(keys(inRoom(prefs({ mutedUntil: NOW / 1000 + 60 })))).toEqual([]);
    expect(keys(inRoom(prefs({ mutedUntil: NOW / 1000 - 60 })))).toEqual(["task-13", "task-12"]);
    // The thread muted alone, in a room that isn't.
    expect(keys(stateOf({ issues: [measuring], rooms: [room(4), room(9, { notifications: prefs({ mode: "muted" }) })] }))).toEqual([]);
  });

  it("is a long turn in a room without a task, not a short one or a task's own room", () => {
    const turn = (seconds: number, fields: Partial<OpenSecondState> = {}) =>
      stateOf({ room: 4, live: { text: "", doing: "Reading", startedAt: ago(seconds / 60) }, ...fields });
    expect(keys(turn(30))).toEqual(["room-4"]);
    expect(startable(turn(30), NOW)[0]).toMatchObject({
      attributes: { roomId: 4, deepLinkUrl: "opensecond://chat?room=4" },
      content: { title: "Northstar", stepTitle: "Reading", status: "working" },
    });
    expect(keys(turn(5))).toEqual([]);
    expect(keys(turn(30, { room: 9, issues: [{ ...measuring, live: null, plan: null }] }))).toEqual([]);
  });
});

describe("the sync", () => {
  it("starts an activity, updates it when the work moves, and leaves it a while when it is done", async () => {
    const { sync, phone } = setup();
    await sync.sync(stateOf({ issues: [measuring] }));
    expect(phone.asked()).toEqual(["start task-12 working"]);
    await sync.sync(stateOf({ issues: [{ ...measuring }] }));
    expect(phone.asked()).toEqual([]);
    await sync.sync(stateOf({ issues: [{ ...measuring, plan: plan(4, "Ship it") }] }));
    expect(phone.asked()).toEqual(["update task-12 working"]);
    expect(phone.screen.get("task-12")).toMatchObject({ stepTitle: "Ship it", stepsDone: 4 });
    await sync.sync(stateOf({ issues: [{ ...measuring, status: "done" }] }));
    expect(phone.asked()).toEqual([`end task-12 done ${DONE_STAYS}`]);
    await sync.sync(stateOf({ issues: [{ ...measuring, status: "done" }] }));
    expect(phone.asked()).toEqual([]);
  });

  it("takes one the server started as its own, and drops one whose task is no more", async () => {
    const { sync, phone } = setup({ phone: iPhone({ shown: ["task-12", "task-77"] }) });
    await sync.sync(stateOf({ issues: [measuring] }));
    expect(phone.asked()).toEqual(["update task-12 working", "end task-77 - 0"]);
  });

  it("keeps to three at a time, what waits on you first, and never ends one to make room", async () => {
    const { sync, phone } = setup();
    const issues = [1, 2, 3, 4].map((id) => issue(id, { live: running, updated: ago(id) }));
    await sync.sync(stateOf({ issues }));
    expect(phone.asked()).toEqual(["start task-1 working", "start task-2 working", "start task-3 working"]);
    const asking = issues.map((each) => (each.id === 4 ? { ...each, status: "waiting" as const } : each));
    await sync.sync(stateOf({ issues: asking }));
    expect(phone.asked()).toEqual([]);
    await sync.sync(stateOf({ issues: asking.map((each) => (each.id === 1 ? { ...each, status: "done" as const } : each)) }));
    expect(phone.asked()).toEqual([`end task-1 done ${DONE_STAYS}`, "start task-4 waiting"]);
  });

  it("starts none behind the scenes or when they are off, but still brings the running ones in line", async () => {
    const { sync, phone, front } = setup({ phone: iPhone({ shown: ["task-12"] }) });
    front.active = false;
    await sync.sync(stateOf({ issues: [measuring, issue(13, { status: "waiting" })] }));
    expect(phone.asked()).toEqual(["update task-12 working"]);
    front.active = true;
    phone.enabled = false;
    await sync.sync(stateOf({ issues: [measuring, issue(13, { status: "waiting" })] }));
    expect(phone.asked()).toEqual([]);
  });

  it("tries again with the next state when the iPhone refused", async () => {
    const { sync, phone } = setup();
    phone.refuses = true;
    await sync.sync(stateOf({ issues: [measuring] }));
    phone.refuses = false;
    await sync.sync(stateOf({ issues: [measuring] }));
    expect(phone.asked()).toEqual(["start task-12 working"]);
  });

  it("ends a room's activity when its turn is over, whichever room the state is for", async () => {
    const { sync, phone } = setup({ phone: iPhone({ shown: ["room-4"] }) });
    await sync.sync(stateOf({ rooms: [room(1), room(4, { busy: true })] }));
    expect(phone.asked()).toEqual(["update room-4 working"]);
    await sync.sync(stateOf({ rooms: [room(1), room(4)] }));
    expect(phone.asked()).toEqual([`end room-4 done ${DONE_STAYS}`]);
  });

  it("doesn't bring back one you swiped away while its work goes on, and tells the server", async () => {
    const { sync, phone, remove, settle, stored } = setup();
    await sync.sync(stateOf({ issues: [measuring] }));
    phone.listener.onToken("task-12", "aa");
    await settle();
    phone.screen.delete("task-12");
    phone.listener.onDismissed("task-12");
    expect(remove).toHaveBeenCalledWith("task-12");
    phone.asked();
    await sync.sync(stateOf({ issues: [{ ...measuring, plan: plan(5, "Ship it") }] }));
    expect(phone.asked()).toEqual([]);
    expect(stored()?.seen).toEqual(["task-12"]);
    // Its work over, a new round of it shows again.
    await sync.sync(stateOf({ issues: [{ ...measuring, status: "done" }] }));
    expect(stored()?.seen).toEqual([]);
    await sync.sync(stateOf({ issues: [measuring] }));
    expect(phone.asked()).toEqual(["start task-12 working"]);
  });

  it("remembers over a launch one that left the screen while the app was closed", async () => {
    const { sync, phone } = setup({ kept: { seen: ["task-12"], served: true } });
    await sync.sync(stateOf({ issues: [measuring] }));
    expect(phone.asked()).toEqual([]);
  });

  it("skips the states overtaken while it works", async () => {
    const { sync, phone } = setup();
    const first = sync.sync(stateOf({ issues: [measuring] }));
    const later = [4, 5, 6].map((done) => sync.sync(stateOf({ issues: [{ ...measuring, plan: plan(done, `Step ${done}`) }] })));
    await Promise.all([first, ...later]);
    expect(phone.screen.get("task-12")?.stepsDone).toBe(6);
    expect(phone.calls.length).toBeLessThanOrEqual(2);
  });
});

describe("the push tokens", () => {
  it("go to the server once, the start token and each activity's, when it takes them", async () => {
    const { sync, phone, register, settle } = setup();
    await sync.start();
    phone.listener.onStartToken("aa");
    await settle();
    expect(register).not.toHaveBeenCalled();
    await sync.sync(stateOf({ features: ["scope_rosters"] }));
    expect(register).not.toHaveBeenCalled();
    await sync.sync(stateOf({ issues: [measuring] }));
    phone.listener.onToken("task-12", "bb");
    await settle();
    await sync.sync(stateOf({ issues: [measuring] }));
    phone.listener.onToken("task-12", "bb");
    phone.listener.onToken("task-12", "cc");
    await settle();
    expect(register.mock.calls.map(([each]) => each)).toEqual([
      { token: "aa", env: "production" },
      { token: "bb", env: "production", activityKey: "task-12" },
      { token: "cc", env: "production", activityKey: "task-12" },
    ]);
  });

  it("go at once when the server's push wakes the app, before any state is read", async () => {
    const { sync, phone, register, settle } = setup({ kept: { seen: [], served: true }, phone: iPhone({ shown: ["task-12"] }) });
    await sync.start();
    phone.listener.onToken("task-12", "bb");
    await settle();
    expect(register).toHaveBeenCalledWith({ token: "bb", env: "production", activityKey: "task-12" });
  });

  it("go again with the next state when the server didn't take them", async () => {
    const { sync, phone, register, settle } = setup({ kept: { seen: [], served: true } });
    register.mockRejectedValueOnce(new Error("offline"));
    await sync.start();
    phone.listener.onStartToken("aa");
    await settle();
    await sync.sync(stateOf());
    expect(register).toHaveBeenCalledTimes(2);
  });

  it("wait for the sign-in, and go again to the next server", async () => {
    const { sync, phone, session, register, settle } = setup({ kept: { seen: [], served: true }, status: "signedOut" });
    await sync.start();
    phone.listener.onStartToken("aa");
    await settle();
    expect(register).not.toHaveBeenCalled();
    session.setState({ status: "signedIn" });
    await settle();
    expect(register).toHaveBeenCalledTimes(1);
    session.setState({ serverUrl: "https://other.example.com" });
    await sync.sync(stateOf());
    expect(register).toHaveBeenCalledTimes(2);
    // Paired again with the same one: it knows this iPhone as another device.
    session.setState({ device: 2 });
    await sync.sync(stateOf());
    expect(register).toHaveBeenCalledTimes(3);
  });

  it("and the activities end with the session", async () => {
    const { sync, phone, session, register, settle, stored } = setup();
    await sync.sync(stateOf({ issues: [measuring] }));
    phone.asked();
    session.setState({ status: "signedOut" });
    await settle();
    expect(phone.asked()).toEqual(["end all"]);
    expect(stored()).toEqual({ seen: [], served: false });
    await sync.sync(stateOf({ issues: [measuring] }));
    phone.listener.onToken("task-12", "bb");
    await settle();
    expect(phone.asked()).toEqual([]);
    expect(register).not.toHaveBeenCalled();
  });
});

describe("without ActivityKit", () => {
  it("shows nothing and sends nothing", async () => {
    const none: LiveActivityPlatform = {
      enabled: () => false,
      watch: () => undefined,
      shown: () => [],
      show: vi.fn(async () => false),
      end: vi.fn(async () => undefined),
      endAll: async () => undefined,
      env: async () => "production",
    };
    const { sync, register } = setup({ phone: { ...iPhone(), platform: none } });
    await sync.sync(stateOf({ issues: [measuring] }));
    expect(none.show).not.toHaveBeenCalled();
    expect(none.end).not.toHaveBeenCalled();
    expect(register).not.toHaveBeenCalled();
  });
});

describe("the server's routes", () => {
  it("take a token, and forget an activity by its key", async () => {
    const { server, api } = fakeApi();
    server.on("POST", "/api/push/live-activity", () => json(200, { ok: true }));
    server.on("DELETE", "/api/push/live-activity", () => json(200, { ok: true }));
    await api.devices.registerLiveActivity({ token: "aa", env: "sandbox", activityKey: "task-12" });
    await api.devices.removeLiveActivity("task-12");
    const [registered, removed] = server.to("/api/push/live-activity");
    expect(registered).toMatchObject({ method: "POST", body: { token: "aa", env: "sandbox", activityKey: "task-12" } });
    expect(removed).toMatchObject({ method: "DELETE" });
    expect(removed?.url.search).toBe("?activityKey=task-12");
  });
});
