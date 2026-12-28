import type { CloudVmSnapshot, CloudVmState, ScreenControlState } from "@opensecond/api-types";

/** Semantic display tone for Cloud VM and screen control badges. */
export type CloudVmStatusTone = "done" | "warning" | "muted" | "danger";

/** Label and semantic tone pair for displaying Cloud VM or screen control state. */
export interface CloudVmStatusDisplay {
  readonly label: string;
  readonly tone: CloudVmStatusTone;
}

/** Formats a Cloud VM lifecycle state into a short human-readable badge descriptor. */
export function formatCloudVmStatus(state: CloudVmState): CloudVmStatusDisplay {
  switch (state) {
    case "running":
      return { label: "Running", tone: "done" };
    case "display_asleep":
      return { label: "Idle", tone: "warning" };
    case "hibernating":
    case "hibernated":
      return { label: "Sleeping", tone: "muted" };
    case "waking":
    case "provisioning":
      return { label: "Waking", tone: "warning" };
    case "stopping":
    case "destroyed":
      return { label: "Stopped", tone: "danger" };
  }
}

/** Returns `true` when a VM in `state` can accept a wake request. */
export function canWakeCloudVm(state: CloudVmState): boolean {
  return state === "display_asleep" || state === "hibernated" || state === "hibernating";
}

/** Returns `true` when a VM in `state` can accept a sleep/hibernate request. */
export function canSleepCloudVm(state: CloudVmState): boolean {
  return state === "running" || state === "display_asleep";
}

/** Returns `true` when the VM is currently awake (`running` or `display_asleep`). */
export function isCloudVmAwake(state: CloudVmState): boolean {
  return state === "running" || state === "display_asleep";
}

/** Returns `true` when the VM is in an intermediate lifecycle transition state. */
export function isCloudVmTransitioning(state: CloudVmState): boolean {
  return state === "provisioning" || state === "waking" || state === "hibernating" || state === "stopping";
}

/** Formats a Live Screen control state into a short human-readable badge descriptor. */
export function formatScreenControlBadge(state: ScreenControlState): CloudVmStatusDisplay {
  switch (state) {
    case "owner_in_control":
      return { label: "Owner in control", tone: "done" };
    case "agent_in_control":
      return { label: "Observing · agent active", tone: "warning" };
    case "observing":
      return { label: "Observing", tone: "muted" };
  }
}

/** Aggregates lifecycle and viewer counts across a list of Cloud VM snapshots. */
export function summarizeCloudVmCounts(vms: readonly Pick<CloudVmSnapshot, "state" | "isBilledCompute" | "activeViewers">[]): {
  readonly total: number;
  readonly running: number;
  readonly idle: number;
  readonly sleeping: number;
  readonly waking: number;
  readonly stopped: number;
  readonly billed: number;
  readonly activeViewers: number;
} {
  let running = 0;
  let idle = 0;
  let sleeping = 0;
  let waking = 0;
  let stopped = 0;
  let billed = 0;
  let activeViewers = 0;
  for (const vm of vms) {
    if (vm.isBilledCompute) billed += 1;
    activeViewers += vm.activeViewers;
    switch (vm.state) {
      case "running":
        running += 1;
        break;
      case "display_asleep":
        idle += 1;
        break;
      case "hibernating":
      case "hibernated":
        sleeping += 1;
        break;
      case "waking":
      case "provisioning":
        waking += 1;
        break;
      case "stopping":
      case "destroyed":
        stopped += 1;
        break;
    }
  }
  return { total: vms.length, running, idle, sleeping, waking, stopped, billed, activeViewers };
}

/** Formats a compact one-line summary of Cloud VM states. */
export function formatCloudVmSummary(vms: readonly Pick<CloudVmSnapshot, "state">[]): string {
  if (vms.length === 0) return "No cloud VMs";
  let running = 0;
  let idle = 0;
  let sleeping = 0;
  let waking = 0;
  let stopped = 0;
  for (const vm of vms) {
    switch (vm.state) {
      case "running":
        running += 1;
        break;
      case "display_asleep":
        idle += 1;
        break;
      case "hibernating":
      case "hibernated":
        sleeping += 1;
        break;
      case "waking":
      case "provisioning":
        waking += 1;
        break;
      case "stopping":
      case "destroyed":
        stopped += 1;
        break;
    }
  }
  const parts: string[] = [];
  if (running > 0) parts.push(`${running} running`);
  if (idle > 0) parts.push(`${idle} idle`);
  if (waking > 0) parts.push(`${waking} waking`);
  if (sleeping > 0) parts.push(`${sleeping} sleeping`);
  if (stopped > 0) parts.push(`${stopped} stopped`);
  return parts.join(" · ");
}
