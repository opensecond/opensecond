import type { CloudVmState, ScreenControlState, ScreenSignalRequest, SignedViewerTokenDto } from "@/api";
import type { ChipTone } from "@/ui";

export function vmStatusDisplay(state: CloudVmState): { label: string; tone: ChipTone } {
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

export function canWakeCloudVm(state: CloudVmState): boolean {
  return state === "display_asleep" || state === "hibernated" || state === "hibernating";
}

export function canSleepCloudVm(state: CloudVmState): boolean {
  return state === "running" || state === "display_asleep";
}

export function controlStateBadge(state: ScreenControlState): { label: string; tone: ChipTone } {
  switch (state) {
    case "owner_in_control":
      return { label: "Owner in control", tone: "done" };
    case "agent_in_control":
      return { label: "Observing · agent active", tone: "warning" };
    case "observing":
      return { label: "Observing", tone: "muted" };
  }
}

export const MOBILE_FALLBACK_OFFER_SDP = "v=0\r\no=- 1 1 IN IP4 127.0.0.1\r\ns=opensecond-mobile\r\nt=0 0\r\n";

export function buildSelkiesOfferSignal(viewerId: string, viewerToken: SignedViewerTokenDto, seq: number): ScreenSignalRequest {
  return {
    viewerId,
    viewerToken,
    seq,
    message: { type: "offer", sdp: MOBILE_FALLBACK_OFFER_SDP },
  };
}
