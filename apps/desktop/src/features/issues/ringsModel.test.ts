import { describe, expect, it } from "vitest";
import type { AgentRow, Issue, OpenSecondState, RoomRow } from "@/api/types.ts";
import { issueQuickChips } from "./IssueQuickChips.tsx";
import { isIssuesChannel, issuesChannelSummary, linkedIssueIdOf } from "./issuesChannel.ts";
import { findLocalDuplicates } from "./localDuplicates.ts";
import {
  buildTeammateRings,
  formatRingCounts,
  nextTeammateNeedingYou,
  resolveIssueAgentId,
  ringArcPaths,
  ringIssueStateOf,
} from "./ringsModel.ts";

function makeIssue(id: number, patch: Partial<Issue> = {}): Issue {
  return {
    id,
    key: `T-${id}`,
    title: `Issue ${id}`,
    status: "todo",
    owner: "assistant",
    priority: 0,
    today: false,
    updated: "2026-12-24T12:00:00Z",
    ...patch,
  };
}

const AGENTS: readonly AgentRow[] = [
  { id: "main", name: "Maya", principal: "Alex", room: 1, enabled: true, pendingApprovals: 0 },
  { id: "theo", name: "Theo", principal: "Alex", room: 11, enabled: true, pendingApprovals: 0 },
  { id: "elena", name: "Elena", principal: "Alex", room: 12, enabled: true, pendingApprovals: 0 },
  { id: "sam", name: "Sam", principal: "Alex", room: 13, enabled: true, pendingApprovals: 0 },
];

const ROOMS: readonly RoomRow[] = [
  { id: 1, name: "Maya", unread: 0, needs: 0, busy: false, active: true, space: 1 },
  { id: 11, name: "Theo", unread: 0, needs: 0, busy: false, active: true, space: 1, kind: "direct" },
  { id: 12, name: "Elena", unread: 0, needs: 0, busy: false, active: true, space: 1, kind: "direct" },
  { id: 13, name: "Sam", unread: 0, needs: 0, busy: false, active: true, space: 1, kind: "direct" },
  { id: 20, name: "product-launch", unread: 0, needs: 0, busy: false, active: true, space: 1, project: 20, kind: "ongoing" },
  { id: 21, name: "issues", unread: 0, needs: 0, busy: false, active: true, space: 1, project: 21, kind: "ongoing" },
];

describe("ringsModel", () => {
  it("classifies open issues strictly by live run truth and excludes findings, done, canceled, archived, and start failures from needs", () => {
    expect(ringIssueStateOf(makeIssue(1, { kind: "finding", status: "waiting" }))).toBeNull();
    expect(ringIssueStateOf(makeIssue(2, { status: "done" }))).toBeNull();
    expect(ringIssueStateOf(makeIssue(3, { status: "canceled" }))).toBeNull();
    expect(ringIssueStateOf(makeIssue(4, { status: "waiting", section: "archived" }))).toBeNull();
    expect(ringIssueStateOf(makeIssue(5, { status: "waiting" }))).toBe("needs");
    expect(ringIssueStateOf(makeIssue(6, { status: "todo" }), new Set([6]))).toBe("needs");
    expect(ringIssueStateOf(makeIssue(7, { status: "waiting", action: "Failed to start worker" }))).toBe("waiting");
    expect(
      ringIssueStateOf(
        makeIssue(8, { status: "working", live: { state: "running", alarm: false, run: { machine: "pc", thread: "r-8", worker: true } } }),
      ),
    ).toBe("moving");
    expect(ringIssueStateOf(makeIssue(81, { status: "working" }))).toBe("paused");
    expect(ringIssueStateOf(makeIssue(82, { status: "working", live: { state: "stalled", alarm: false } }))).toBe("paused");
    expect(ringIssueStateOf(makeIssue(83, { status: "working", live: { state: "between", alarm: false } }))).toBe("paused");
    expect(ringIssueStateOf(makeIssue(84, { status: "working", live: { state: "running", alarm: false, runner: "unit:build-job" } }))).toBe(
      "moving",
    );
    expect(
      ringIssueStateOf(
        makeIssue(85, {
          status: "working",
          live: {
            state: "scheduled",
            alarm: false,
            runner: "watch:12",
            watch: { id: 12, title: "CI", nextAt: "2026-12-24T12:05:00Z", every: 5 },
          },
        }),
      ),
    ).toBe("moving");
    expect(ringIssueStateOf(makeIssue(86, { status: "working" }), new Set(), new Set([86]))).toBe("moving");
    expect(ringIssueStateOf(makeIssue(87, { status: "working", threadRoom: 99 }), new Set(), new Set(), new Set([99]))).toBe("moving");
    expect(ringIssueStateOf(makeIssue(9, { status: "todo" }))).toBe("waiting");
  });

  it("attributes issues by explicit assignee, agent hint, DM host room, then main fallback", () => {
    expect(resolveIssueAgentId(makeIssue(1, { assigneeAgentId: "elena" }), AGENTS, ROOMS)).toBe("elena");
    expect(resolveIssueAgentId(makeIssue(2, { agent: "Theo" }), AGENTS, ROOMS)).toBe("theo");
    expect(resolveIssueAgentId(makeIssue(3, { channelId: 12 }), AGENTS, ROOMS)).toBe("elena");
    expect(resolveIssueAgentId(makeIssue(4, { owner: "assistant" }), AGENTS, ROOMS)).toBe("main");
  });

  it("formats exact spoken count grammar", () => {
    expect(formatRingCounts({ needs: 0, moving: 0, waiting: 0 })).toBe("Nothing open");
    expect(formatRingCounts({ needs: 1, moving: 1, waiting: 0 })).toBe("1 needs you, 1 working");
    expect(formatRingCounts({ needs: 0, moving: 0, paused: 2, waiting: 1 })).toBe("2 paused, 1 up next");
    expect(formatRingCounts({ needs: 2, moving: 0, waiting: 3 })).toBe("2 need you, 3 up next");
  });

  it("computes arc paths for 0, 1, 2, 6, and >6 segments", () => {
    expect(ringArcPaths([])).toEqual([]);
    expect(ringArcPaths(["needs"])).toHaveLength(1);
    const two = ringArcPaths(["waiting", "needs"]);
    expect(two.map((a) => a.state)).toEqual(["needs", "waiting"]);
    expect(ringArcPaths(["needs", "needs", "moving", "moving", "waiting", "waiting"])).toHaveLength(6);
    const collapsed = ringArcPaths(["needs", "needs", "needs", "moving", "paused", "waiting", "waiting"]);
    expect(collapsed.map((a) => a.state)).toEqual(["needs", "moving", "paused", "waiting"]);
  });

  it("builds teammate summaries from state and advances Next without looping", () => {
    const state = {
      rooms: [...ROOMS],
      agents: [...AGENTS],
      issues: [
        makeIssue(19, {
          assigneeAgentId: "theo",
          channelId: 20,
          status: "waiting",
          title: "Push tokens expire overnight on iOS",
          decision: { question: "Send to TestFlight?", options: ["Send it", "Not yet"], recommend: 0 },
        }),
        makeIssue(21, {
          assigneeAgentId: "theo",
          status: "working",
          title: "Faster start on Android",
          live: { state: "running", alarm: false, run: { machine: "pc", thread: "r-21", worker: true } },
        }),
        makeIssue(22, { assigneeAgentId: "main", status: "waiting", title: "Which search vendor?" }),
        makeIssue(24, { assigneeAgentId: "elena", status: "todo", title: "Empty screens for new Spaces" }),
        makeIssue(25, {
          assigneeAgentId: "sam",
          status: "working",
          title: "Stale task from last week",
          live: { state: "stalled", alarm: false },
        }),
      ],
      approvals: [],
    } as unknown as OpenSecondState;

    const rings = buildTeammateRings(state, 1, false);
    expect(rings.get("theo")?.countsText).toBe("1 needs you, 1 working");
    expect(rings.get("theo")?.issues[0]?.channelName).toBe("product-launch");
    expect(rings.get("theo")?.issues[0]?.options[0]).toEqual({ label: "Send it", choiceValue: "Send it", recommended: true });
    expect(rings.get("elena")?.countsText).toBe("1 up next");
    expect(rings.get("sam")?.movingCount).toBe(0);
    expect(rings.get("sam")?.pausedCount).toBe(1);
    expect(rings.get("sam")?.countsText).toBe("1 paused");
    expect(rings.get("sam")?.issues[0]?.body).toBe("Paused · no active run");

    const order = ["main", "theo", "elena", "sam"];
    expect(nextTeammateNeedingYou("theo", order, rings, new Set(["theo"]))).toBe("main");
    expect(nextTeammateNeedingYou("theo", order, rings, new Set(["theo", "main"]))).toBeNull();
  });

  it("uses the shared story text rule: hides raw briefs and live.doing, cleans markdown, and trims long title asides", () => {
    const rawBrief = `Backlog item for worker.\n\n- Check **draft notes** first.\n- Keep it short.`;
    const state = {
      rooms: ROOMS,
      agents: AGENTS,
      emberName: { name: "Maya", custom: true, at: null },
      issues: [
        makeIssue(30, {
          assigneeAgentId: "theo",
          status: "todo",
          title: "Shared calendar for both offices (two teams, one calendar, each in their own time zone)",
          body: rawBrief,
          live: { state: "idle", doing: "Reading prices.csv", statusSummary: "Waiting for **Elena's** notes." },
        }),
        makeIssue(31, {
          assigneeAgentId: "theo",
          status: "todo",
          title: "Backlog item with brief only",
          body: rawBrief,
          live: { state: "idle", statusSummary: "Not started" },
          last: "Moved to todo",
        }),
        makeIssue(32, {
          assigneeAgentId: "elena",
          owner: "owner",
          status: "todo",
          title: "Call the Toronto studio",
          body: "Confirm the **Monday** slot.",
        }),
      ],
      approvals: [],
    } as unknown as OpenSecondState;

    const rings = buildTeammateRings(state, 1, false);
    const theoById = new Map(rings.get("theo")!.issues.map((i) => [i.taskId, i]));
    expect(theoById.get(30)?.title).toBe("Shared calendar for both offices");
    expect(theoById.get(30)?.body).toBe("Waiting for Elena's notes.");
    expect(theoById.get(31)?.body).toBe("");
    expect(rings.get("elena")?.issues[0]?.body).toBe("Confirm the Monday slot.");
  });
});

describe("issuesChannel helpers", () => {
  it("recognizes ongoing # issues channels and formats summaries", () => {
    expect(isIssuesChannel({ name: "issues", task: null, kind: "ongoing" })).toBe(true);
    expect(isIssuesChannel({ name: "Issues", task: null, kind: "ongoing" })).toBe(true);
    expect(isIssuesChannel({ name: "issues", task: 12, kind: "ongoing" })).toBe(false);
    expect(isIssuesChannel({ name: "issues", task: null, kind: "direct" })).toBe(false);

    const issues = [
      makeIssue(1, { status: "waiting" }),
      makeIssue(2, { status: "waiting" }),
      makeIssue(3, { status: "working" }),
      makeIssue(4, { status: "done" }),
    ];
    expect(issuesChannelSummary(issues)).toEqual({
      openCount: 3,
      needsCount: 2,
      preview: "2 need you, 3 open",
    });
    expect(issuesChannelSummary([])).toEqual({
      openCount: 0,
      needsCount: 0,
      preview: "No open issues",
    });
    expect(issueQuickChips(AGENTS)).toEqual(["What is open?", "What needs me?", "What shipped?", "What is Theo on?"]);
  });

  it("finds likely duplicates locally and reads linked issue ids", () => {
    const issues = [
      makeIssue(19, { title: "Push tokens expire overnight on iOS", status: "waiting" }),
      makeIssue(9, { title: "Crash on sign-in", status: "done" }),
    ];
    const dups = findLocalDuplicates("My push tokens stopped expiring overnight", issues);
    expect(dups[0]?.id).toBe(19);
    expect(dups.find((d) => d.id === 9)).toBeUndefined();

    expect(
      linkedIssueIdOf({
        id: 1,
        mine: false,
        text: "Tracked",
        time: "9:00",
        at: "2026-12-24T09:00:00Z",
        threads: [{ room: 55, task: 19, key: "T-19", title: "Push", status: "waiting", replies: 0 }],
      }),
    ).toBe(19);
    expect(
      linkedIssueIdOf({
        id: 2,
        mine: false,
        text: "Card",
        time: "9:00",
        at: "2026-12-24T09:00:00Z",
        blocks: [
          {
            kind: "issue_card",
            payload: { taskId: 22, key: "T-22", title: "Vendor", status: "waiting" },
          },
        ],
      }),
    ).toBe(22);
  });
});
