import type { AgentMonthlyLimitSummary, AgentEscalationPolicy, BudgetBrakeStatus, NotificationMode } from "@/api";

export const NOTIFICATION_OPTIONS: readonly { value: NotificationMode; label: string }[] = [
  { value: "all", label: "All" },
  { value: "important", label: "Important" },
  { value: "muted", label: "Muted" },
];

export const ESCALATION_OPTIONS: readonly { value: AgentEscalationPolicy; label: string }[] = [
  { value: "one_hop", label: "One hop" },
  { value: "direct_owner", label: "Direct to you" },
  { value: "manager_only", label: "Manager only" },
];

export const LIMIT_PRESETS: readonly { label: string; cents: number | null }[] = [
  { label: "No cap", cents: null },
  { label: "$10", cents: 1_000 },
  { label: "$25", cents: 2_500 },
  { label: "$50", cents: 5_000 },
  { label: "$100", cents: 10_000 },
];

export function formatUsdFromCents(cents: number): string {
  const dollars = cents / 100;
  return Number.isInteger(dollars) ? `$${dollars}` : `$${dollars.toFixed(2)}`;
}

export function formatMonthlyLimitSummary(limit: AgentMonthlyLimitSummary): string {
  const spent = formatUsdFromCents(limit.spentCents);
  if (limit.limitCents == null) {
    return limit.spentCents > 0 ? `${spent} spent · No cap` : "No cap";
  }
  return `${spent} / ${formatUsdFromCents(limit.limitCents)} mo`;
}

export function brakeLabel(brake: BudgetBrakeStatus): string {
  switch (brake) {
    case "hard_brake":
      return "Limit reached";
    case "soft_warn":
      return "Near limit";
    case "ok":
    default:
      return "On track";
  }
}

export function notificationLabel(mode: NotificationMode): string {
  switch (mode) {
    case "important":
      return "Important";
    case "muted":
      return "Muted";
    case "all":
    default:
      return "All";
  }
}
