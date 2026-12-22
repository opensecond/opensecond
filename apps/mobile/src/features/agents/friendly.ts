import type { AgentBrainView, AgentRow, AgentSupervisionChange, PickerInstance } from "@/api";
import { formatUsdCents } from "@/features/team/model";
import type { ChipTone } from "@/ui";
import { parseRoleSelection } from "./agentModels";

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

/** Which monthly-limit preset matches `limitCents`, or `"custom"` for any other amount. */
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
  tone: ChipTone;
  note: string | null;
} {
  if (!agent.enabled) return { label: "Paused", tone: "muted", note: null };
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
      tone: "warning",
      note: agent.escalationNote?.trim() || fallback,
    };
  }
  return { label: "Active", tone: "done", note: null };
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
  if (!agent.reportsTo) {
    const count = agent.workSummary?.descendants ?? 0;
    if (count > 0) return `Works directly with you · Leads ${count} ${count === 1 ? "teammate" : "teammates"}`;
    return "Works directly with you";
  }
  return `Works under ${friendlyManagerName(agent, allAgents)}`;
}

/** Option label for the "Works with" picker. */
export function friendlyWorksWithOption(managerName: string | null): string {
  return managerName ? `Under ${managerName} · stays in Team` : "Directly with you · shows on Home";
}

/** Profile subtitle for the main card — never includes internal slugs or `id ...`. */
export function friendlyProfileSubtitle(
  agent: Pick<AgentRow, "id" | "principal" | "reportsTo" | "workSummary">,
  allAgents: readonly Pick<AgentRow, "id" | "name">[],
): string {
  const base = friendlyWorksWithLine(agent, allAgents);
  const principal = agent.principal?.trim() ?? "";
  if (!principal || principal.toLowerCase() === "owner" || principal.startsWith("agent:")) {
    return base;
  }
  return `${base} · Helps ${principal}`;
}

/** Whether "Pause & ask me if reached" is currently active. */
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

/** Human-friendly monthly spend progress descriptor. */
export function friendlyBudgetLine(
  agent: Pick<AgentRow, "budget" | "budgetLimitCents" | "budgetSpentCents">,
): { label: string; pct: number; tone: "ok" | "warn" | "brake" } | null {
  const limit = agent.budget?.limitCents ?? agent.budgetLimitCents ?? null;
  const spent = agent.budget?.subtreeSpentCents ?? agent.budgetSpentCents ?? 0;
  if (limit === null && spent === 0) return null;
  if (limit === null) return { label: `${formatUsdCents(spent)} spent · No limit`, pct: 0, tone: "ok" };
  const rawPct = agent.budget?.utilizationPct ?? (limit === 0 ? (spent > 0 ? 100 : 0) : Math.floor((spent * 100) / limit));
  const brake = agent.budget?.brake ?? (rawPct >= 100 ? "hard_brake" : rawPct >= 80 ? "soft_warn" : "ok");
  const tone = brake === "hard_brake" ? "brake" : brake === "soft_warn" ? "warn" : "ok";
  return {
    label: `${formatUsdCents(spent)} of ${formatUsdCents(limit)} (${rawPct}%)`,
    pct: Math.min(100, Math.max(0, rawPct)),
    tone,
  };
}

/** Friendly summary pill shown when "AI & Speed (Advanced)" is collapsed. */
export function friendlyAiSummary(brain: AgentBrainView | null, instances: readonly PickerInstance[]): string {
  if (!brain) return "Automatic";
  const primary = parseRoleSelection(brain.primary, brain.options, instances);
  return primary.isDefaultPolicy ? "Automatic" : primary.modelName;
}
