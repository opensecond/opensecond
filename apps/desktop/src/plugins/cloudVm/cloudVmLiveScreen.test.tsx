import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { CloudVmCard, LiveScreenModal } from "@opensecond/ext-cloud-vm/desktop";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { CloudVmSnapshot, CreateScreenSessionResponse, ScreenSessionSnapshot } from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";

afterEach(() => {
  cleanup();
  window.localStorage.clear();
});

const SAMPLE_VM: CloudVmSnapshot = {
  id: "vm-cloud-01",
  hostname: "cloud-vm-01",
  state: "running",
  openInboundPorts: [],
  zeroOpenPorts: true,
  sshDisabled: true,
  relayEndpoint: "wss://relay.opensecond.example/v1/uplink",
  encryptionMode: "luks2_local_keyfile",
  hasDisplay: true,
  displayBind: "127.0.0.1:8080",
  displayWidth: 1440,
  displayHeight: 900,
  displayMaxFps: 30,
  displayWebrtc: true,
  activeTasks: 0,
  activeViewers: 0,
  isBilledCompute: true,
  canHibernate: true,
  displayIdleTimeoutSecs: 120,
  trueIdleTimeoutSecs: 900,
  cloudInitBytes: 2048,
  createdAt: "2026-12-22T12:00:00.000Z",
  updatedAt: "2026-12-22T12:00:00.000Z",
};

function makeSession(controlState: ScreenSessionSnapshot["controlState"]): ScreenSessionSnapshot {
  return {
    id: "scr-1",
    vmId: "vm-cloud-01",
    owner: "owner",
    sidecarState: "running",
    displayBind: "127.0.0.1:8080",
    width: 1440,
    height: 900,
    maxFps: 30,
    enableWebrtc: true,
    controlState,
    activeController: controlState === "owner_in_control" ? "owner-tab" : controlState === "agent_in_control" ? "agent-tab" : null,
    activeViewerCount: 1,
    maxConcurrentViewers: 4,
    viewers: [],
    createdAt: "2026-12-22T12:00:00.000Z",
    updatedAt: "2026-12-22T12:00:00.000Z",
  };
}

function jsonRes(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

describe("CloudVmCard", () => {
  it("shows zero-open-ports badge and fires sleep/wake/screen actions", () => {
    const onWake = vi.fn();
    const onSleep = vi.fn();
    const onOpenScreen = vi.fn();

    const { rerender } = render(
      <ThemeProvider>
        <CloudVmCard vm={SAMPLE_VM} onWake={onWake} onSleep={onSleep} onOpenScreen={onOpenScreen} />
      </ThemeProvider>,
    );

    expect(screen.getByText("Zero open ports")).toBeInTheDocument();
    expect(screen.getByTestId("cloud-vm-state-vm-cloud-01")).toHaveTextContent("Running");

    fireEvent.click(screen.getByTestId("cloud-vm-sleep-vm-cloud-01"));
    expect(onSleep).toHaveBeenCalledWith("vm-cloud-01", "hibernate");

    fireEvent.click(screen.getByTestId("cloud-vm-screen-vm-cloud-01"));
    expect(onOpenScreen).toHaveBeenCalledWith(SAMPLE_VM);

    rerender(
      <ThemeProvider>
        <CloudVmCard vm={{ ...SAMPLE_VM, state: "hibernated" }} onWake={onWake} onSleep={onSleep} onOpenScreen={onOpenScreen} />
      </ThemeProvider>,
    );
    expect(screen.getByTestId("cloud-vm-state-vm-cloud-01")).toHaveTextContent("Sleeping");
    fireEvent.click(screen.getByTestId("cloud-vm-wake-vm-cloud-01"));
    expect(onWake).toHaveBeenCalledWith("vm-cloud-01");
  });
});

describe("LiveScreenModal", () => {
  it("redeems single-use token via Selkies signaling and supports instant takeover/handback/disconnect", async () => {
    const calls: string[] = [];
    const fetchMock = vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      const method = init?.method ?? "GET";
      calls.push(`${method} ${new URL(url).pathname}`);

      if (method === "POST" && url.endsWith("/api/screen/sessions")) {
        const created: CreateScreenSessionResponse = {
          session: makeSession("agent_in_control"),
          viewerToken: {
            claims: {
              tokenId: "tok-1",
              vmId: "vm-cloud-01",
              sessionId: "scr-1",
              viewerId: "owner-tab",
              principal: { kind: "human", id: "owner" },
              mode: "interactive",
              issuedAt: 1000,
              expiresAt: 1120,
            },
            mac: "aa".repeat(32),
          },
          signalingEndpoint: "/api/screen/sessions/scr-1/signal",
          transport: "webrtc_selkies",
        };
        return Promise.resolve(jsonRes(created, 201));
      }
      if (method === "POST" && url.endsWith("/signal")) {
        return Promise.resolve(
          jsonRes({
            accepted: true,
            seq: 1,
            tokenRedeemed: true,
            session: makeSession("agent_in_control"),
            reply: { type: "answer", sdp: "v=0\r\ns=selkies\r\n" },
            notices: [],
          }),
        );
      }
      if (method === "POST" && url.endsWith("/takeover")) {
        return Promise.resolve(jsonRes({ session: makeSession("owner_in_control"), notices: [] }));
      }
      if (method === "POST" && url.endsWith("/handback")) {
        return Promise.resolve(jsonRes({ session: makeSession("agent_in_control"), notices: [] }));
      }
      if (method === "DELETE" && url.endsWith("/api/screen/sessions/scr-1")) {
        return Promise.resolve(jsonRes({ id: "scr-1", closed: true, session: { ...makeSession("observing"), sidecarState: "closed" } }));
      }
      return Promise.resolve(jsonRes({ error: "not found" }, 404));
    });

    const wrappedFetch: typeof fetch = (input, init) => {
      const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
      if (url.pathname === "/api/live") return new Promise<Response>(() => undefined);
      if (url.pathname === "/api/state") {
        return Promise.resolve(
          jsonRes({
            on: true,
            busy: false,
            unread: false,
            pending: 0,
            chat: [],
            earlier: false,
            room: 1,
            rooms: [{ id: 1, name: "Home", unread: 0, needs: 0, busy: false, active: true }],
          }),
        );
      }
      return fetchMock(input, init);
    };
    const store = createWorkspaceStore({ fetchImpl: wrappedFetch, demoMode: null });
    await store.getState().connect({ primaryUrl: "http://127.0.0.1:18990", accessToken: "test-access-token" });
    const client = store.getState().getClient();
    expect(client).not.toBeNull();

    const onOpenChange = vi.fn();
    render(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <LiveScreenModal
              open
              vm={SAMPLE_VM}
              createScreenSession={(req) => client!.createScreenSession(req)}
              sendScreenSignal={(id, req) => client!.sendScreenSignal(id, req)}
              takeoverScreenSession={(id, req) => client!.takeoverScreenSession(id, req)}
              handbackScreenSession={(id, req) => client!.handbackScreenSession(id, req)}
              closeScreenSession={(id) => client!.closeScreenSession(id)}
              onOpenChange={onOpenChange}
            />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );

    await waitFor(() => {
      expect(screen.getByText("Single-use token redeemed")).toBeInTheDocument();
    });
    expect(screen.getByTestId("live-screen-control-badge")).toHaveTextContent("Observing");

    fireEvent.click(screen.getByTestId("live-screen-takeover-btn"));
    await waitFor(() => {
      expect(screen.getByTestId("live-screen-control-badge")).toHaveTextContent("Owner in control");
    });

    fireEvent.click(screen.getByTestId("live-screen-handback-btn"));
    await waitFor(() => {
      expect(screen.getByTestId("live-screen-control-badge")).toHaveTextContent("Observing");
    });

    fireEvent.click(screen.getByTestId("live-screen-disconnect-btn"));
    await waitFor(() => {
      expect(onOpenChange).toHaveBeenCalledWith(false);
    });
    expect(calls).toContain("POST /api/screen/sessions");
    expect(calls).toContain("POST /api/screen/sessions/scr-1/signal");
    expect(calls).toContain("POST /api/screen/sessions/scr-1/takeover");
    expect(calls).toContain("POST /api/screen/sessions/scr-1/handback");
    expect(calls).toContain("DELETE /api/screen/sessions/scr-1");
  });
});
