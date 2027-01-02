import type { CloudVmSnapshot, OpenSecondState, TaskArtifact, TaskLink, TaskPage } from "@/api/types.ts";
import { splitOutputs } from "./threadHelpers.ts";
import type { ChannelThreadItem } from "./threadModel.ts";

export type DesktopLiveScreenTarget =
  { kind: "cloudVm"; vmId: string; hostname: string; label: string } | { kind: "browser"; label: string } | null;

export interface ThreadOutputsBundle {
  preview: TaskArtifact | null;
  files: TaskArtifact[];
  media: TaskArtifact[];
  logs: TaskArtifact[];
  prLinks: TaskLink[];
  totalCount: number;
}

export interface ResolveDesktopLiveScreenOptions {
  browserEnabled?: boolean;
  cloudVmEnabled?: boolean;
}

/** Resolves the active Live Screen target for the Desktop ThreadPane header pill. */
export function resolveDesktopLiveScreen(
  state: OpenSecondState | null | undefined,
  options?: ResolveDesktopLiveScreenOptions,
): DesktopLiveScreenTarget {
  if (options?.browserEnabled !== false && state?.browser?.connected) {
    return { kind: "browser", label: state.browser.control === "owner" ? "Live screen · yours" : "Live screen" };
  }
  if (options?.cloudVmEnabled !== false) {
    const vms = state?.cloudVms?.vms ?? [];
    const activeScreen = state?.liveScreen?.sessions?.find((s) => s.sidecarState === "running");
    if (activeScreen) {
      const host = vms.find((v) => v.id === activeScreen.vmId)?.hostname ?? activeScreen.vmId;
      return { kind: "cloudVm", vmId: activeScreen.vmId, hostname: host, label: "Live screen" };
    }
    const vm = vms.find((v) => v.hasDisplay && (v.state === "running" || v.activeViewers > 0));
    if (vm) return { kind: "cloudVm", vmId: vm.id, hostname: vm.hostname, label: "Live screen" };
  }
  return null;
}

/** Builds a minimal `CloudVmSnapshot` fallback if `/api/cloud/vms` hasn't hydrated yet. */
export function fallbackCloudVmSnapshot(vmId: string, hostname: string): CloudVmSnapshot {
  const now = new Date().toISOString();
  return {
    id: vmId,
    hostname,
    state: "running",
    openInboundPorts: [],
    zeroOpenPorts: true,
    sshDisabled: true,
    relayEndpoint: "",
    encryptionMode: "e2ee",
    hasDisplay: true,
    displayBind: "127.0.0.1:8080",
    activeTasks: 1,
    activeViewers: 0,
    isBilledCompute: true,
    canHibernate: true,
    displayIdleTimeoutSecs: 300,
    trueIdleTimeoutSecs: 900,
    cloudInitBytes: 0,
    createdAt: now,
    updatedAt: now,
  };
}

/** Aggregates HTML report preview, files, media, logs, and PR/external links for a ThreadPane. */
export function collectThreadOutputs(fetchedTask: TaskPage | null, thread: ChannelThreadItem): ThreadOutputsBundle {
  const { preview, media, files, logs } = splitOutputs(fetchedTask?.artifacts ?? []);
  const prLinks: TaskLink[] = [];
  const seen = new Set<string>();
  for (const link of fetchedTask?.links ?? []) {
    if (/^https?:\/\//i.test(link.ref) || link.kind === "pr" || link.ref.toLowerCase().includes("/pull/")) {
      seen.add(link.ref);
      prLinks.push(link);
    }
  }
  if (thread.externalUrl && !seen.has(thread.externalUrl)) {
    prLinks.push({
      kind: thread.prNumber != null ? "pr" : "link",
      ref: thread.externalUrl,
      title: thread.prNumber != null ? `PR #${thread.prNumber}` : thread.externalUrl,
    });
  }
  const totalCount = (preview ? 1 : 0) + files.length + media.length + prLinks.length;
  return { preview, files, media, logs, prLinks, totalCount };
}
