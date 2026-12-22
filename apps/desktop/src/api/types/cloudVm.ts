export type CloudVmState =
  "provisioning" | "running" | "display_asleep" | "hibernating" | "hibernated" | "waking" | "stopping" | "destroyed";

export type CloudVmWakeReason = "knock_to_wake" | "scheduled_pre_wake" | "active_task" | "viewer_attached";

export type CloudVmSleepMode = "display" | "hibernate";

export type CloudVmActivityKind = "mutating" | "display_interaction" | "background_poll" | "tick";

export interface CloudVmRelayUplink {
  endpoint: string;
  relayPublicKey?: string;
  regionHint?: string;
  keepaliveSecs?: number;
  maxStreams?: number;
}

export type CloudVmClaimDelivery = { mode: "stdin" } | { mode: "secret_file"; path: string } | { mode: "one_time_endpoint"; url: string };

export interface CloudVmClaimConfig {
  claimId: string;
  delivery: CloudVmClaimDelivery;
  ttlSecs?: number;
}

export type CloudVmVolumeEncryption =
  | { mode: "kms_managed"; keyRef: string; requireBootVerification?: boolean }
  | { mode: "luks2_kms_unwrap"; keyRef: string; mountPath: string }
  | { mode: "luks2_local_keyfile" };

export type CloudVmSidecarBind = { kind: "loopback_tcp"; host: string; port: number } | { kind: "unix_socket"; path: string };

export interface CloudVmDisplayConfig {
  bind: CloudVmSidecarBind;
  width?: number;
  height?: number;
  maxFps?: number;
  enableWebrtc?: boolean;
}

export interface CloudVmSleepPolicy {
  displayIdleTimeoutSecs?: number;
  trueIdleTimeoutSecs?: number;
  preWakeLeadSecs?: number;
}

export interface CreateCloudVmRequest {
  id: string;
  hostname: string;
  relayUplink: CloudVmRelayUplink;
  claim: CloudVmClaimConfig;
  volumeEncryption: CloudVmVolumeEncryption;
  displaySidecar?: CloudVmDisplayConfig;
  enableRunner?: boolean;
  blockMetadataService?: boolean;
  opensecondVersion?: string;
  publicInboundPorts?: number[];
  sleepPolicy?: CloudVmSleepPolicy;
  startRunning?: boolean;
}

export interface CloudVmWakeRequest {
  reason?: CloudVmWakeReason;
  completeImmediately?: boolean;
}

export interface CloudVmSleepRequest {
  mode?: CloudVmSleepMode;
  completeImmediately?: boolean;
}

export interface CloudVmActivityRequest {
  kind: CloudVmActivityKind;
  advanceSeconds?: number;
}

export interface CloudVmTransitionView {
  previous: CloudVmState;
  current: CloudVmState;
  stateChanged: boolean;
  commands: string[];
  notices: string[];
}

export interface CloudVmSnapshot {
  id: string;
  hostname: string;
  state: CloudVmState;
  openInboundPorts: number[];
  zeroOpenPorts: boolean;
  sshDisabled: boolean;
  relayEndpoint: string;
  encryptionMode: string;
  hasDisplay: boolean;
  displayBind?: string | null;
  displayWidth?: number | null;
  displayHeight?: number | null;
  displayMaxFps?: number | null;
  displayWebrtc?: boolean;
  activeTasks: number;
  activeViewers: number;
  isBilledCompute: boolean;
  canHibernate: boolean;
  displayIdleTimeoutSecs: number;
  trueIdleTimeoutSecs: number;
  cloudInitBytes: number;
  createdAt: string;
  updatedAt: string;
}

export interface CloudVmsPage {
  vms: CloudVmSnapshot[];
}

export interface CloudVmActionResponse {
  vm: CloudVmSnapshot;
  transition: CloudVmTransitionView;
}

export interface DeleteCloudVmResponse {
  id: string;
  deleted: boolean;
  finalState: CloudVmState;
}

export interface CloudVmBrief {
  id: string;
  hostname: string;
  state: CloudVmState;
  hasDisplay: boolean;
  activeViewers: number;
  zeroOpenPorts: boolean;
  updatedAt: string;
}

export interface CloudVmStateSummary {
  total: number;
  running: number;
  displayAsleep: number;
  hibernated: number;
  waking: number;
  zeroOpenPorts: boolean;
  vms?: CloudVmBrief[];
}
