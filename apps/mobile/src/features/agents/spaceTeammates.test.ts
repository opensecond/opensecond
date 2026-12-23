import { describe, expect, it } from "vitest";
import type { Agent, OpenSecondState, Policy, RoomRow, SpaceView } from "@/api";
import { computeChatTopInset } from "@/features/chat/pinnedMessages";
import {
  adjustTeammateContext,
  adjustTeammatePrompt,
  approvalsSummary,
  avatarTileBg,
  calmStatus,
  chiefOfStaffOf,
  formatCompactUsd,
  groupTeammatesBySpace,
  humanRoleSummary,
  monthlyLimitSummary,
  newTeammateContext,
  newTeammatePrompt,
  resolveAgentSpaceId,
} from "./spaceTeammates";

function makeAgent(id: string, patch: Partial<Agent> = {}): Agent {
  return {
    id,
    name: id,
    principal: "owner",
    room: 2,
    enabled: true,
    pendingApprovals: 0,
    ...patch,
  };
}

const SPACES: SpaceView[] = [
  { id: 1, name: "Personal", kind: "personal", personal: true, createdAt: "2026-01-01T00:00:00Z" },
  { id: 2, name: "Northwind", kind: "shared", personal: false, createdAt: "2026-01-01T00:00:00Z" },
  { id: 9, name: "Scout Space", kind: "agent", personal: false, createdAt: "2026-01-01T00:00:00Z" },
];

const ROOMS: RoomRow[] = [
  { id: 1, name: "Ember", space: 1, active: true, unread: 0, needs: 0, busy: false },
  { id: 11, name: "Scout", space: 1, active: true, unread: 0, needs: 0, busy: false },
  { id: 12, name: "Coder", space: 2, active: true, unread: 0, needs: 0, busy: false },
];

describe("spaceTeammates helpers", () => {
  it("resolves Chief of Staff name and dmRoomId safely when legacy room is null", () => {
    const state = {
      emberName: { name: "Ember", custom: true, at: null },
      rooms: ROOMS,
      agents: [makeAgent("main", { name: "Ember", room: null, dmRoomId: 1 })],
    } as unknown as OpenSecondState;

    expect(chiefOfStaffOf(state)).toEqual({ id: "main", name: "Ember", room: 1 });
    expect(adjustTeammatePrompt(makeAgent("scout", { name: "Scout" }))).toBe("Adjust Scout: ");
    expect(adjustTeammatePrompt(makeAgent("main", { name: "Ember" }))).toBe("Adjust how you work: ");
    expect(newTeammatePrompt("Northwind")).toBe("Create a new teammate in Northwind: ");
  });

  it("groups teammates by Space with Personal first and Chief of Staff at top, ignoring agent pseudo-spaces", () => {
    const agents = [
      makeAgent("coder", { name: "Coder", room: 12, homeSpace: 2 }),
      makeAgent("scout", { name: "Scout", room: 11, homeSpace: 1 }),
      makeAgent("everyday", { name: "Everyday", room: 13 }),
      makeAgent("main", { name: "Ember", room: 1 }),
    ];

    expect(resolveAgentSpaceId(agents[0]!, ROOMS)).toBe(2);
    expect(resolveAgentSpaceId(agents[1]!, ROOMS)).toBe(1);
    expect(resolveAgentSpaceId(agents[3]!, ROOMS)).toBe(1);

    const groups = groupTeammatesBySpace(agents, SPACES, ROOMS, null);
    expect(groups.map((g) => g.spaceName)).toEqual(["Personal", "Northwind"]);
    expect(groups[0]!.teammates.map((a) => a.id)).toEqual(["main", "everyday", "scout"]);
    expect(groups[1]!.teammates.map((a) => a.id)).toEqual(["coder"]);

    const onlyWork = groupTeammatesBySpace(agents, SPACES, ROOMS, 2);
    expect(onlyWork).toHaveLength(1);
    expect(onlyWork[0]!.spaceName).toBe("Northwind");
    expect(onlyWork[0]!.teammates.map((a) => a.id)).toEqual(["coder"]);
  });

  it("keeps role summaries short and plain-English instead of dumping raw system prompts", () => {
    const longPrompt =
      "# System Role\n- You are a meticulous research specialist who searches flights, compares hotels, watches price drops, and sends crisp morning briefs every weekday.\nMore rules follow.";
    const summary = humanRoleSummary(makeAgent("scout", { name: "Scout", persona: longPrompt }));
    expect(summary.length).toBeLessThanOrEqual(78);
    expect(summary).not.toContain("#");
    expect(summary).not.toContain("\n");
    expect(summary).toContain("research specialist");

    expect(humanRoleSummary(makeAgent("main", { name: "Ember" }))).toBe("Coordinates your spaces, schedules, and teammates");
    expect(humanRoleSummary(makeAgent("coder", { name: "Coder" }))).toBe("Code, tests, and releases");
  });

  it("shows calm status only when paused, over limit, escalated, or waiting for OK", () => {
    expect(calmStatus(makeAgent("scout"))).toBeNull();
    expect(calmStatus(makeAgent("scout", { enabled: false }))).toEqual({ tone: "paused", label: "Paused" });
    expect(calmStatus(makeAgent("scout", { pendingApprovals: 1 }))).toEqual({ tone: "needs", label: "1 waiting for your OK" });
    expect(calmStatus(makeAgent("scout", { pendingApprovals: 3 }))).toEqual({ tone: "needs", label: "3 waiting for your OK" });
    expect(
      calmStatus(
        makeAgent("scout", {
          budget: { limitCents: 2500, ownSpentCents: 2500, subtreeSpentCents: 2500, utilizationPct: 100, brake: "hard_brake" },
        }),
      ),
    ).toEqual({ tone: "needs", label: "Monthly limit reached" });
  });

  it("formats compact USD monthly limits and human approval summaries", () => {
    expect(formatCompactUsd(2500)).toBe("$25");
    expect(formatCompactUsd(1250)).toBe("$12.50");

    expect(monthlyLimitSummary(makeAgent("scout"))).toBe("No limit");
    expect(monthlyLimitSummary(makeAgent("scout", { budgetLimitCents: 2500 }))).toBe("$25/mo · Pause if reached");
    expect(
      monthlyLimitSummary(
        makeAgent("scout", {
          budget: { limitCents: 2500, ownSpentCents: 2500, subtreeSpentCents: 2500, utilizationPct: 100, brake: "hard_brake" },
        }),
      ),
    ).toBe("$25/mo · Limit reached");

    expect(approvalsSummary(makeAgent("scout", { pendingApprovals: 2 }), [])).toBe("2 waiting for your OK");
    expect(approvalsSummary(makeAgent("scout"), [])).toBe("Asks before posting, messaging, or spending");
    const autoAll: Policy[] = [
      { kind: "post", approver: "none" },
      { kind: "send", approver: "none" },
      { kind: "merge", approver: "none" },
      { kind: "deploy", approver: "none" },
      { kind: "create", approver: "none" },
      { kind: "other", approver: "none" },
    ];
    expect(approvalsSummary(makeAgent("scout"), autoAll)).toBe("Only asks before spending, passwords, or acting as you");
  });

  it("builds W11 teammate contexts, warm avatar tile tints, and chat top inset clearance", () => {
    expect(adjustTeammateContext(makeAgent("scout", { name: "Scout" }), "Personal")).toEqual({
      kind: "adjust",
      agentId: "scout",
      agentName: "Scout",
      spaceName: "Personal",
    });
    expect(newTeammateContext("Northwind")).toEqual({ kind: "create", spaceName: "Northwind" });

    expect(avatarTileBg("lead", "light")).toBe("#FDF0D8");
    expect(avatarTileBg("scout", "dark")).toContain("rgba(");

    const layout = computeChatTopInset({
      barsTop: 96,
      hasTeammateContext: true,
      hasConnectionPill: true,
      connectionPillHeight: 40,
      pinnedCount: 1,
      pinnedBarHeight: 36,
      veilFade: 20,
    });
    expect(layout.teammateContextTop).toBe(96);
    expect(layout.connectionPillTop).toBe(130);
    expect(layout.threadPillsTop).toBe(170);
    expect(layout.pinnedBarTop).toBe(170);
    expect(layout.barsBottom).toBe(206);
    expect(layout.topInset).toBe(226);
  });
});
