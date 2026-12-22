/** Formal 8-state Thread delegation wire contracts matching `crates/opensecond-api/src/delegation.rs`. */

export type DelegationState =
  "queued" | "running" | "waiting_approval" | "waiting_children" | "blocked" | "completed" | "failed" | "canceled";

export type RollupPolicy = "on_all_siblings_terminal" | "on_each_terminal" | "manual";

export type DependencyFailurePolicy = "cancel_dependents" | "block_dependents";

export type CancelMode = "single" | "cascade";

export interface DelegationGroupBlockChild {
  threadId: number;
  title: string;
  assigneeAgentId?: string | null;
  state: DelegationState;
  depth: number;
  fenceToken: number;
  budgetAllocatedCents?: number | null;
  budgetSpentCents: number;
}

export interface DelegationGroupBlock {
  groupId: string;
  parentThreadId: number;
  summaryTitle?: string | null;
  rollupPolicy: RollupPolicy;
  completed: number;
  failed: number;
  canceled: number;
  total: number;
  children: DelegationGroupBlockChild[];
}

export interface DelegationGroupSummary {
  groupId: string;
  parentThreadId: number;
  delegatedByAgentId: string;
  rollupPolicy: RollupPolicy;
  dependencyFailurePolicy: DependencyFailurePolicy;
  failFast: boolean;
  expectedCount: number;
  summaryTitle?: string | null;
  totalReservedCents: number;
  rollupMessageId?: number | null;
  wakeAcked: boolean;
  children: DelegationGroupBlockChild[];
}

export interface DelegationGroupListResponse {
  threadId: number;
  groups: DelegationGroupSummary[];
}

export interface CancelDelegationRequest {
  mode?: CancelMode;
}

export interface CancelDelegationResponse {
  threadId: number;
  mode: CancelMode;
  canceledThreadIds: number[];
  withdrawnApprovals: number;
  refundedCents: number;
}

/** True when a delegation lifecycle state is terminal and no longer executes. */
export function isDelegationTerminal(state: DelegationState): boolean {
  return state === "completed" || state === "failed" || state === "canceled";
}
