import type { ApprovalState, NeedKind } from "@opensecond/api-types";
import { ApiError } from "@opensecond/client-api";

export type DecisionGate = "approve" | "choose" | "handoff" | "verify";
export type RiskTier = 1 | 2 | 3;
export type DecisionWeightFilter = "all" | "quick" | "choices" | "only-you";
export type NeedsHorizon = "blocking" | "today" | "week" | "month" | "later";

export const HORIZON_RANK: Readonly<Record<NeedsHorizon, number>> = {
  blocking: 0,
  today: 1,
  week: 2,
  month: 3,
  later: 4,
};

export interface NeedsApprovalLike {
  kind: string;
  summary?: string | null;
  target?: string | null;
  text?: string | null;
  amountCents?: number | null;
  amountCurrency?: string | null;
  state?: string | null;
  waitsOnOwner?: boolean | null;
}

export interface NeedsDecisionLike {
  kind?: string | null;
  question?: string | null;
  context?: string | null;
  draft?: string | null;
  choices?: readonly unknown[] | null;
}

export interface InferDecisionGateInput {
  source: "task" | "approval";
  needKind?: NeedKind | null;
  decision?: NeedsDecisionLike | null;
  approval?: NeedsApprovalLike | null;
  title?: string | null;
}

export interface ClassifyNeedsRiskTierInput {
  source: "task" | "approval";
  gate?: DecisionGate;
  approval?: NeedsApprovalLike | null;
  title?: string | null;
  decision?: NeedsDecisionLike | null;
}

export interface NeedsRiskTierResult {
  tier: RiskTier;
  reason: string | null;
}

export interface DecisionWeightTarget {
  tier: RiskTier;
  gate: DecisionGate;
}

export interface DecisionFailureInfo {
  message: string;
  refresh: boolean;
}

export interface PendingNeedsItemLike {
  id?: string;
  horizon?: NeedsHorizon | null;
  deferred?: boolean;
  paused?: boolean;
}

export interface PendingNeedsCountInput {
  items?: readonly PendingNeedsItemLike[] | null;
  approvals?: readonly { id?: number | string; state?: string | null; waitsOnOwner?: boolean | null }[] | null;
  resolvedIds?: ReadonlySet<string>;
}

const DESTRUCTIVE_RE =
  /\b(delete\s+(?:prod|production|database|db|table|bucket|cluster|account|repo)|drop\s+(?:table|database|schema)|purge|wipe|revoke\s+(?:key|access|token)|terminate\s+cluster|irreversible)\b/i;
const PAYMENT_TEXT_RE =
  /\b(payment|purchase|billing|invoice|charge|provision\s+.*\b(?:server|gpu|cluster)|spend|subscribe|subscription|\$\d+(?:\.\d{2})?|€\d+(?:\.\d{2})?)\b/i;
const SECURITY_TEXT_RE =
  /\b(password|passkey|2fa|mfa|totp|secret\s*(?:key|token|rotation)|api\s*key|ssh\s*key|credential|account\s+security|oauth\s+secret)\b/i;
const VERIFY_TEXT_RE = /\b(review|verify|audit|release\s+notes|changelog|publish\s+release|public-safe|checklist)\b/i;

function formatExactAmount(cents: number | null | undefined, currency?: string | null): string | null {
  if (cents === null || cents === undefined || !Number.isFinite(cents)) return null;
  const abs = Math.abs(cents);
  const whole = Math.floor(abs / 100);
  const rest = String(abs % 100).padStart(2, "0");
  const grouped = String(whole).replace(/\B(?=(\d{3})+(?!\d))/g, ",");
  const code = currency?.trim().toUpperCase();
  return `${cents < 0 ? "-" : ""}${grouped}.${rest}${code ? ` ${code}` : ""}`;
}

/** Infers the decision gate for a pending task ask or approval request. */
export function inferDecisionGate(input: InferDecisionGateInput): DecisionGate {
  if (input.source === "approval" && input.approval) {
    const kind = input.approval.kind;
    if (kind === "deploy" || kind === "merge") return "verify";
    if (kind === "other" && VERIFY_TEXT_RE.test(`${input.approval.summary ?? ""} ${input.approval.target ?? ""}`)) return "verify";
    return "approve";
  }

  const hasDraft = typeof input.decision?.draft === "string" && input.decision.draft.trim().length > 0;
  const hasChoices = (input.decision?.choices?.length ?? 0) > 0;
  if (hasChoices) return "choose";
  if (hasDraft && !input.needKind && !input.decision?.kind) return "approve";

  const kind = input.decision?.kind ?? input.needKind ?? "choose";
  if (kind === "choose") return "choose";
  if (kind === "do") return "handoff";

  const hay = `${input.title ?? ""} ${input.decision?.question ?? ""}`;
  if (!hasDraft && VERIFY_TEXT_RE.test(hay)) return "verify";
  return "approve";
}

/** Classifies a task ask or approval request into its risk tier and optional Tier 3 explanation. */
export function classifyNeedsRiskTier(input: ClassifyNeedsRiskTierInput): NeedsRiskTierResult {
  const gate = input.gate ?? inferDecisionGate(input);

  if (input.source === "approval" && input.approval) {
    const appr = input.approval;
    if (appr.kind === "payment" || (typeof appr.amountCents === "number" && appr.amountCents > 0)) {
      const formatted = formatExactAmount(appr.amountCents, appr.amountCurrency);
      return { tier: 3, reason: formatted ? `Payment authorization (${formatted})` : "Payment authorization" };
    }
    if (appr.kind === "credential" || appr.kind === "secret" || appr.kind === "account_security") {
      return { tier: 3, reason: "Credentials & account security" };
    }
    if (appr.kind === "as_owner") {
      return { tier: 3, reason: "Action taken in your name" };
    }
    const hay = `${appr.summary ?? ""} ${appr.target ?? ""} ${appr.text ?? ""}`;
    if (DESTRUCTIVE_RE.test(hay)) return { tier: 3, reason: "Destructive or irreversible action" };
    if (PAYMENT_TEXT_RE.test(hay)) return { tier: 3, reason: "Financial spend commitment" };
    if (SECURITY_TEXT_RE.test(hay)) return { tier: 3, reason: "Security & credential change" };
    return { tier: 2, reason: null };
  }

  const hay = `${input.title ?? ""} ${input.decision?.question ?? ""} ${input.decision?.context ?? ""} ${input.decision?.draft ?? ""}`;
  if (DESTRUCTIVE_RE.test(hay)) {
    return { tier: 3, reason: "Destructive or irreversible action" };
  }
  if (PAYMENT_TEXT_RE.test(hay) && gate !== "choose") {
    return { tier: 3, reason: "Financial spend commitment" };
  }
  if (gate !== "handoff" && SECURITY_TEXT_RE.test(hay)) {
    return { tier: 3, reason: "Credentials & account security" };
  }
  return { tier: 2, reason: null };
}

/** Comparator ordering needs horizons from most urgent (`blocking`) to least (`later`). */
export function compareNeedsHorizon(a: NeedsHorizon, b: NeedsHorizon): number {
  return HORIZON_RANK[a] - HORIZON_RANK[b];
}

/** Checks whether an item matches the active decision-weight filter. */
export function matchesDecisionWeightFilter(item: DecisionWeightTarget, filter: DecisionWeightFilter): boolean {
  if (filter === "all") return true;
  const weight: Exclude<DecisionWeightFilter, "all"> =
    item.tier === 3 || item.gate === "handoff" ? "only-you" : item.gate === "choose" ? "choices" : "quick";
  return weight === filter;
}

/** Returns true when an approval state represents a pending request. */
export function isPendingApprovalState(state: ApprovalState | null | undefined): boolean {
  return typeof state === "string" && state.trim().toLowerCase() === "pending";
}

function isStatusErrorLike(error: unknown): error is { status: number; message?: string; unreachable?: boolean } {
  return typeof error === "object" && error !== null && "status" in error && typeof error.status === "number";
}

/** Explains why a decision or withdrawal failed and whether the client should refresh the request. */
export function formatDecisionFailureReason(error: unknown): DecisionFailureInfo {
  if (error instanceof ApiError || isStatusErrorLike(error)) {
    const status = error.status;
    if (status === 409) {
      return { message: "This request changed or was already decided, so nothing was done. Here it is as it is now.", refresh: true };
    }
    if (status === 404) {
      return { message: "This request is gone.", refresh: true };
    }
    if (error.unreachable === true || status === 0) {
      return {
        message: "Couldn't reach OpenSecond: it may or may not have gone through. Here it is as the server has it.",
        refresh: true,
      };
    }
    const detail = typeof error.message === "string" && error.message.length > 0 ? error.message : `HTTP ${status}`;
    return { message: `Not done: ${detail}`, refresh: true };
  }
  return { message: `Not done: ${error instanceof Error ? error.message : String(error)}`, refresh: false };
}

/** Counts active pending needs across items and approvals, excluding deferred/paused/later and duplicate IDs. */
export function countPendingNeeds(input: PendingNeedsCountInput | null | undefined): number {
  if (!input) return 0;
  const seenIds = new Set<string>(input.resolvedIds ?? []);
  let count = 0;

  for (const item of input.items ?? []) {
    if (item.id !== undefined) {
      if (seenIds.has(item.id)) continue;
      seenIds.add(item.id);
    }
    if (item.deferred || item.paused || item.horizon === "later") continue;
    count += 1;
  }

  for (const appr of input.approvals ?? []) {
    if (!isPendingApprovalState(appr.state) || appr.waitsOnOwner === false) continue;
    if (appr.id !== undefined) {
      const key = `approval-${String(appr.id)}`;
      if (seenIds.has(key)) continue;
      seenIds.add(key);
    }
    count += 1;
  }

  return count;
}
