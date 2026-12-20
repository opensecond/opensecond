/** Open-core self-hosted server provisioning DTOs (`/api/provisioning/*`). */

export type ProvisionProvider = "digital_ocean" | "hetzner" | "generic_linux";

export type ProvisionArchitecture = "x86_64" | "arm64";

export type ProvisionStage =
  "validating" | "creating_server" | "waiting_for_ip" | "bootstrapping" | "waiting_for_health" | "ready" | "rolling_back" | "failed";

export type ProvisionRollbackOutcome =
  | { outcome: "not_needed" }
  | { outcome: "destroyed"; serverId: string }
  | { outcome: "kept_by_request"; serverId: string }
  | { outcome: "destroy_failed"; serverId: string; error: string }
  | { outcome: "create_outcome_unknown"; name: string };

export type ProvisionProgressKind =
  | { kind: "entered" }
  | { kind: "waiting"; attempt: number; observed: string }
  | { kind: "retrying_destroy"; attempt: number; error: string }
  | { kind: "failed"; failedStage: ProvisionStage; error: string; rollback: ProvisionRollbackOutcome }
  | { kind: "destroyed"; serverId: string };

export interface ProvisionRegionOption {
  id: string;
  name: string;
  available: boolean;
}

export interface ProvisionSizeOption {
  id: string;
  name: string;
  vcpus: number;
  memoryMb: number;
  diskGb: number;
  architecture: ProvisionArchitecture;
  regions: string[];
  available: boolean;
}

export interface ProvisionProviderCatalog {
  provider: ProvisionProvider;
  displayName: string;
  hasApi: boolean;
  defaultImage?: string | null;
  tokenEnvVar?: string | null;
  regions: ProvisionRegionOption[];
  sizes: ProvisionSizeOption[];
}

export interface ProvisionProvidersResponse {
  providers: ProvisionProviderCatalog[];
  openTcpPorts: number[];
  maxUserDataBytes: number;
  supportedSshKeyTypes: string[];
}

export interface MintedJoinTransfer {
  expiresAt: string;
  sourceUrl: string;
  fingerprint: string;
  includeMachineKey: boolean;
}

export interface RenderProvisionRequest {
  provider: ProvisionProvider;
  region?: string;
  size?: string;
  hostname?: string;
  sshPublicKeys?: string[];
  joinPrimary?: boolean;
  joinPrimaryCode?: string;
  joinPrimaryTtlSeconds?: number;
  includeMachineKey?: boolean;
  enableEncryptedDataVolume?: boolean;
  enableBackups?: boolean;
  opensecondVersion?: string;
  installerUrl?: string;
}

export interface RenderProvisionResponse {
  provider: ProvisionProvider;
  cloudInit?: string | null;
  cloudInitBytes?: number | null;
  installCommand?: string | null;
  openTcpPorts: number[];
  joinTransfer?: MintedJoinTransfer | null;
}

export interface CreateProvisionRunRequest {
  provider: ProvisionProvider;
  apiToken: string;
  region: string;
  size: string;
  hostname: string;
  sshPublicKeys: string[];
  joinPrimary?: boolean;
  joinPrimaryCode?: string;
  joinPrimaryTtlSeconds?: number;
  includeMachineKey?: boolean;
  enableEncryptedDataVolume?: boolean;
  enableBackups?: boolean;
  opensecondVersion?: string;
  autoDeleteOnFailure?: boolean;
}

export interface ProvisionSpecSummary {
  provider: ProvisionProvider;
  region: string;
  size: string;
  hostname: string;
  sshKeyCount: number;
  joinPrimary: boolean;
  enableEncryptedDataVolume: boolean;
  enableBackups: boolean;
  opensecondVersion?: string | null;
  autoDeleteOnFailure: boolean;
}

export interface ProvisionProgressEvent {
  runId: string;
  sequence: number;
  stage: ProvisionStage;
  elapsedMs: number;
  serverId?: string | null;
  ipv4?: string | null;
  event: ProvisionProgressKind;
  timestamp: string;
}

export interface ProvisionRunSnapshot {
  id: string;
  spec: ProvisionSpecSummary;
  stage: ProvisionStage;
  serverId?: string | null;
  ipv4?: string | null;
  destroyed: boolean;
  startedAt: string;
  updatedAt: string;
  finishedAt?: string | null;
  destroyedAt?: string | null;
  error?: string | null;
  rollback?: ProvisionRollbackOutcome | null;
  joinTransfer?: MintedJoinTransfer | null;
  events: ProvisionProgressEvent[];
}

export interface ProvisionRunsPage {
  runs: ProvisionRunSnapshot[];
}

export interface DestroyProvisionRunRequest {
  apiToken?: string;
}

export interface DestroyProvisionRunResponse {
  id: string;
  destroyed: boolean;
  canceled: boolean;
  serverId?: string | null;
  run: ProvisionRunSnapshot;
}

export interface DeleteProvisionRunResponse {
  id: string;
  deleted: boolean;
  destroyedServerId?: string | null;
}

export function isTerminalProvisionStage(stage: ProvisionStage): boolean {
  return stage === "ready" || stage === "failed";
}

export function isProvisionEventClosing(ev: ProvisionProgressEvent): boolean {
  return isTerminalProvisionStage(ev.stage) || ev.event.kind === "destroyed";
}
