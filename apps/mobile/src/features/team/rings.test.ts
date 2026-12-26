import { describe, expect, it } from "vitest";
import type { AgentRow, Issue, OpenSecondState, RoomRow } from "@/api";
import {
  MAX_RING_SEGMENTS,
  buildGroupRings,
  buildTeammateRings,
  compressRingStates,
  resolveIssueAgentId,
  ringAccessibilityLabel,
  ringArcSegments,
  ringIssueStateOf,
} from "./rings";

const room = (id: number, extra: Partial<RoomRow> = {}): RoomRow => ({
  id,
  name: `R${id}`,
  unread: 0,
  needs: 0,
  busy: false,
  active: true,
  ...extra,
});

const agent = (id: string, dmRoomId: number, name: string): AgentRow => ({
  id,
  name,
  principal: "You",
  room: dmRoomId,
  dmRoomId,
  enabled: true,
  pendingApprovals: 0,
});

const issue = (id: number, extra: Partial<Issue> = {}): Issue => ({
  id,
  key: `T-${id}`,
  title: `Issue ${id}`,
  owner: "assistant",
  status: "todo",
  priority: 2,
  today: false,
  updated: "2026-12-24T12:00:00Z",
  ...extra,
});

const liveRun = (machine = "pc", thread = "r-1") => ({
  state: "running" as const,
  alarm: false,
  run: { machine, thread, worker: true },
});

describe("teammate issue rings", () => {
  it("classifies waiting, live-moving, paused-working, up-next, and excludes findings/done/canceled/archived", () => {
    expect(ringIssueStateOf(issue(1, { status: "waiting" }), new Set())).toBe("needs");
    expect(ringIssueStateOf(issue(1, { status: "waiting" }), new Set([1]))).toBe("waiting");
    expect(ringIssueStateOf(issue(2, { status: "working", live: liveRun("pc", "r-2") }), new Set())).toBe("moving");
    expect(ringIssueStateOf(issue(20, { status: "working" }), new Set())).toBe("paused");
    expect(ringIssueStateOf(issue(21, { status: "working", live: { state: "stalled", alarm: false } }), new Set())).toBe("paused");
    expect(ringIssueStateOf(issue(22, { status: "working", live: { state: "between", alarm: false } }), new Set())).toBe("paused");
    expect(
      ringIssueStateOf(issue(23, { status: "working", live: { state: "running", alarm: false, runner: "unit:job" } }), new Set()),
    ).toBe("moving");
    expect(ringIssueStateOf(issue(24, { status: "working" }), new Set(), new Set(), new Set([24]))).toBe("moving");
    expect(ringIssueStateOf(issue(25, { status: "working", threadRoom: 77 }), new Set(), new Set(), new Set(), new Set([77]))).toBe(
      "moving",
    );
    expect(ringIssueStateOf(issue(3, { status: "todo" }), new Set())).toBe("waiting");
    expect(ringIssueStateOf(issue(4, { kind: "finding", status: "waiting" }), new Set())).toBeNull();
    expect(ringIssueStateOf(issue(5, { status: "done" }), new Set())).toBeNull();
    expect(ringIssueStateOf(issue(6, { status: "canceled" }), new Set())).toBeNull();
    expect(ringIssueStateOf(issue(7, { section: "archived" }), new Set())).toBeNull();
  });

  it("ignores worker start failures when flagging needs-you segments", () => {
    const failed = issue(9, { status: "waiting", action: "Worker failed to start" });
    expect(ringIssueStateOf(failed, new Set())).toBe("waiting");
  });

  it("builds spoken labels that never rely on color alone", () => {
    expect(ringAccessibilityLabel("Maya", { needs: 1, moving: 2, waiting: 0 })).toBe("Maya, 1 needs you, 2 working");
    expect(ringAccessibilityLabel("Maya", { needs: 0, moving: 0, paused: 2, waiting: 1 })).toBe("Maya, 2 paused, 1 up next");
    expect(ringAccessibilityLabel("Theo", { needs: 0, moving: 0, waiting: 3 })).toBe("Theo, 3 up next");
    expect(ringAccessibilityLabel("Sam", { needs: 0, moving: 0, waiting: 0 })).toBe("Sam, no open issues");
  });

  it("compresses long segment lists to MAX_RING_SEGMENTS while preserving every active state", () => {
    const many = [
      ...Array.from({ length: 10 }, () => "waiting" as const),
      ...Array.from({ length: 5 }, () => "moving" as const),
      "paused" as const,
      "needs" as const,
    ];
    const compressed = compressRingStates(many);
    expect(compressed).toHaveLength(MAX_RING_SEGMENTS);
    expect(compressed[0]).toBe("needs");
    expect(compressed).toContain("moving");
    expect(compressed).toContain("paused");
    expect(compressed).toContain("waiting");
  });

  it("computes single-segment and multi-segment arc dash arrays cleanly", () => {
    const single = ringArcSegments(["needs"], 27);
    expect(single).toHaveLength(1);
    expect(single[0]!.dashOffset).toBe(0);

    const multi = ringArcSegments(["waiting", "needs", "moving"], 27);
    expect(multi.map((s) => s.state)).toEqual(["needs", "moving", "waiting"]);
    expect(multi[0]!.dashOffset).toBeLessThan(0);
    expect(multi[1]!.dashOffset).toBeLessThan(multi[0]!.dashOffset);
  });

  it("attributes issues via assigneeAgentId, agent name/id, DM host room, then main fallback", () => {
    const agents = [agent("maya", 10, "Maya"), agent("theo", 11, "Theo")];
    const rooms = [room(1, { name: "Main" }), room(10, { name: "Maya" }), room(11, { name: "Theo" }), room(20, { parent: 11, task: 4 })];
    expect(resolveIssueAgentId(issue(1, { assigneeAgentId: "maya" } as Partial<Issue>), agents, rooms)).toBe("maya");
    expect(resolveIssueAgentId(issue(2, { agent: "Theo" }), agents, rooms)).toBe("theo");
    expect(resolveIssueAgentId(issue(3, { threadRoom: 20 }), agents, rooms)).toBe("theo");
    expect(resolveIssueAgentId(issue(4, { owner: "assistant" }), agents, rooms)).toBe("main");
  });

  it("builds per-teammate ring summaries scoped by Space with ordered issues and approval needs", () => {
    const state = {
      rooms: [room(1, { name: "Main" }), room(10, { name: "Maya", space: 1 }), room(11, { name: "Theo", space: 2 })],
      agents: [agent("maya", 10, "Maya"), agent("theo", 11, "Theo")],
      emberName: { name: "Spark", custom: true },
      issues: [
        issue(101, {
          title: "Approve release notes",
          status: "waiting",
          spaceId: 1,
          assigneeAgentId: "maya",
          decision: { question: "Send release notes?", options: ["Send it", "Leave it"], recommend: 0 },
        } as Partial<Issue>),
        issue(102, {
          title: "Polish onboarding",
          status: "working",
          spaceId: 1,
          assigneeAgentId: "maya",
          live: liveRun("pc", "r-102"),
        } as Partial<Issue>),
        issue(104, {
          title: "Old zombie task",
          status: "working",
          spaceId: 1,
          assigneeAgentId: "maya",
          live: { state: "stalled", alarm: false },
        } as Partial<Issue>),
        issue(103, { title: "Run migration", status: "todo", spaceId: 2, assigneeAgentId: "theo" } as Partial<Issue>),
      ],
      approvals: [{ id: 50, state: "pending", waitsOnOwner: true, task: 103, agent: "theo" }],
    } as unknown as OpenSecondState;

    const space1 = buildTeammateRings(state, new Set(), 1);
    expect(space1.get("maya")).toMatchObject({
      needsCount: 1,
      movingCount: 1,
      pausedCount: 1,
      waitingCount: 0,
      spokenLabel: "Maya, 1 needs you, 1 working, 1 paused",
    });
    expect(space1.get("maya")!.issues.map((i) => i.taskId)).toEqual([101, 102, 104]);
    expect(space1.get("maya")!.issues[2]!.body).toBe("Paused · no active run");
    expect(space1.get("maya")!.issues[0]!.options[0]).toEqual({ label: "Send it", choiceValue: "Send it", recommended: true });
    expect(space1.get("theo")!.issues).toEqual([]);

    const allSpaces = buildTeammateRings(state, new Set(), null);
    expect(allSpaces.get("theo")!.needsCount).toBe(1);
    expect(allSpaces.get("theo")!.spokenLabel).toBe("Theo, 1 needs you");
  });

  it("never lights up movingCount when an agent only has stale status=working tasks", () => {
    const state = {
      rooms: [room(1, { name: "Main" }), room(10, { name: "Maya", space: 1 })],
      agents: [agent("maya", 10, "Maya")],
      issues: [
        issue(201, {
          title: "Stopped days ago",
          status: "working",
          spaceId: 1,
          assigneeAgentId: "maya",
          live: { state: "stalled", alarm: false },
        } as Partial<Issue>),
      ],
      approvals: [],
    } as unknown as OpenSecondState;

    const rings = buildTeammateRings(state, new Set(), 1);
    expect(rings.get("maya")).toMatchObject({
      needsCount: 0,
      movingCount: 0,
      pausedCount: 1,
      waitingCount: 0,
      spokenLabel: "Maya, 1 paused",
    });
    expect(rings.get("maya")!.issues.map((i) => i.state)).toEqual(["paused"]);
  });

  it("never prints raw briefs or live.doing tool noise, prefers statusSummary, and cleans markdown", () => {
    const longBrief = `Backlog note for the worker.\n\n- Do not touch billing.\n- Check **draft notes** first.`;
    const state = {
      rooms: [room(1, { name: "Main" }), room(10, { name: "Maya", space: 1 })],
      agents: [agent("maya", 10, "Maya")],
      issues: [
        issue(201, {
          title: "Shared calendar for both offices (two teams, one calendar, each in their own time zone)",
          status: "todo",
          assigneeAgentId: "maya",
          body: longBrief,
          live: { state: "idle", doing: "Reading prices.csv", statusSummary: "Waiting for Theo's **list**." },
        } as Partial<Issue>),
        issue(202, {
          title: "Spring price list",
          status: "working",
          assigneeAgentId: "maya",
          body: longBrief,
          live: { ...liveRun("pc", "r-202"), doing: "Reading prices.csv" },
          last: "New York is done.",
        } as Partial<Issue>),
        issue(203, {
          title: "Unclaimed item with only a brief",
          status: "todo",
          assigneeAgentId: "maya",
          body: longBrief,
          live: { state: "idle", statusSummary: "Not started" },
          last: "Moved to todo",
        } as Partial<Issue>),
        issue(204, {
          title: "Personal errand",
          owner: "owner",
          status: "todo",
          assigneeAgentId: "maya",
          body: "Bring the **sample cards** on Monday.",
        } as Partial<Issue>),
      ],
      approvals: [],
    } as unknown as OpenSecondState;

    const maya = buildTeammateRings(state, new Set(), 1).get("maya")!;
    const byId = new Map(maya.issues.map((i) => [i.taskId, i]));

    expect(byId.get(201)?.title).toBe("Shared calendar for both offices");
    expect(byId.get(201)?.body).toBe("Waiting for Theo's list.");
    expect(byId.get(202)?.body).toBe("New York is done.");
    expect(byId.get(203)?.body).toBe("");
    expect(byId.get(204)?.body).toBe("Bring the sample cards on Monday.");
  });
});

describe("group issue rings", () => {
  it("attributes open issues to host groups via channelId, threadRoom, and pid, and aggregates Space issues on # issues", () => {
    const state = {
      rooms: [
        room(1, { name: "Main", space: 1 }),
        room(10, { name: "Maya", space: 1 }),
        room(20, { name: "product-launch", space: 1, project: 5 }),
        room(21, { name: "issues", space: 1 }),
        room(22, { name: "issues", space: 2 }),
        room(23, { name: "book-club", space: 1 }),
        room(40, { name: "Push fix", parent: 20, task: 302 }),
      ],
      agents: [agent("maya", 10, "Maya")],
      issues: [
        issue(301, {
          key: "OS-301",
          title: "Release decision",
          status: "waiting",
          spaceId: 1,
          channelId: 20,
          assigneeAgentId: "maya",
        } as Partial<Issue>),
        issue(302, {
          key: "OS-302",
          title: "Push fix",
          status: "working",
          spaceId: 1,
          threadRoom: 40,
          live: liveRun("pc", "r-302"),
        } as Partial<Issue>),
        issue(303, {
          key: "OS-303",
          title: "Smoke check",
          status: "todo",
          spaceId: 1,
          pid: 5,
        } as Partial<Issue>),
        issue(304, { key: "OS-304", title: "Already done", status: "done", spaceId: 1, channelId: 20 } as Partial<Issue>),
        issue(305, { key: "OS-305", title: "Canceled item", status: "canceled", spaceId: 1, channelId: 20 } as Partial<Issue>),
        issue(306, { key: "OS-306", title: "Archived item", section: "archived", spaceId: 1, channelId: 20 } as Partial<Issue>),
        issue(307, { key: "OS-307", title: "Finding", kind: "finding", status: "waiting", spaceId: 1, channelId: 20 } as Partial<Issue>),
        issue(308, { key: "OS-308", title: "Space 2 issue", status: "todo", spaceId: 2 } as Partial<Issue>),
      ],
      approvals: [],
    } as unknown as OpenSecondState;

    const groups = buildGroupRings(state, new Set(), null);
    const launch = groups.get(20)!;
    expect(launch).toMatchObject({
      room: 20,
      name: "product-launch",
      isIssues: false,
      needsCount: 1,
      movingCount: 1,
      pausedCount: 0,
      waitingCount: 1,
      spokenLabel: "product-launch, 1 needs you, 1 working, 1 up next",
    });
    expect(launch.issues.map((i) => i.state)).toEqual(["needs", "moving", "waiting"]);

    const space1Issues = groups.get(21)!;
    expect(space1Issues.isIssues).toBe(true);
    expect(space1Issues.issues.map((i) => i.taskId)).toEqual([301, 302, 303]);

    const space2Issues = groups.get(22)!;
    expect(space2Issues.issues.map((i) => i.taskId)).toEqual([308]);

    const empty = groups.get(23)!;
    expect(empty.issues).toEqual([]);
    expect(empty.spokenLabel).toBe("book-club, no open issues");
  });
});
