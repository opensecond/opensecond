import type { Instant } from "./common.ts";
import type { AccessMode } from "./providers.ts";

/** Workload profile for stateless Task Workers. */
export type WorkerProfileDto = "coding" | "analysis" | "research" | "ops";

/** Execution engine driver. */
export type DriverKindDto = "claude" | "acp" | "codex" | "opencode" | "http" | (string & {});

/** Billing and quota classification for a compute target. */
export type CostClassDto = "included_quota" | "metered_api" | "local_free" | (string & {});

/** Reason a requested parallel execution downgraded to single-worker topology. */
export type DowngradeReasonDto =
  "not_decomposable" | "low_quota_headroom" | "concurrency_saturated" | "native_swarm_unsupported" | (string & {});

/** Team Lead or stateless Task Worker requesting execution. */
export type ActorKindDto = { kind: "team_lead"; agentId: string } | { kind: "task_worker"; profile: WorkerProfileDto; taskId: number };

/** Concrete routable runtime target (`device` + `instanceId` + `model`). */
export interface ComputeTargetDto {
  device: string;
  instanceId: string;
  driver: DriverKindDto;
  continuationFamily: string;
  model: string;
  options?: Record<string, string>;
  costClass?: CostClassDto;
  supportsNativeSwarm?: boolean;
  supportsGuardedGate?: boolean;
}

/** One ranked tier inside a compute policy. */
export interface PolicyTierDto {
  priority: number;
  target: ComputeTargetDto;
  optInOnly?: boolean;
}

/** Ordered cross-provider fallback policy returned by `/api/compute/policies`. */
export interface ComputePolicyView {
  id: string;
  label: string;
  tiers: PolicyTierDto[];
  maxCooldownMs: number;
  allowCrossProviderHandoff: boolean;
  createdAt: Instant;
  updatedAt: Instant;
}

/** Request body for `POST /api/compute/policies` and `PUT /api/compute/policies/{id}`. */
export interface ComputePolicyWrite {
  id?: string | null;
  label: string;
  tiers: PolicyTierDto[];
  maxCooldownMs?: number | null;
  allowCrossProviderHandoff: boolean;
}

/** `GET /api/compute/policies`. */
export interface ComputePoliciesPage {
  policies: ComputePolicyView[];
}

/** Explicit Space compute grant allowing a Space to spend quota on `(device, instanceId)`. */
export interface SpaceComputeGrantDto {
  device: string;
  instanceId: string;
}

/** `GET` / `PUT /api/spaces/{id}/compute`. */
export interface SpaceComputeView {
  spaceId: number;
  grants?: SpaceComputeGrantDto[];
  explicitGrants: boolean;
  defaultChatPolicyId?: string | null;
  workerPolicies?: Partial<Record<WorkerProfileDto, string>>;
  updatedAt?: Instant | null;
}

/** `PUT /api/spaces/{id}/compute`. */
export interface SpaceComputeWrite {
  grants?: SpaceComputeGrantDto[];
  defaultChatPolicyId?: string | null;
  workerPolicies?: Partial<Record<WorkerProfileDto, string>>;
}

/** `GET` / `PUT /api/agents/{id}/brain`. */
export interface AgentBrainView {
  agentId: string;
  primary?: ComputeTargetDto | null;
  policyId?: string | null;
  options?: Record<string, string>;
  work?: ComputeTargetDto | null;
  workOptions?: Record<string, string>;
  lowEffortEvents?: boolean;
  strictProvider?: boolean;
  mode?: AccessMode | null;
  updatedAt?: Instant | null;
}

/** `PUT /api/agents/{id}/brain`. */
export interface AgentBrainWrite {
  primary?: ComputeTargetDto | null;
  policyId?: string | null;
  options?: Record<string, string>;
  work?: ComputeTargetDto | null;
  workOptions?: Record<string, string>;
  lowEffortEvents?: boolean;
  strictProvider?: boolean;
  mode?: AccessMode | null;
}

/** Selected swarm execution topology. */
export type SwarmModeDto =
  | { mode: "single"; downgradeReason?: DowngradeReasonDto | null; tokenBudget?: number | null }
  | { mode: "native_swarm"; maxParallel: number; tokenBudget: number; allowSubagentModelDowngrade: boolean }
  | { mode: "macro_dag"; maxParallelLanes: number; perLaneTokenBudget: number; allowCrossProviderLanes?: boolean };

/** Swarm budget attached to a compute directive. */
export type SwarmBudgetDto = SwarmModeDto & { requiresOwnerApproval: boolean };

/** Snapshot of an active git worktree captured by a runner prior to handoff. */
export interface GitWorktreeSnapshotDto {
  worktreePath: string;
  branch: string;
  baseSha: string;
  headSha: string;
  stagedFiles?: string[];
  unstagedDiffStat?: string;
  untrackedFiles?: string[];
}

/** Structured quota or rate-limit failure reported by a runner or driver. */
export interface QuotaHitDto {
  kind: string;
  retryAfterMs?: number | null;
  resetAtMs?: number | null;
  message?: string;
}

/** Decomposition demand for swarm topology preview. */
export interface SwarmDemandDto {
  decomposable: boolean;
  ultraRequested: boolean;
  estimatedParts: number;
  estimatedTokens: number;
  requiresHeterogeneousProfiles: boolean;
}

/** Deterministic swarm decision from `/api/compute/preview`. */
export interface SwarmDecisionDto {
  mode: SwarmModeDto;
  requiresOwnerApproval: boolean;
  reason: string;
}

/** Lossless cross-engine handoff payload preserving git context and envelope. */
export interface HandoffPayloadDto {
  worktreePath?: string | null;
  branch?: string | null;
  userTurnEnvelope: string;
  fromTarget?: [string, string] | null;
  toTarget?: [string, string] | null;
}

/** Authoritative instruction sent from coordinator to runner. */
export interface ComputeDirectiveDto {
  directiveId: string;
  spaceId: number;
  actor: ActorKindDto;
  target: ComputeTargetDto;
  fenceToken?: number | null;
  swarmBudget?: SwarmBudgetDto | null;
  handoff?: HandoffPayloadDto | null;
  strictDirective: boolean;
}

/** `POST /api/compute/preview` request body. */
export interface ComputePreviewRequest {
  spaceId: number;
  actor: ActorKindDto;
  policyId?: string | null;
  currentTarget?: [string, string] | null;
  excludeTargets?: [string, string][];
  preferLowCost?: boolean;
  swarmDemand?: SwarmDemandDto | null;
}

/** `POST /api/compute/preview` response body. */
export interface ComputePreviewResponse {
  selected: ComputeTargetDto;
  score: number;
  sameFamilyAsCurrent: boolean;
  requiresCrossEngineHandoff: boolean;
  swarm?: SwarmDecisionDto | null;
  directive: ComputeDirectiveDto;
}
