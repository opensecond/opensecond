import { describe, expect, it } from "vitest";
import type { AgentRow } from "@/api/types.ts";
import {
  budgetAlertCounts,
  buildOrgTree,
  formatBudgetGauge,
  formatUsdCents,
  isBudgetBrake,
  isBudgetWarn,
  isCalmHomeAgent,
  leadRollupCue,
  tuckedAgentsCount,
} from "./agentSupervision.ts";

function agent(id: string, patch: Partial<AgentRow> = {}): AgentRow {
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

describe("agentSupervision helpers", () => {
  it("keeps Home calm by hiding team_drawer agents and bubbling needs_you/home_direct", () => {
    expect(isCalmHomeAgent(agent("lead", { surface: "home_direct" }))).toBe(true);
    expect(isCalmHomeAgent(agent("qa", { surface: "team_drawer", reportsTo: "lead" }))).toBe(false);
    expect(isCalmHomeAgent(agent("qa-esc", { surface: "needs_you", reportsTo: "lead" }))).toBe(true);
    // Fallback when surface is absent on older responses.
    expect(isCalmHomeAgent(agent("qa-legacy", { reportsTo: "lead", visibilityMode: "auto" }))).toBe(false);
    expect(isCalmHomeAgent(agent("qa-pinned", { reportsTo: "lead", visibilityMode: "home_direct" }))).toBe(true);
    expect(isCalmHomeAgent(agent("direct-legacy"))).toBe(true);
  });

  it("formats USD cents and budget gauge warning/brake tones", () => {
    expect(formatUsdCents(0)).toBe("$0.00");
    expect(formatUsdCents(1250)).toBe("$12.50");

    expect(formatBudgetGauge(agent("clean"))).toBeNull();
    expect(formatBudgetGauge(agent("uncapped", { budgetSpentCents: 300 }))).toEqual({
      label: "$3.00 spent · Uncapped",
      pct: 0,
      tone: "ok",
    });

    const warn = agent("warn", {
      budgetLimitCents: 1000,
      budgetSpentCents: 800,
      budget: { limitCents: 1000, ownSpentCents: 400, subtreeSpentCents: 800, utilizationPct: 80, brake: "soft_warn" },
    });
    expect(isBudgetWarn(warn)).toBe(true);
    expect(isBudgetBrake(warn)).toBe(false);
    expect(formatBudgetGauge(warn)).toEqual({
      label: "$8.00 / $10.00 (80%)",
      pct: 80,
      tone: "warn",
    });

    const brake = agent("brake", {
      budgetLimitCents: 1000,
      budgetSpentCents: 1000,
      budget: { limitCents: 1000, ownSpentCents: 1000, subtreeSpentCents: 1000, utilizationPct: 100, brake: "hard_brake" },
    });
    expect(isBudgetBrake(brake)).toBe(true);
    expect(formatBudgetGauge(brake)?.tone).toBe("brake");
    expect(budgetAlertCounts([warn, brake])).toEqual({ warnings: 1, brakes: 1 });
  });

  it("builds a cycle-safe org tree and excludes self and descendants from manager candidates", () => {
    const main = agent("main", { name: "Main", room: 1 });
    const lead = agent("eng-lead", { name: "Eng Lead", room: 2 });
    const qa = agent("qa-bot", { name: "QA Bot", room: 3, reportsTo: "eng-lead", surface: "team_drawer" });
    const lint = agent("lint-bot", { name: "Lint Bot", room: 4, reportsTo: "qa-bot", surface: "team_drawer" });

    const tree = buildOrgTree([lint, qa, lead, main]);
    expect(tree.map((n) => n.agent.id)).toEqual(["main", "eng-lead"]);
    const leadNode = tree[1]!;
    expect(leadNode.children.map((c) => c.agent.id)).toEqual(["qa-bot"]);
    expect(leadNode.children[0]!.children.map((c) => c.agent.id)).toEqual(["lint-bot"]);
    // eng-lead cannot report to itself, qa-bot, or lint-bot.
    expect(leadNode.managerCandidates.map((c) => c.id)).toEqual(["main"]);
    expect(tuckedAgentsCount([main, lead, qa, lint])).toBe(2);
    expect(leadRollupCue(lead, [main, lead, qa, lint])).toBe("1 report");
  });
});
