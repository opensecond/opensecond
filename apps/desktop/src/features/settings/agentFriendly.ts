import type { AgentBrainView, AgentRow, AgentSupervisionChange } from "@/api/types.ts";
import { formatBudgetGauge, type OrgTreeNode } from "@/features/shell/agentSupervision.ts";

export interface BudgetPreset {
  key: "none" | "1000" | "2500" | "5000";
  label: string;
  cents: number | null;
}

export const BUDGET_PRESETS: readonly BudgetPreset[] = [
  { key: "none", label: "No limit", cents: null },
  { key: "1000", label: "$10", cents: 1000 },
  { key: "2500", label: "$25", cents: 2500 },
  { key: "5000", label: "$50", cents: 5000 },
];

export type BudgetPresetKey = BudgetPreset["key"] | "custom";

export const VISIBILITY_CHOICES: readonly { mode: NonNullable<AgentRow["visibilityMode"]>; label: string }[] = [
  { mode: "auto", label: "Automatic" },
  { mode: "home_direct", label: "Always on Home" },
  { mode: "team_drawer", label: "Stay in Team" },
];

export const ESCALATION_CHOICES: readonly { policy: NonNullable<AgentRow["escalationPolicy"]>; label: string }[] = [
  { policy: "one_hop", label: "Manager first, then me" },
  { policy: "direct_owner", label: "Always ask me" },
  { policy: "manager_only", label: "Manager handles it" },
];

/** Which monthly-limit preset matches `limitCents`, or `"custom"` for any other value. */
export function activeBudgetPreset(limitCents: number | null | undefined): BudgetPresetKey {
  if (limitCents == null) return "none";
  if (limitCents === 1000) return "1000";
  if (limitCents === 2500) return "2500";
  if (limitCents === 5000) return "5000";
  return "custom";
}

/** Parses a USD dollar string into integer cents, `null` when empty, or `"invalid"` when malformed. */
export function parseBudgetDollarsToCents(input: string): number | null | "invalid" {
  const clean = input.replace(/[$,\s]/g, "");
  if (!clean) return null;
  const parsed = Number(clean);
  if (!Number.isFinite(parsed) || parsed < 0) return "invalid";
  return Math.round(parsed * 100);
}

/** Calm, plain-English status badge descriptor for a teammate. */
export function friendlyStatus(agent: Pick<AgentRow, "enabled" | "budget" | "escalationNote" | "surface" | "pendingApprovals">): {
  label: "Active" | "Paused" | "Needs your OK";
  tone: "success" | "neutral" | "warn" | "danger";
  note: string | null;
} {
  if (!agent.enabled) return { label: "Paused", tone: "neutral", note: null };
  if (agent.budget?.brake === "hard_brake") {
    return {
      label: "Needs your OK",
      tone: "danger",
      note: agent.escalationNote?.trim() || "Monthly limit reached — paused until you raise it.",
    };
  }
  if (agent.escalationNote || agent.surface === "needs_you" || agent.pendingApprovals > 0) {
    const fallback =
      agent.pendingApprovals > 0
        ? `${agent.pendingApprovals} ${agent.pendingApprovals === 1 ? "request" : "requests"} waiting for your OK`
        : null;
    return {
      label: "Needs your OK",
      tone: "warn",
      note: agent.escalationNote?.trim() || fallback,
    };
  }
  return { label: "Active", tone: "success", note: null };
}

/** Resolves a teammate's manager display name from `allAgents`, falling back to the stored id. */
export function friendlyManagerName(
  agent: Pick<AgentRow, "reportsTo">,
  allAgents: readonly Pick<AgentRow, "id" | "name">[],
): string | null {
  if (!agent.reportsTo) return null;
  return allAgents.find((a) => a.id === agent.reportsTo)?.name ?? agent.reportsTo;
}

/** Plain-English 1-line summary of who a teammate works with. */
export function friendlyWorksWithLine(
  agent: Pick<AgentRow, "reportsTo" | "workSummary">,
  allAgents: readonly Pick<AgentRow, "id" | "name">[],
): string {
  if (agent.reportsTo) return `Works under ${friendlyManagerName(agent, allAgents)}`;
  const n = agent.workSummary?.descendants ?? 0;
  return n > 0 ? `Works directly with you · Leads ${n} ${n === 1 ? "teammate" : "teammates"}` : "Works directly with you";
}

/** Option label for the "Works with" selector. */
export function friendlyWorksWithOption(managerName: string | null): string {
  return managerName ? `Under ${managerName} · stays in Team` : "Directly with you · shows on Home";
}

/** Profile subtitle for the main card — never includes `agent:...` or raw IDs. */
export function friendlyProfileSubtitle(
  agent: Pick<AgentRow, "id" | "principal" | "reportsTo" | "workSummary">,
  allAgents: readonly Pick<AgentRow, "id" | "name">[],
  spaceName?: string,
): string {
  const parts = [friendlyWorksWithLine(agent, allAgents)];
  if (spaceName && spaceName.trim()) parts.push(spaceName.trim());
  const principal = agent.principal?.trim() ?? "";
  if (principal && principal.toLowerCase() !== "owner" && !principal.startsWith("agent:")) {
    parts.push(`Helps ${principal}`);
  }
  return parts.join(" · ");
}

/** Whether "Pause & ask me if reached" is active. */
export function isPauseAndAskMeEnabled(agent: Pick<AgentRow, "budgetLimitCents" | "escalationPolicy">): boolean {
  return agent.budgetLimitCents != null && (agent.escalationPolicy ?? "one_hop") !== "manager_only";
}

/** Builds the supervision patch when toggling "Pause & ask me if reached". */
export function pauseAndAskMePatch(agent: Pick<AgentRow, "budgetLimitCents">, next: boolean): AgentSupervisionChange {
  if (next) {
    return agent.budgetLimitCents == null
      ? { budgetLimitCents: 2500, escalationPolicy: "direct_owner" }
      : { escalationPolicy: "direct_owner" };
  }
  return { escalationPolicy: "manager_only" };
}

/** Finds a teammate node by id in the cycle-safe org tree. */
export function findOrgNode(nodes: readonly OrgTreeNode[], id: string): OrgTreeNode | null {
  for (const node of nodes) {
    if (node.agent.id === id) return node;
    const found = findOrgNode(node.children, id);
    if (found) return found;
  }
  return null;
}

/** Human-friendly monthly spend progress descriptor. */
export function friendlyBudgetLine(
  agent: Pick<AgentRow, "budget" | "budgetLimitCents" | "budgetSpentCents">,
): { label: string; pct: number; tone: "ok" | "warn" | "brake" } | null {
  const g = formatBudgetGauge(agent);
  if (!g) return null;
  return { ...g, label: g.label.replace(" / ", " of ").replace("Uncapped", "No limit") };
}

/** Friendly summary pill shown when "AI & Speed (Advanced)" is collapsed. */
export function friendlyBrainSummary(
  savedBrain: AgentBrainView | null | undefined,
  policies: readonly { id: string; label: string }[] = [],
): string {
  const model = savedBrain?.primary?.model?.trim();
  if (model) {
    return model
      .split(/[-_]+/)
      .filter(Boolean)
      .map((part) => part.charAt(0).toUpperCase() + part.slice(1))
      .join(" ");
  }
  if (savedBrain?.policyId) {
    return policies.find((p) => p.id === savedBrain.policyId)?.label ?? "Custom policy";
  }
  return "Automatic";
}
