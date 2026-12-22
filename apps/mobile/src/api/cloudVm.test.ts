import { describe, expect, it } from "vitest";
import { fakeApi, json } from "@/test/fakes";

const sampleVm = (state = "running") => ({
  id: "vm-01",
  hostname: "cloud-vm-01",
  state,
  openInboundPorts: [],
  zeroOpenPorts: true,
  sshDisabled: true,
  relayEndpoint: "wss://relay.opensecond.example/v1/uplink",
  encryptionMode: "luks2_local_keyfile",
  hasDisplay: true,
  displayBind: "127.0.0.1:8080",
  activeTasks: 0,
  activeViewers: 0,
  isBilledCompute: state !== "hibernated",
  canHibernate: state === "running",
  displayIdleTimeoutSecs: 120,
  trueIdleTimeoutSecs: 900,
  cloudInitBytes: 2048,
  createdAt: "2026-12-22T12:00:00.000Z",
  updatedAt: "2026-12-22T12:00:00.000Z",
});

const sampleSession = (controlState = "agent_in_control", sidecarState = "running") => ({
  id: "scr-1",
  vmId: "vm-01",
  owner: "owner",
  sidecarState,
  displayBind: "127.0.0.1:8080",
  width: 1440,
  height: 900,
  maxFps: 30,
  enableWebrtc: true,
  controlState,
  activeViewerCount: sidecarState === "running" ? 1 : 0,
  maxConcurrentViewers: 4,
  viewers: [],
  createdAt: "2026-12-22T12:00:00.000Z",
  updatedAt: "2026-12-22T12:00:00.000Z",
});

const sampleToken = {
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

describe("cloudVm & liveScreen endpoints", () => {
  it("lists, sleeps, and wakes cloud VMs", async () => {
    const { server, api } = fakeApi();
    server.on("GET", "/api/cloud/vms", () => json(200, { vms: [sampleVm("running")] }));
    server.on("POST", "/api/cloud/vms/vm-01/sleep", () =>
      json(200, {
        vm: sampleVm("hibernated"),
        transition: { previous: "running", current: "hibernated", stateChanged: true, commands: [], notices: [] },
      }),
    );
    server.on("POST", "/api/cloud/vms/vm-01/wake", () =>
      json(200, {
        vm: sampleVm("running"),
        transition: { previous: "hibernated", current: "running", stateChanged: true, commands: [], notices: [] },
      }),
    );

    const list = await api.cloudVm.list();
    expect(list.vms).toHaveLength(1);
    expect(list.vms[0]!.zeroOpenPorts).toBe(true);

    const slept = await api.cloudVm.sleep("vm-01", { mode: "hibernate", completeImmediately: true });
    expect(slept.vm.state).toBe("hibernated");

    const woke = await api.cloudVm.wake("vm-01", { reason: "knock_to_wake", completeImmediately: true });
    expect(woke.vm.state).toBe("running");
  });

  it("opens live-screen session, redeems single-use token, takes over, hands back, and closes", async () => {
    const { server, api } = fakeApi();
    server.on("POST", "/api/screen/sessions", () =>
      json(201, {
        session: sampleSession("agent_in_control", "running"),
        viewerToken: sampleToken,
        signalingEndpoint: "/api/screen/sessions/scr-1/signal",
        transport: "webrtc_selkies",
      }),
    );
    server.on("POST", "/api/screen/sessions/scr-1/signal", () =>
      json(200, {
        accepted: true,
        seq: 1,
        tokenRedeemed: true,
        session: sampleSession("agent_in_control", "running"),
        reply: { type: "answer", sdp: "v=0\r\ns=selkies\r\n" },
        notices: [],
      }),
    );
    server.on("POST", "/api/screen/sessions/scr-1/takeover", () =>
      json(200, { session: sampleSession("owner_in_control", "running"), notices: [] }),
    );
    server.on("POST", "/api/screen/sessions/scr-1/handback", () =>
      json(200, { session: sampleSession("agent_in_control", "running"), notices: [] }),
    );
    server.on("DELETE", "/api/screen/sessions/scr-1", () =>
      json(200, { id: "scr-1", closed: true, session: sampleSession("observing", "closed"), notices: [] }),
    );

    const created = await api.liveScreen.create({ vmId: "vm-01", mode: "interactive", enableWebrtc: true });
    expect(created.transport).toBe("webrtc_selkies");

    const sig = await api.liveScreen.signal("scr-1", {
      viewerId: "owner-mobile",
      viewerToken: created.viewerToken,
      seq: 1,
      message: { type: "offer", sdp: "v=0\r\ns=mobile\r\n" },
    });
    expect(sig.accepted && sig.tokenRedeemed).toBe(true);

    const took = await api.liveScreen.takeover("scr-1", { viewerId: "owner-mobile" });
    expect(took.session.controlState).toBe("owner_in_control");

    const back = await api.liveScreen.handback("scr-1", { viewerId: "owner-mobile" });
    expect(back.session.controlState).toBe("agent_in_control");

    const closed = await api.liveScreen.close("scr-1");
    expect(closed.closed).toBe(true);
  });
});
