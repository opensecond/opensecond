import { describe, expect, it, vi } from "vitest";
import { agentEndpoints } from "@/api/endpoints/agents";
import type { OpenSecondHttp } from "@/api/http";
import { budgetGauge, buildOrgTree, isCalmHomeAgent, teamDrawerSummary } from "@/features/team/model";
import type { AgentRow, OpenSecondState } from "@/api";

function row(id: string, patch: Partial<AgentRow> = {}): AgentRow {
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

describe("mobile supervision endpoints and Team drawer helpers", () => {
  it("calls PATCH /supervision and POST /supervision/action with expected payloads", async () => {
    const patch = vi.fn(async () => ({ agent: { id: "qa-bot" }, policies: [] }));
    const post = vi.fn(async () => ({
      agent: { agent: { id: "qa-bot" }, policies: [] },
      wakesHuman: true,
      lineage: ["agent:qa-bot", "human:owner"],
    }));
    const endpoints = agentEndpoints({ patch, post } as unknown as OpenSecondHttp);

    await endpoints.updateSupervision("qa-bot", { budgetLimitCents: 2500, visibilityMode: "home_direct" });
    expect(patch).toHaveBeenCalledWith("/api/agents/qa-bot/supervision", {
      budgetLimitCents: 2500,
      visibilityMode: "home_direct",
    });

    await endpoints.supervisionAction("qa-bot", { action: "takeover" });
    expect(post).toHaveBeenCalledWith("/api/agents/qa-bot/supervision/action", { action: "takeover" });
  });

  it("summarizes tucked agents and budget alerts accurately", () => {
    const lead = row("eng-lead", {
      surface: "home_direct",
      budget: { limitCents: 1000, ownSpentCents: 200, subtreeSpentCents: 800, utilizationPct: 80, brake: "soft_warn" },
    });
    const qa = row("qa-bot", {
      reportsTo: "eng-lead",
      surface: "team_drawer",
      budget: { limitCents: 500, ownSpentCents: 500, subtreeSpentCents: 500, utilizationPct: 100, brake: "hard_brake" },
    });
    const lint = row("lint-bot", { reportsTo: "qa-bot", surface: "team_drawer" });

    expect(isCalmHomeAgent(lead)).toBe(true);
    expect(isCalmHomeAgent(qa)).toBe(false);
    expect(budgetGauge(lead)?.tone).toBe("warn");
    expect(budgetGauge(qa)?.tone).toBe("brake");
    expect(teamDrawerSummary({ agents: [lead, qa, lint] } as unknown as OpenSecondState)).toEqual({
      total: 3,
      tucked: 2,
      warnings: 1,
      brakes: 1,
    });

    const tree = buildOrgTree([lint, qa, lead]);
    expect(tree).toHaveLength(1);
    expect(tree[0]!.agent.id).toBe("eng-lead");
    expect(tree[0]!.managerCandidates).toEqual([]);
    expect(tree[0]!.children[0]!.children[0]!.agent.id).toBe("lint-bot");
  });
});
