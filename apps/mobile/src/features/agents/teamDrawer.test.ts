import { describe, expect, it, vi } from "vitest";
import { agentEndpoints } from "@/api/endpoints/agents";
import type { OpenSecondHttp } from "@/api/http";
import { budgetGauge, buildOrgTree, isCalmHomeAgent, teamDrawerSummary } from "@/features/team/model";
import type { AgentRow, OpenSecondState } from "@/api";

import {
  activeBudgetPreset,
  friendlyAiSummary,
  friendlyBudgetLine,
  friendlyProfileSubtitle,
  friendlyStatus,
  friendlyWorksWithLine,
  friendlyWorksWithOption,
  isPauseAndAskMeEnabled,
  parseBudgetDollarsToCents,
  pauseAndAskMePatch,
} from "./friendly";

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

  it("formats calm plain-English status, reporting lines, limits, and hides internal slugs", () => {
    const main = row("main", {
      name: "Assistant",
      workSummary: { needsYou: 0, homeDirect: 1, teamDrawer: 0, escalated: 0, active: 0, directReports: 1, descendants: 2 },
    });
    const helper = row("helper-bot", { name: "Helper", reportsTo: "main", principal: "Team Ops", pendingApprovals: 2 });
    const paused = row("paused-bot", { name: "Night Watch", enabled: false });
    const capped = row("capped-bot", {
      name: "Researcher",
      budgetLimitCents: 2500,
      budgetSpentCents: 2500,
      budget: { limitCents: 2500, ownSpentCents: 2500, subtreeSpentCents: 2500, utilizationPct: 100, brake: "hard_brake" },
    });

    expect(friendlyStatus(main)).toEqual({ label: "Active", tone: "done", note: null });
    expect(friendlyStatus(paused)).toEqual({ label: "Paused", tone: "muted", note: null });
    expect(friendlyStatus(helper)).toEqual({ label: "Needs your OK", tone: "warning", note: "2 requests waiting for your OK" });
    expect(friendlyStatus(capped).label).toBe("Needs your OK");
    expect(friendlyStatus(capped).tone).toBe("danger");

    const all = [main, helper, paused, capped];
    expect(friendlyWorksWithLine(main, all)).toBe("Works directly with you · Leads 2 teammates");
    expect(friendlyWorksWithLine(helper, all)).toBe("Works under Assistant");
    expect(friendlyWorksWithOption(null)).toBe("Directly with you · shows on Home");
    expect(friendlyWorksWithOption("Assistant")).toBe("Under Assistant · stays in Team");
    expect(friendlyProfileSubtitle(helper, all)).toBe("Works under Assistant · Helps Team Ops");
    expect(friendlyProfileSubtitle(helper, all)).not.toContain("helper-bot");
    expect(friendlyProfileSubtitle(row("x", { name: "X", principal: "agent:x" }), all)).not.toContain("agent:x");

    expect(activeBudgetPreset(null)).toBe("none");
    expect(activeBudgetPreset(1000)).toBe("1000");
    expect(activeBudgetPreset(2500)).toBe("2500");
    expect(activeBudgetPreset(5000)).toBe("5000");
    expect(activeBudgetPreset(1500)).toBe("custom");
    expect(parseBudgetDollarsToCents("$12.50")).toBe(1250);
    expect(parseBudgetDollarsToCents("")).toBeNull();
    expect(parseBudgetDollarsToCents("abc")).toBe("invalid");

    expect(friendlyBudgetLine(capped)).toEqual({ label: "$25.00 of $25.00 (100%)", pct: 100, tone: "brake" });
    expect(isPauseAndAskMeEnabled({ budgetLimitCents: 2500, escalationPolicy: "direct_owner" })).toBe(true);
    expect(isPauseAndAskMeEnabled({ budgetLimitCents: 2500, escalationPolicy: "manager_only" })).toBe(false);
    expect(pauseAndAskMePatch({ budgetLimitCents: null }, true)).toEqual({ budgetLimitCents: 2500, escalationPolicy: "direct_owner" });
    expect(pauseAndAskMePatch({ budgetLimitCents: 1000 }, false)).toEqual({ escalationPolicy: "manager_only" });
    expect(friendlyAiSummary(null, [])).toBe("Automatic");
  });
});
