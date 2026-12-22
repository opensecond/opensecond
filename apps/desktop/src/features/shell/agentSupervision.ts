import type { AgentRow } from "@/api/types.ts";

/** Whether an agent stays calmly visible on Home (`needs_you` or `home_direct`). */
export function isCalmHomeAgent(agent: AgentRow): boolean {
  if (agent.surface === "team_drawer") return false;
  if (agent.surface === "needs_you" || agent.surface === "home_direct") return true;
  if (agent.reportsTo && agent.visibilityMode !== "home_direct") return false;
  return true;
}

/** True when an agent's rolled-up budget hit the 100% hard brake. */
export function isBudgetBrake(agent: Pick<AgentRow, "budget">): boolean {
  return agent.budget?.brake === "hard_brake";
}

/** True when an agent's rolled-up budget reached the 80%–99% soft warning. */
export function isBudgetWarn(agent: Pick<AgentRow, "budget">): boolean {
  return agent.budget?.brake === "soft_warn";
}

/** Formats integer USD cents cleanly (`$12.50`, `$0.00`). */
export function formatUsdCents(cents: number): string {
  const safe = Number.isFinite(cents) ? Math.max(0, Math.round(cents)) : 0;
  return `$${(safe / 100).toFixed(2)}`;
}

/** Formats a calm rollup budget gauge for an agent row or drawer card. */
export function formatBudgetGauge(
  agent: Pick<AgentRow, "budget" | "budgetLimitCents" | "budgetSpentCents">,
): { label: string; pct: number; tone: "ok" | "warn" | "brake" } | null {
  const limit = agent.budget?.limitCents ?? agent.budgetLimitCents ?? null;
  const spent = agent.budget?.subtreeSpentCents ?? agent.budgetSpentCents ?? 0;
  if (limit === null && spent === 0) return null;
  if (limit === null) {
    return { label: `${formatUsdCents(spent)} spent · Uncapped`, pct: 0, tone: "ok" };
  }
  const rawPct = agent.budget?.utilizationPct ?? (limit === 0 ? (spent > 0 ? 100 : 0) : Math.floor((spent * 100) / limit));
  const brake = agent.budget?.brake ?? (rawPct >= 100 ? "hard_brake" : rawPct >= 80 ? "soft_warn" : "ok");
  const tone = brake === "hard_brake" ? "brake" : brake === "soft_warn" ? "warn" : "ok";
  return {
    label: `${formatUsdCents(spent)} / ${formatUsdCents(limit)} (${rawPct}%)`,
    pct: Math.min(100, Math.max(0, rawPct)),
    tone,
  };
}

/** Count of agents tucked away inside team drawers. */
export function tuckedAgentsCount(agents: readonly AgentRow[] | null | undefined): number {
  if (!agents || agents.length === 0) return 0;
  return agents.filter((a) => !isCalmHomeAgent(a)).length;
}

/** Count of agents with an active 80% warning or 100% hard brake. */
export function budgetAlertCounts(agents: readonly AgentRow[] | null | undefined): { warnings: number; brakes: number } {
  let warnings = 0;
  let brakes = 0;
  for (const agent of agents ?? []) {
    if (isBudgetBrake(agent)) brakes += 1;
    else if (isBudgetWarn(agent)) warnings += 1;
  }
  return { warnings, brakes };
}

export interface OrgTreeNode {
  agent: AgentRow;
  depth: number;
  children: OrgTreeNode[];
  /** Agents that can be assigned as this agent's manager without creating a cycle. */
  managerCandidates: AgentRow[];
}

/** Collects `rootId` and every descendant id safely even if input rows contain a cycle. */
function subtreeIds(agents: readonly AgentRow[], rootId: string): Set<string> {
  const excluded = new Set<string>([rootId]);
  const childrenByParent = new Map<string, string[]>();
  for (const agent of agents) {
    if (!agent.reportsTo) continue;
    const list = childrenByParent.get(agent.reportsTo) ?? [];
    list.push(agent.id);
    childrenByParent.set(agent.reportsTo, list);
  }
  const stack = [rootId];
  while (stack.length > 0) {
    const cur = stack.pop()!;
    for (const child of childrenByParent.get(cur) ?? []) {
      if (!excluded.has(child)) {
        excluded.add(child);
        stack.push(child);
      }
    }
  }
  return excluded;
}

/** Builds a deterministic, cycle-safe manager -> direct-report hierarchy from `agents`. */
export function buildOrgTree(agents: readonly AgentRow[]): OrgTreeNode[] {
  const byId = new Map(agents.map((a) => [a.id, a]));
  const childrenByParent = new Map<string | null, AgentRow[]>();
  for (const agent of agents) {
    const parentId = agent.reportsTo && agent.reportsTo !== agent.id && byId.has(agent.reportsTo) ? agent.reportsTo : null;
    const list = childrenByParent.get(parentId) ?? [];
    list.push(agent);
    childrenByParent.set(parentId, list);
  }
  const sortAgents = (list: AgentRow[]) =>
    list.sort((a, b) => Number(b.id === "main") - Number(a.id === "main") || a.name.localeCompare(b.name) || a.id.localeCompare(b.id));

  const visited = new Set<string>();
  const build = (parentId: string | null, depth: number): OrgTreeNode[] => {
    const list = sortAgents([...(childrenByParent.get(parentId) ?? [])]);
    const nodes: OrgTreeNode[] = [];
    for (const agent of list) {
      if (visited.has(agent.id)) continue;
      visited.add(agent.id);
      const excluded = subtreeIds(agents, agent.id);
      nodes.push({
        agent,
        depth,
        children: build(agent.id, depth + 1),
        managerCandidates: sortAgents(agents.filter((candidate) => !excluded.has(candidate.id))),
      });
    }
    return nodes;
  };

  const roots = build(null, 0);
  // Attach any disconnected cycle members at root so no agent is ever invisible.
  for (const agent of sortAgents([...agents])) {
    if (visited.has(agent.id)) continue;
    visited.add(agent.id);
    const excluded = subtreeIds(agents, agent.id);
    roots.push({
      agent,
      depth: 0,
      children: build(agent.id, 1),
      managerCandidates: sortAgents(agents.filter((candidate) => !excluded.has(candidate.id))),
    });
  }
  return roots;
}

/** Calm single-line summary cue for a lead agent on Home (descendant count or active workers). */
export function leadRollupCue(agent: AgentRow, allAgents: readonly AgentRow[]): string | null {
  const direct = agent.workSummary?.directReports ?? allAgents.filter((a) => a.reportsTo === agent.id).length;
  const descendants = agent.workSummary?.descendants ?? direct;
  if (descendants <= 0) return null;
  const active = agent.workSummary?.active ?? 0;
  const parts = [`${descendants} ${descendants === 1 ? "report" : "reports"}`];
  if (active > 0) parts.push(`${active} active`);
  if (isBudgetWarn(agent) && agent.budget?.utilizationPct != null) {
    parts.push(`${agent.budget.utilizationPct}% budget`);
  }
  return parts.join(" · ");
}
