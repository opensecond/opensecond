import type {
  AgentAvailabilityStatus,
  AgentEscalationPolicy,
  AgentMode,
  AgentMonthlyLimitSummary,
  BudgetBrakeStatus,
  ChatMsg,
  GroupEventBlock,
  GroupEventKind,
  NotificationMode,
} from "@/api/types.ts";

const GROUP_EVENT_KINDS = new Set<GroupEventKind>([
  "member_added",
  "member_removed",
  "mode_changed",
  "lead_changed",
  "history_sharing_changed",
  "brief_updated",
]);

/** Extracts a structured `group_event` pill block from a chat message when present. */
export function getGroupEventBlock(msg: Pick<ChatMsg, "blocks">): GroupEventBlock | null {
  for (const block of msg.blocks ?? []) {
    if (block.kind !== "group_event" || !block.payload || typeof block.payload !== "object") continue;
    const raw = block.payload as Partial<GroupEventBlock>;
    if (typeof raw.kind === "string" && GROUP_EVENT_KINDS.has(raw.kind) && typeof raw.text === "string") {
      return raw as GroupEventBlock;
    }
  }
  return null;
}

/** Canonical UI badge label for turn-taking mode (`active`, `listen` -> Smart, `mention` -> @only). */
export function modeBadgeLabel(mode: AgentMode | null | undefined): string {
  switch (mode) {
    case "active":
      return "Active";
    case "mention":
      return "@only";
    case "listen":
    default:
      return "Smart";
  }
}

export function modeDescription(mode: AgentMode): string {
  switch (mode) {
    case "active":
      return "Answers every message in this group.";
    case "listen":
      return "Listens quietly, jumps in when relevant or @mentioned.";
    case "mention":
      return "Answers only when @mentioned.";
  }
}

export function availabilityLabel(status: AgentAvailabilityStatus | null | undefined): string {
  switch (status) {
    case "busy":
      return "Busy";
    case "idle":
      return "Idle";
    case "offline":
      return "Offline";
    case "active":
    default:
      return "Available";
  }
}

export function availabilityDotColor(status: AgentAvailabilityStatus | null | undefined): string {
  switch (status) {
    case "busy":
      return "var(--eh-avail-busy)";
    case "idle":
      return "var(--eh-avail-idle)";
    case "offline":
      return "var(--eh-avail-offline)";
    case "active":
    default:
      return "var(--eh-avail-active)";
  }
}

export const CANONICAL_MODE_OPTIONS: readonly { value: AgentMode; label: string }[] = [
  { value: "active", label: "Active" },
  { value: "listen", label: "Smart" },
  { value: "mention", label: "@only" },
];

export const NOTIFICATION_MODE_OPTIONS: readonly { value: NotificationMode; label: string }[] = [
  { value: "all", label: "All" },
  { value: "important", label: "Important" },
  { value: "muted", label: "Muted" },
];

export const ESCALATION_POLICY_OPTIONS: readonly { value: AgentEscalationPolicy; label: string }[] = [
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
  if (limit.limitCents == null) return limit.spentCents > 0 ? `${spent} · No cap` : "No cap";
  return `${spent} / ${formatUsdFromCents(limit.limitCents)}`;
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
