import { describe, expect, it } from "vitest";
import type { SignedViewerTokenDto } from "@/api";
import {
  buildSelkiesOfferSignal,
  canSleepCloudVm,
  canWakeCloudVm,
  formatCloudVmStatus,
  formatScreenControlBadge,
} from "@opensecond/ext-cloud-vm";

describe("cloudVm model", () => {
  it("maps VM lifecycle states to calm badges and wake/sleep eligibility", () => {
    expect(formatCloudVmStatus("running")).toEqual({ label: "Running", tone: "done" });
    expect(formatCloudVmStatus("display_asleep")).toEqual({ label: "Idle", tone: "warning" });
    expect(formatCloudVmStatus("hibernated")).toEqual({ label: "Sleeping", tone: "muted" });
    expect(formatCloudVmStatus("waking")).toEqual({ label: "Waking", tone: "warning" });
    expect(formatCloudVmStatus("destroyed")).toEqual({ label: "Stopped", tone: "danger" });

    expect(canWakeCloudVm("hibernated")).toBe(true);
    expect(canWakeCloudVm("display_asleep")).toBe(true);
    expect(canWakeCloudVm("running")).toBe(false);

    expect(canSleepCloudVm("running")).toBe(true);
    expect(canSleepCloudVm("hibernated")).toBe(false);
  });

  it("maps control states and constructs a Selkies SDP offer envelope", () => {
    expect(formatScreenControlBadge("observing").label).toBe("Observing");
    expect(formatScreenControlBadge("agent_in_control").tone).toBe("warning");
    expect(formatScreenControlBadge("owner_in_control")).toEqual({ label: "Owner in control", tone: "done" });

    const token: SignedViewerTokenDto = {
      claims: {
        tokenId: "tok-1",
        vmId: "vm-01",
        sessionId: "scr-1",
        viewerId: "owner-mobile",
        principal: { kind: "human", id: "owner" },
        mode: "interactive",
        issuedAt: 1000,
        expiresAt: 1120,
      },
      mac: "aa".repeat(32),
    };
    const sig = buildSelkiesOfferSignal("owner-mobile", token, 1);
    expect(sig.seq).toBe(1);
    expect(sig.viewerToken).toBe(token);
    expect(sig.message.type).toBe("offer");
    if (sig.message.type === "offer") {
      expect(sig.message.sdp.startsWith("v=0")).toBe(true);
    }
  });
});
