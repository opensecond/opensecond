export type CloudVmState =
  "provisioning" | "running" | "display_asleep" | "hibernating" | "hibernated" | "waking" | "stopping" | "destroyed";

export type CloudVmWakeReason = "knock_to_wake" | "scheduled_pre_wake" | "active_task" | "viewer_attached";

export type CloudVmSleepMode = "display" | "hibernate";

export type CloudVmActivityKind = "mutating" | "display_interaction" | "background_poll" | "tick";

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

export interface CloudVmTransitionView {
  previous: CloudVmState;
  current: CloudVmState;
  stateChanged: boolean;
  commands: string[];
  notices: string[];
}

export interface CloudVmWakeRequest {
  reason?: CloudVmWakeReason;
  completeImmediately?: boolean;
}

export interface CloudVmSleepRequest {
  mode?: CloudVmSleepMode;
  completeImmediately?: boolean;
}

export interface CloudVmActionResponse {
  vm: CloudVmSnapshot;
  transition: CloudVmTransitionView;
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
