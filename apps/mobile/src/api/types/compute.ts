import type { AccessMode } from "./providers";

/** Execution driver identifier for a compute target. */
export type DriverKindDto = "claude" | "acp" | "codex" | "opencode" | "http" | (string & {});

/** Billing and quota classification for a compute target. */
export type CostClassDto = "included_quota" | "metered_api" | "local_free" | (string & {});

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

/** `GET /api/agents/{id}/brain` and `PUT /api/agents/{id}/brain` response. */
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
  updatedAt?: string | null;
}

/** `PUT /api/agents/{id}/brain` request body. */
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
