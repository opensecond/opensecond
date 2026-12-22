import { describe, expect, it } from "vitest";
import { ASSISTANT, OWNER, type AgentRow, type Approval, type OpenSecondState, type RoomRow, type WorkRow } from "@/api";
import { needsCount, needsRows } from "@/features/needsYou/model";
import { goalColors } from "@/theme/goalColors";
import {
  dayFromNow,
  foldedRooms,
  mainRoomOf,
  openRooms,
  roomColor,
  roomNeeds,
  roomNeedsTo,
  roomPreview,
  roomsSections,
  shortAgo,
  splitAgentRooms,
} from "./rooms";
import { opensecondStatus } from "./status";

const room = (id: number, extra: Partial<RoomRow> = {}): RoomRow => ({
  id,
  name: `R${id}`,
  project: id,
  unread: 0,
  needs: 0,
  busy: false,
  active: true,
  ...extra,
});

const ask = (id: string, fields: Partial<WorkRow> = {}): WorkRow => ({
  id,
  kind: "task",
  title: id,
  who: "You",
  state: "waiting",
  ...fields,
});

describe("rooms", () => {
  it("counts each room's asks from the rows the Needs you badge counts, so they add up to it", () => {
    const now = new Date("2026-11-24T12:00:00");
    const rooms = [
      room(1, { project: null }),
      room(2, { project: 20 }),
      room(3, { project: 30, active: false, status: "paused" }),
      room(4, { project: 40, active: false, status: "archived" }),
    ];
    const rows = [
      ask("task:1", { task: 1, pid: 20 }),
      ask("task:7", { task: 7, pid: 20 }),
      // Not on Needs you (no task of its own), so in no room either.
      ask("thread:a", { kind: "thread", pid: 20 }),
      ask("task:2", { task: 2, pid: null }),
      // An archived project's room isn't in the switcher: its asks are Main's.
      ask("task:3", { task: 3, pid: 40 }),
      // A project the state has no room for.
      ask("task:4", { task: 4, pid: 99 }),
      // Later (a paused project's, or more than a month out) is counted nowhere.
      ask("task:5", { task: 5, pid: 30, paused: true }),
      ask("task:6", { task: 6, pid: 20, decideBy: "2027-03-01" }),
    ];
    const state = { working: rows, issues: [] } as unknown as OpenSecondState;
    const counts = roomNeeds(rooms, needsRows(state, new Set()), now);
    expect(Object.fromEntries(counts)).toEqual({ 1: 3, 2: 2 });
    const badge = needsCount(state, new Set(), now);
    expect([...counts.values()].reduce((a, b) => a + b, 0)).toBe(badge);
  });

  it("lists each agent's room apart, under the agent's name, never as Main; the default agent stays Main", () => {
    const rooms = [room(1, { project: null }), room(2), room(9, { project: null, name: "client-a", unread: 2 })];
    const agents: AgentRow[] = [
      { id: "main", name: "OpenSecond", principal: "the owner", room: 1, enabled: true, pendingApprovals: 0 },
      { id: "client-a", name: "Example helper", principal: "Example Ltd", room: 9, enabled: true, pendingApprovals: 1 },
      // Its room isn't in the state's rooms (yet): it's listed all the same, as off.
      { id: "client-b", name: "Other helper", principal: "Example Co", room: 12, enabled: false, pendingApprovals: 0 },
    ];
    const split = splitAgentRooms(rooms, agents);
    expect(split.rooms.map((r) => r.id)).toEqual([1, 2]);
    expect(split.agents.map((a) => [a.room.id, a.room.name, a.agent.id])).toEqual([
      [9, "Example helper", "client-a"],
      [12, "Other helper", "client-b"],
    ]);
    expect(split.agents[0]!.room.unread).toBe(2);
    expect(split.agents[1]!.room).toMatchObject({ unread: 0, needs: 0, busy: false, active: false });
    expect(splitAgentRooms(rooms, undefined).rooms).toHaveLength(3);
  });

  it("counts an approval waiting on you in its agent's room, the default agent's in Main's, so they add up to the badge", () => {
    const now = new Date("2026-11-24T12:00:00");
    const rooms = [room(1, { project: null }), room(2, { project: 20 }), room(9, { project: null })];
    const agents: AgentRow[] = [
      { id: "main", name: "OpenSecond", principal: "the owner", room: 1, enabled: true, pendingApprovals: 1 },
      { id: "client-a", name: "Example helper", principal: "Example Ltd", room: 9, enabled: true, pendingApprovals: 3 },
    ];
    const pending = (id: number, agent: string, waitsOnOwner = true): Approval => ({
      id,
      agent,
      kind: "post",
      target: "example blog",
      summary: "A post",
      payloadHash: "cd".repeat(32),
      approver: waitsOnOwner ? "owner" : "example-lead",
      waitsOnOwner,
      state: "pending",
      createdAt: "2026-11-24T10:00:00.000Z",
    });
    const approvals = [pending(1, "client-a"), pending(2, "client-a"), pending(3, "client-a", false), pending(4, "main")];
    const rows = [ask("task:1", { task: 1, pid: 20 })];
    const state = { working: rows, issues: [], approvals, agents } as unknown as OpenSecondState;
    const counts = roomNeeds(rooms, needsRows(state, new Set()), now, approvals, agents);
    expect(Object.fromEntries(counts)).toEqual({ 1: 1, 2: 1, 9: 2 });
    expect([...counts.values()].reduce((a, b) => a + b, 0)).toBe(needsCount(state, new Set(), now));
  });

  it("keeps Main and active rooms open, folds paused ones, leaves archived out", () => {
    const rooms = [
      room(1, { project: null, active: false }),
      room(2),
      room(3, { active: false, status: "paused" }),
      room(4, { active: false, status: "archived" }),
    ];
    expect(openRooms(rooms).map((r) => r.id)).toEqual([1, 2]);
    expect(foldedRooms(rooms).map((r) => r.id)).toEqual([3]);
  });

  it("previews the last line without its marks", () => {
    expect(roomPreview(room(2, { last: "- **Done**: the [PR](https://x.y)", lastMine: true }))).toBe("You: Done: the PR");
    expect(roomPreview(room(2, { last: "" }))).toBeNull();
  });

  it("says when, short", () => {
    const now = Date.parse("2026-11-24T12:00:00Z");
    expect(shortAgo("2026-11-24T11:59:30Z", now)).toBe("now");
    expect(shortAgo("2026-11-24T11:58:00Z", now)).toBe("2m");
    expect(shortAgo("2026-11-24T09:00:00Z", now)).toBe("3h");
    expect(shortAgo(null, now)).toBeNull();
    expect(dayFromNow(7, new Date(2026, 10, 28))).toBe("2026-12-05");
  });
});

describe("roomsSections", () => {
  it("puts the agents after the paused rooms by default", () => {
    expect(roomsSections(true, "below")).toEqual(["open", "paused", "agents"]);
  });

  it("puts the agents before the paused rooms when asked", () => {
    expect(roomsSections(true, "above")).toEqual(["open", "agents", "paused"]);
  });

  it("leaves the agents out while they are hidden, wherever they would sit", () => {
    expect(roomsSections(false, "below")).toEqual(["open", "paused"]);
    expect(roomsSections(false, "above")).toEqual(["open", "paused"]);
  });
});

describe("opensecondStatus", () => {
  const state = (extra: Partial<OpenSecondState> = {}) => ({ on: true, tasks: [], ...extra }) as OpenSecondState;

  it("says what OpenSecond is doing", () => {
    expect(opensecondStatus(undefined, false, false).text).toBe("Connecting…");
    expect(opensecondStatus(state(), false, true)).toEqual({ text: "Offline", tone: "warning" });
    expect(opensecondStatus(state(), false, false).text).toBe("Ready");
    expect(opensecondStatus(state({ on: false }), false, false).text).toBe("Paused");
    const jobs = [{ id: "a", description: "", type: "", status: "running", startedAt: "" }];
    expect(opensecondStatus(state({ tasks: jobs }), true, false).text).toBe("Working… · 1 job");
  });

  it("warns as the quota runs low, red when it's out", () => {
    const now = Date.parse("2026-11-24T12:00:00Z");
    expect(opensecondStatus(state({ account: { used5h: 0.85, used7d: 0.9 } }), false, false, undefined, now)).toEqual({
      text: "Ready · 90% of weekly used",
      tone: "warning",
    });
    expect(opensecondStatus(state({ account: { used5h: 0.97 } }), false, false, undefined, now).tone).toBe("danger");
    expect(opensecondStatus(state({ account: { limitedUntil: "2026-11-24T14:00:00Z" } }), false, false, undefined, now).text).toMatch(
      /^Out of quota until/,
    );
  });

  it("leaves Claude's quota out of a room thinking with another provider", () => {
    const now = Date.parse("2026-11-24T12:00:00Z");
    const runtime = (driver: "claude" | "acp") => ({ driver });
    const out = state({ account: { used5h: 0.97, limitedUntil: "2026-11-24T14:00:00Z" } });
    expect(opensecondStatus(out, false, false, runtime("acp"), now)).toEqual({ text: "Ready", tone: "secondary" });
    const jobs = [{ id: "a", description: "", type: "", status: "running", startedAt: "" }];
    const low = state({ tasks: jobs, account: { used5h: 0.9 } });
    expect(opensecondStatus(low, true, false, runtime("acp"), now).text).toBe("Working… · 1 job");
    expect(opensecondStatus(low, true, false, { driver: "claude", used5h: 90 }, now).text).toBe("Working… · 1 job · 90% of 5-hour used");
    expect(opensecondStatus(out, false, false, null, now).text).toMatch(/^Out of quota until/);
  });
});

describe("roomColor", () => {
  const inGoal = (goal: number | null) => room(5, { project: 3, goal });
  const goals = [
    { id: 7, title: "Ship", why: "", rank: 1, week: { [OWNER]: 0, [ASSISTANT]: 0 } },
    { id: 8, title: "Learn", why: "", rank: 9, week: { [OWNER]: 0, [ASSISTANT]: 0 } },
  ];
  it("takes its goal's color by rank, round the seven, and gray without one", () => {
    const light = goalColors("light");
    expect(roomColor(inGoal(7), goals, light)).toBe("#B45A00");
    expect(roomColor(inGoal(8), goals, light)).toBe("#21803A");
    expect(roomColor(inGoal(null), goals, light)).toBe("#6E6E73");
    expect(roomColor(inGoal(99), goals, light)).toBe("#6E6E73");
  });

  it("follows dark mode", () => {
    expect(roomColor(inGoal(7), goals, goalColors("dark"))).toBe("#FF9F0A");
    expect(goalColors("dark").ranks).toHaveLength(goalColors("light").ranks.length);
  });
});

describe("the rooms' counts against the server's one count", () => {
  const split = new Map([
    [1, 3],
    [2, 2],
  ]);
  const total = (counts: Map<number, number>) => [...counts.values()].reduce((a, b) => a + b, 0);

  it("puts what the split counts short in Main's room, so they add up to the badge", () => {
    const counts = roomNeedsTo(split, 8, 1);
    expect(Object.fromEntries(counts)).toEqual({ 1: 6, 2: 2 });
    expect(total(counts)).toBe(8);
  });

  it("takes what it counts over from Main's first, then the others", () => {
    expect(Object.fromEntries(roomNeedsTo(split, 4, 1))).toEqual({ 1: 2, 2: 2 });
    expect(Object.fromEntries(roomNeedsTo(split, 1, 1))).toEqual({ 1: 0, 2: 1 });
    expect(total(roomNeedsTo(split, 0, 1))).toBe(0);
  });

  it("leaves the split as it is on an older server (no total)", () => {
    expect(Object.fromEntries(roomNeedsTo(split, null, 1))).toEqual({ 1: 3, 2: 2 });
  });

  it("finds Main's room: not an agent's", () => {
    const rooms = [room(1, { project: null }), room(9, { project: null, name: "client-a" })];
    const agents: AgentRow[] = [
      { id: "main", name: "OpenSecond", principal: "the owner", room: 1, enabled: true, pendingApprovals: 0 },
      { id: "client-a", name: "Example helper", principal: "Example Ltd", room: 9, enabled: true, pendingApprovals: 0 },
    ];
    const reversed = [room(9, { project: null, name: "client-a" }), room(1, { project: null })];
    expect(mainRoomOf(reversed, agents)).toBe(1);
    expect(mainRoomOf(rooms, agents)).toBe(1);
  });

  it("hides task thread and direct DM rooms from open, folded, and agent switcher lists while resolving direct Main", () => {
    const rooms = [
      room(1, { project: null, kind: "direct", visibility: "private" }),
      room(2),
      room(3, { active: false, status: "paused" }),
      room(40, { parent: 2, task: 12, anchor: 9 }),
      room(41, { active: false, status: "paused", parent: 2, task: 13 }),
      room(50, { name: "Scout DM", kind: "direct", visibility: "private" }),
    ];
    const agents: AgentRow[] = [
      { id: "main", name: "OpenSecond", principal: "owner", room: 1, dmRoomId: 1, enabled: true, pendingApprovals: 0 },
    ];
    expect(mainRoomOf(rooms, agents)).toBe(1);
    expect(openRooms(rooms).map((r) => r.id)).toEqual([2]);
    expect(foldedRooms(rooms).map((r) => r.id)).toEqual([3]);
    expect(splitAgentRooms(rooms, agents).rooms.map((r) => r.id)).toEqual([2, 3]);
  });
});
