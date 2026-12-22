import { afterEach, describe, expect, it, vi } from "vitest";
import type { Agent, OpenSecondState, Policy, RoomRow, SpaceView } from "@/api/types.ts";
import {
  adjustTeammateContext,
  adjustTeammatePrompt,
  approvalsSummary,
  calmStatusOf,
  chiefOfStaffOf,
  formatCompactUsd,
  groupAgentsBySpace,
  humanRoleSummary,
  monthlyLimitSummary,
  newTeammateContext,
  newTeammatePrompt,
  openChiefWithDraft,
  resolveAgentSpaceId,
  waitingSummaryOf,
} from "./spaceTeammates.ts";
import { clearTeammateChatContext, resetTeammateChatContexts, setTeammateChatContext } from "./teammateChatContext.ts";

afterEach(() => resetTeammateChatContexts());

function makeAgent(id: string, patch: Partial<Agent> = {}): Agent {
  return {
    id,
    name: id,
    principal: "owner",
    room: 2,
    homeSpace: 1,
    principalKind: "internal_specialist",
    enabled: true,
    pendingApprovals: 0,
    ...patch,
  };
}

const SPACES: SpaceView[] = [
  { id: 1, name: "Personal", slug: "personal", kind: "personal", personal: true, createdAt: "" },
  { id: 2, name: "Northwind", slug: "northwind", kind: "shared", personal: false, createdAt: "" },
  { id: 9, name: "Scout Space", slug: "scout", kind: "agent", personal: false, createdAt: "" },
];

const ROOMS: RoomRow[] = [
  { id: 1, name: "Ember", space: 1, unread: 0, needs: 0, busy: false, active: true },
  { id: 11, name: "Scout", space: 1, unread: 0, needs: 0, busy: false, active: true },
  { id: 12, name: "Coder", space: 2, unread: 0, needs: 0, busy: false, active: true },
];

describe("desktop spaceTeammates helpers", () => {
  it("resolves Chief of Staff and conversational composer prompts", () => {
    const state = {
      emberName: { name: "Ember", custom: true, at: null },
      rooms: ROOMS,
      agents: [makeAgent("main", { name: "Ember", room: 1 })],
    } as unknown as OpenSecondState;

    expect(chiefOfStaffOf(state)).toEqual({ id: "main", name: "Ember", room: 1 });
    expect(adjustTeammatePrompt(makeAgent("scout", { name: "Scout" }))).toBe("Adjust Scout: ");
    expect(adjustTeammatePrompt(makeAgent("main", { name: "Ember" }))).toBe("Adjust how you work: ");
    expect(newTeammatePrompt("Northwind")).toBe("Create a new teammate in Northwind: ");
  });

  it("groups teammates by Space with Personal first and Chief of Staff at top", () => {
    const agents = [
      makeAgent("coder", { name: "Coder", room: 12, homeSpace: 2 }),
      makeAgent("scout", { name: "Scout", room: 11, homeSpace: 1 }),
      makeAgent("main", { name: "Ember", room: 1, homeSpace: 1 }),
    ];

    expect(resolveAgentSpaceId(agents[0]!, ROOMS)).toBe(2);
    const groups = groupAgentsBySpace(agents, SPACES, ROOMS, null);
    expect(groups.map((g) => g.spaceName)).toEqual(["Personal", "Northwind"]);
    expect(groups[0]!.teammates.map((a) => a.id)).toEqual(["main", "scout"]);
    expect(groups[1]!.teammates.map((a) => a.id)).toEqual(["coder"]);
  });

  it("condenses role summaries, calm statuses, limits, and approvals cleanly", () => {
    expect(humanRoleSummary(makeAgent("scout", { persona: "# Notes\n- Watches deals.\nExtra line" }))).toBe("Watches deals.");
    expect(calmStatusOf(makeAgent("scout"))).toBeNull();
    expect(calmStatusOf(makeAgent("scout", { enabled: false }))).toEqual({ tone: "paused", label: "Paused" });
    expect(calmStatusOf(makeAgent("scout", { pendingApprovals: 1 }))).toEqual({ tone: "needs", label: "1 waiting for your OK" });
    expect(formatCompactUsd(2500)).toBe("$25");
    expect(monthlyLimitSummary(makeAgent("scout", { budgetLimitCents: 2500 }))).toBe("$25/mo · Pause if reached");
    expect(monthlyLimitSummary(makeAgent("scout"))).toBe("No limit");
    const autoAll: Policy[] = [
      { kind: "post", approver: "none" },
      { kind: "send", approver: "none" },
      { kind: "deploy", approver: "none" },
      { kind: "create", approver: "none" },
      { kind: "schedule", approver: "none" },
      { kind: "file_export", approver: "none" },
    ];
    expect(approvalsSummary(makeAgent("scout"), autoAll)).toBe("Only asks before spending, passwords, or acting as you");
    expect(approvalsSummary(makeAgent("scout"), [])).toBe("Asks before posting, messaging, or spending");
  });

  it("builds W11 teammate chat contexts, waiting banner copy, and prefills Chief of Staff chat", () => {
    expect(adjustTeammateContext(makeAgent("scout", { name: "Scout" }), "Personal")).toEqual({
      kind: "adjust",
      agentId: "scout",
      agentName: "Scout",
      spaceName: "Personal",
    });
    expect(newTeammateContext("Northwind")).toEqual({ kind: "create", spaceName: "Northwind" });
    expect(waitingSummaryOf(makeAgent("scout"), { needs: 0 })).toBeNull();
    expect(waitingSummaryOf(makeAgent("scout", { pendingApprovals: 1 }), { needs: 1, ask: "Book flight for $248" })).toEqual({
      label: "1 waiting for your OK",
      detail: "Book flight for $248",
    });

    const setDraft = vi.fn();
    const selectRoom = vi.fn();
    const onAfter = vi.fn();
    const ctx = adjustTeammateContext(makeAgent("scout", { name: "Scout" }), "Personal");
    openChiefWithDraft(
      { getState: () => ({ setDraft, selectRoom }) },
      { id: "main", name: "Ember", room: 1 },
      "Adjust Scout: ",
      onAfter,
      ctx,
    );
    expect(setDraft).toHaveBeenCalledWith(1, "Adjust Scout: ");
    expect(selectRoom).toHaveBeenCalledWith(1);
    expect(onAfter).toHaveBeenCalled();

    setTeammateChatContext(2, newTeammateContext("Northwind"));
    clearTeammateChatContext(2);
  });
});
