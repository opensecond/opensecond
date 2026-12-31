import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { ProvisionProvidersResponse, ProvisionRunSnapshot } from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { ConnectionsPage } from "@/features/connections/ConnectionsPage.tsx";
import { SettingsDevicesPane } from "@/features/settings/SettingsDevicesAndHutPanes.tsx";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { CloudProvisionerDialog } from "./CloudProvisionerDialog.tsx";
import { HutsPage } from "./HutsPage.tsx";
import { MoveServerDialog } from "./MoveServerDialog.tsx";

afterEach(() => {
  cleanup();
  window.localStorage.clear();
});

const encoder = new TextEncoder();

function parseJsonBody(init?: RequestInit): Record<string, unknown> {
  return typeof init?.body === "string" ? (JSON.parse(init.body) as Record<string, unknown>) : {};
}

function jsonRes(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

function sseRes(frames: { event: string; data: unknown }[]): Response {
  const stream = new ReadableStream<Uint8Array>({
    start(ctrl) {
      for (const frame of frames) {
        ctrl.enqueue(encoder.encode(`event: ${frame.event}\ndata: ${JSON.stringify(frame.data)}\n\n`));
      }
      ctrl.close();
    },
  });
  return new Response(stream, { status: 200, headers: { "Content-Type": "text/event-stream" } });
}

const TEST_CATALOG: ProvisionProvidersResponse = {
  openTcpPorts: [22, 80, 443],
  maxUserDataBytes: 32768,
  supportedSshKeyTypes: ["ssh-ed25519", "ssh-rsa"],
  providers: [
    {
      provider: "hetzner",
      displayName: "Hetzner Cloud",
      hasApi: true,
      tokenEnvVar: "HCLOUD_TOKEN",
      regions: [
        { id: "ash", name: "Ashburn, VA", available: true },
        { id: "fsn1", name: "Falkenstein, DE", available: true },
      ],
      sizes: [
        {
          id: "cpx21",
          name: "CPX21 (3 vCPU / 4 GiB AMD)",
          vcpus: 3,
          memoryMb: 4096,
          diskGb: 80,
          architecture: "x86_64",
          regions: ["ash", "fsn1"],
          available: true,
        },
        {
          id: "cax11",
          name: "CAX11 (2 vCPU / 4 GiB Arm64)",
          vcpus: 2,
          memoryMb: 4096,
          diskGb: 40,
          architecture: "arm64",
          regions: ["fsn1"],
          available: true,
        },
      ],
    },
    {
      provider: "digital_ocean",
      displayName: "DigitalOcean",
      hasApi: true,
      tokenEnvVar: "DO_API_TOKEN",
      regions: [{ id: "nyc3", name: "New York 3", available: true }],
      sizes: [
        {
          id: "s-2vcpu-4gb",
          name: "Basic 2 vCPU / 4 GiB",
          vcpus: 2,
          memoryMb: 4096,
          diskGb: 80,
          architecture: "x86_64",
          regions: ["nyc3"],
          available: true,
        },
      ],
    },
    {
      provider: "generic_linux",
      displayName: "Generic Linux",
      hasApi: false,
      regions: [],
      sizes: [],
    },
  ],
};

function makeRun(overrides: Partial<ProvisionRunSnapshot> = {}): ProvisionRunSnapshot {
  return {
    id: "prov_101",
    spec: {
      provider: "hetzner",
      region: "ash",
      size: "cpx21",
      hostname: "os-cloud-1",
      sshKeyCount: 1,
      joinPrimary: true,
      enableEncryptedDataVolume: true,
      enableBackups: false,
      autoDeleteOnFailure: true,
    },
    stage: "validating",
    destroyed: false,
    startedAt: "2026-12-20T12:00:00Z",
    updatedAt: "2026-12-20T12:00:00Z",
    events: [
      {
        runId: "prov_101",
        sequence: 0,
        stage: "validating",
        elapsedMs: 10,
        event: { kind: "entered" },
        timestamp: "2026-12-20T12:00:00Z",
      },
    ],
    ...overrides,
  };
}

function renderLive(node: React.ReactNode, fetchImpl: typeof fetch, stateOverrides: Record<string, unknown> = {}) {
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
          ...stateOverrides,
        }),
      );
    }
    return fetchImpl(input, init);
  };
  const store = createWorkspaceStore({ fetchImpl: wrappedFetch, demoMode: null });
  return {
    store,
    ...render(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>{node}</WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    ),
  };
}

describe("Wave 4 · MoveServerDialog", () => {
  it("parses URL#code, requires safety confirmation, streams promotion phases, and wipes secrets", async () => {
    const started: unknown[] = [];
    const fetchImpl: typeof fetch = (input, init) => {
      const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
      if (url.pathname === "/api/workspace/migrations" && init?.method === "POST") {
        started.push(parseJsonBody(init));
        return Promise.resolve(
          jsonRes(
            {
              id: "mig_9",
              phase: "preparing",
              bytesTransferred: 0,
              totalBytes: 2048,
              message: "Preparing workspace pull",
              sourceUrl: "https://old.example.com",
              promotePrimary: true,
              startedAt: "2026-12-20T12:00:00Z",
              updatedAt: "2026-12-20T12:00:00Z",
            },
            202,
          ),
        );
      }
      if (url.pathname === "/api/workspace/migrations/mig_9/events") {
        return Promise.resolve(
          sseRes([
            {
              event: "migration",
              data: {
                id: "mig_9",
                seq: 1,
                phase: "transferring",
                bytesTransferred: 1024,
                totalBytes: 2048,
                message: "Streaming sealed bundle",
                timestamp: "2026-12-20T12:00:01Z",
              },
            },
            {
              event: "migration",
              data: {
                id: "mig_9",
                seq: 2,
                phase: "verifying",
                bytesTransferred: 2048,
                totalBytes: 2048,
                message: "Verifying integrity",
                timestamp: "2026-12-20T12:00:02Z",
              },
            },
            {
              event: "migration",
              data: {
                id: "mig_9",
                seq: 3,
                phase: "promoting",
                bytesTransferred: 2048,
                totalBytes: 2048,
                message: "Promoting primary",
                timestamp: "2026-12-20T12:00:03Z",
              },
            },
            {
              event: "migration",
              data: {
                id: "mig_9",
                seq: 4,
                phase: "demoting_source",
                bytesTransferred: 2048,
                totalBytes: 2048,
                message: "Demoting old primary",
                timestamp: "2026-12-20T12:00:04Z",
              },
            },
            {
              event: "migration",
              data: {
                id: "mig_9",
                seq: 5,
                phase: "completed",
                bytesTransferred: 2048,
                totalBytes: 2048,
                message: "Completed",
                timestamp: "2026-12-20T12:00:05Z",
              },
            },
          ]),
        );
      }
      if (url.pathname === "/api/workspace/migrations/mig_9") {
        return Promise.resolve(
          jsonRes({
            id: "mig_9",
            phase: "completed",
            bytesTransferred: 2048,
            totalBytes: 2048,
            message: "Completed",
            sourceUrl: "https://old.example.com",
            promotePrimary: true,
            startedAt: "2026-12-20T12:00:00Z",
            updatedAt: "2026-12-20T12:00:05Z",
            manifest: {
              formatVersion: 1,
              createdAt: "2026-12-20T12:00:00Z",
              includesMachineKey: false,
              entries: [{ path: "opensecond.db", size: 2048, sha256: "abcdef0123456789" }],
              totalBytes: 2048,
              sha256: "abcdef0123456789abcdef0123456789",
            },
          }),
        );
      }
      return Promise.resolve(jsonRes({}));
    };

    const onCompleted = vi.fn();
    const { store } = renderLive(<MoveServerDialog open onOpenChange={() => undefined} onCompleted={onCompleted} />, fetchImpl);
    await store.getState().connect({ primaryUrl: "http://127.0.0.1:18990", accessToken: "tok" });

    fireEvent.change(await screen.findByTestId("migration-transfer-code"), {
      target: { value: "https://old.example.com#oswt_test_code_123456" },
    });
    expect(screen.getByTestId("migration-source-url")).toHaveValue("https://old.example.com");
    expect(screen.getByTestId("migration-transfer-code")).toHaveValue("oswt_test_code_123456");

    const startBtn = screen.getByTestId("migration-start-btn");
    expect(startBtn).toBeDisabled();
    fireEvent.click(within(screen.getByTestId("migration-confirm-checkbox")).getByRole("checkbox"));
    expect(startBtn).toBeEnabled();

    fireEvent.click(startBtn);
    await waitFor(() => expect(screen.getByTestId("workspace-manifest-summary")).toBeInTheDocument());
    expect(screen.getByTestId("migration-progress")).toHaveTextContent("completed");
    expect(started[0]).toMatchObject({
      sourceUrl: "https://old.example.com",
      code: "oswt_test_code_123456",
      promotePrimary: true,
    });
    expect(onCompleted).toHaveBeenCalledTimes(1);
    expect(window.localStorage.length).toBe(0);
  });

  it("surfaces rolled_back error states during migration", async () => {
    const fetchImpl: typeof fetch = (input, init) => {
      const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
      if (url.pathname === "/api/workspace/migrations" && init?.method === "POST") {
        return Promise.resolve(
          jsonRes(
            {
              id: "mig_rb",
              phase: "preparing",
              bytesTransferred: 0,
              message: "Starting",
              sourceUrl: "https://old.example.com",
              promotePrimary: false,
              startedAt: "2026-12-20T12:00:00Z",
              updatedAt: "2026-12-20T12:00:00Z",
            },
            202,
          ),
        );
      }
      if (url.pathname === "/api/workspace/migrations/mig_rb/events") {
        return Promise.resolve(
          sseRes([
            {
              event: "migration",
              data: {
                id: "mig_rb",
                seq: 1,
                phase: "rolled_back",
                bytesTransferred: 512,
                message: "Checksum mismatch",
                error: "Manifest SHA-256 verification failed",
                timestamp: "2026-12-20T12:00:02Z",
              },
            },
          ]),
        );
      }
      if (url.pathname === "/api/workspace/migrations/mig_rb") {
        return Promise.resolve(
          jsonRes({
            id: "mig_rb",
            phase: "rolled_back",
            bytesTransferred: 512,
            message: "Checksum mismatch",
            error: "Manifest SHA-256 verification failed",
            sourceUrl: "https://old.example.com",
            promotePrimary: false,
            startedAt: "2026-12-20T12:00:00Z",
            updatedAt: "2026-12-20T12:00:02Z",
          }),
        );
      }
      return Promise.resolve(jsonRes({}));
    };

    const { store } = renderLive(<MoveServerDialog open onOpenChange={() => undefined} />, fetchImpl);
    await store.getState().connect({ primaryUrl: "http://127.0.0.1:18990", accessToken: "tok" });
    fireEvent.change(await screen.findByTestId("migration-source-url"), { target: { value: "https://old.example.com" } });
    fireEvent.change(screen.getByTestId("migration-transfer-code"), { target: { value: "oswt_test_code_bad" } });
    fireEvent.click(within(screen.getByTestId("migration-confirm-checkbox")).getByRole("checkbox"));
    fireEvent.click(screen.getByTestId("migration-start-btn"));

    expect(await screen.findByTestId("migration-error")).toHaveTextContent("Manifest SHA-256 verification failed");
    expect(screen.getByTestId("migration-progress")).toHaveTextContent("rolled back");
  });

  it("mints transfer code in Export mode and restores archive with restart notice in Restore mode", async () => {
    const fetchImpl: typeof fetch = (input, init) => {
      const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
      if (url.pathname === "/api/workspace/transfer-code" && init?.method === "POST") {
        return Promise.resolve(
          jsonRes({
            code: "oswt_export_code_9999",
            expiresAt: "2026-12-20T12:10:00Z",
            sourceUrl: "https://primary.example.com",
            fingerprint: "deadbeef01234567",
            includeMachineKey: false,
          }),
        );
      }
      if (url.pathname === "/api/workspace/restore" && init?.method === "POST") {
        return Promise.resolve(
          jsonRes({
            restored: true,
            machineKeyRestored: false,
            restartRequired: true,
            manifest: {
              formatVersion: 1,
              createdAt: "2026-12-20T12:00:00Z",
              includesMachineKey: false,
              entries: [{ path: "opensecond.db", size: 12, sha256: "1111222233334444" }],
              totalBytes: 12,
              sha256: "9999888877776666",
            },
          }),
        );
      }
      return Promise.resolve(jsonRes({}));
    };

    const { store, rerender } = renderLive(<MoveServerDialog open initialMode="export" onOpenChange={() => undefined} />, fetchImpl);
    await store.getState().connect({ primaryUrl: "http://127.0.0.1:18990", accessToken: "tok" });
    fireEvent.click(await screen.findByTestId("export-mint-code-btn"));
    expect(await screen.findByTestId("export-transfer-code-result")).toHaveTextContent("deadbeef01234567");
    expect(screen.getByTestId("export-transfer-code-result")).toHaveTextContent("--join-primary");

    // Closing wipes minted transfer ticket
    rerender(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <MoveServerDialog open={false} initialMode="export" onOpenChange={() => undefined} />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );
    rerender(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <MoveServerDialog open initialMode="restore" onOpenChange={() => undefined} />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );
    expect(screen.queryByTestId("export-transfer-code-result")).not.toBeInTheDocument();

    const fileInput = await screen.findByTestId("restore-file-input");
    const file = new File([new Uint8Array([1, 2, 3])], "backup.oswt", { type: "application/octet-stream" });
    fireEvent.change(fileInput, { target: { files: [file] } });
    fireEvent.change(screen.getByTestId("restore-transfer-key"), { target: { value: "b64url-test-key" } });
    fireEvent.click(within(screen.getByTestId("restore-confirm-checkbox")).getByRole("checkbox"));
    fireEvent.click(screen.getByTestId("restore-submit-btn"));

    expect(await screen.findByTestId("restore-restart-notice")).toBeInTheDocument();
    expect(screen.getByTestId("restore-transfer-key")).toHaveValue("");
  });
});

describe("Wave 4 · CloudProvisionerDialog", () => {
  it("supports Hetzner region-filtered Arm64 sizes, write-only tokens, SSE progress, rollback, and destroy", async () => {
    let runBody: Record<string, unknown> | null = null;
    const fetchImpl: typeof fetch = (input, init) => {
      const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
      if (url.pathname === "/api/provisioning/providers") return Promise.resolve(jsonRes(TEST_CATALOG));
      if (url.pathname === "/api/provisioning/runs" && (!init?.method || init.method === "GET")) {
        return Promise.resolve(jsonRes({ runs: [] }));
      }
      if (url.pathname === "/api/provisioning/render" && init?.method === "POST") {
        return Promise.resolve(
          jsonRes({
            provider: "hetzner",
            cloudInit: "#cloud-config\nhostname: os-cloud-1\n",
            cloudInitBytes: 34,
            openTcpPorts: [22, 80, 443],
          }),
        );
      }
      if (url.pathname === "/api/provisioning/runs" && init?.method === "POST") {
        runBody = parseJsonBody(init);
        return Promise.resolve(jsonRes(makeRun(), 202));
      }
      if (url.pathname === "/api/provisioning/runs/prov_101/events") {
        return Promise.resolve(
          sseRes([
            {
              event: "provision",
              data: {
                runId: "prov_101",
                sequence: 1,
                stage: "creating_server",
                elapsedMs: 500,
                event: { kind: "entered" },
                timestamp: "2026-12-20T12:00:01Z",
              },
            },
            {
              event: "provision",
              data: {
                runId: "prov_101",
                sequence: 2,
                stage: "waiting_for_ip",
                elapsedMs: 1200,
                serverId: "777",
                event: { kind: "waiting", attempt: 1, observed: "starting" },
                timestamp: "2026-12-20T12:00:02Z",
              },
            },
            {
              event: "provision",
              data: {
                runId: "prov_101",
                sequence: 3,
                stage: "ready",
                elapsedMs: 4200,
                serverId: "777",
                ipv4: "203.0.113.42",
                event: { kind: "entered" },
                timestamp: "2026-12-20T12:00:04Z",
              },
            },
          ]),
        );
      }
      if (url.pathname === "/api/provisioning/runs/prov_101/destroy" && init?.method === "POST") {
        return Promise.resolve(
          jsonRes({
            id: "prov_101",
            destroyed: true,
            canceled: false,
            serverId: "777",
            run: makeRun({ stage: "ready", destroyed: true, serverId: "777", ipv4: "203.0.113.42" }),
          }),
        );
      }
      return Promise.resolve(jsonRes({}));
    };

    const onProvisioned = vi.fn();
    const { store } = renderLive(<CloudProvisionerDialog open onOpenChange={() => undefined} onProvisioned={onProvisioned} />, fetchImpl);
    await store.getState().connect({ primaryUrl: "http://127.0.0.1:18990", accessToken: "tok" });

    // Switch region from Ashburn (ash) to Falkenstein (fsn1) so Arm64 CAX11 becomes selectable
    const regionTrigger = within(await screen.findByTestId("provision-region-select")).getByRole("combobox");
    await waitFor(() => expect(regionTrigger).toHaveTextContent("Ashburn, VA"));
    fireEvent.click(regionTrigger);
    fireEvent.click(screen.getByRole("option", { name: /Falkenstein, DE/i }));

    const sizeTrigger = within(screen.getByTestId("provision-size-select")).getByRole("combobox");
    fireEvent.click(sizeTrigger);
    fireEvent.click(screen.getByRole("option", { name: /CAX11/i }));

    // Preview cloud-init
    fireEvent.click(screen.getByTestId("provision-preview-btn"));
    expect(await screen.findByTestId("provision-rendered-output")).toHaveTextContent("#cloud-config");

    // Start run with write-only token
    fireEvent.change(screen.getByTestId("provision-api-token"), { target: { value: "tok-test-hetzner" } });
    fireEvent.change(screen.getByTestId("provision-ssh-keys"), {
      target: { value: "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAITestKey user@test" },
    });
    fireEvent.click(screen.getByTestId("provision-start-btn"));

    await waitFor(() => expect(screen.getByTestId("provision-progress")).toHaveTextContent("203.0.113.42"));
    expect(screen.getByTestId("provision-progress")).toHaveTextContent("777");
    expect(runBody).toMatchObject({ provider: "hetzner", region: "fsn1", size: "cax11" });
    expect(onProvisioned).toHaveBeenCalledTimes(1);
    expect(JSON.stringify(window.localStorage)).not.toContain("tok-test-hetzner");

    // Destroy finished server with write-only token
    const destroyInput = screen.getByLabelText("Provider API token to destroy server");
    fireEvent.change(destroyInput, { target: { value: "tok-test-hetzner-destroy" } });
    fireEvent.click(screen.getByTestId("provision-destroy-btn"));
    await waitFor(() => expect(screen.getByTestId("provision-progress")).toHaveTextContent("destroyed"));
    expect(window.localStorage.length).toBe(0);
  });

  it("supports DigitalOcean runs and Linux VPS one-line installer rendering with --join-primary", async () => {
    let lastProvider: string | null = null;
    const fetchImpl: typeof fetch = (input, init) => {
      const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
      if (url.pathname === "/api/provisioning/providers") return Promise.resolve(jsonRes(TEST_CATALOG));
      if (url.pathname === "/api/provisioning/runs" && (!init?.method || init.method === "GET")) {
        return Promise.resolve(jsonRes({ runs: [] }));
      }
      if (url.pathname === "/api/provisioning/render" && init?.method === "POST") {
        const body = parseJsonBody(init);
        lastProvider = typeof body.provider === "string" ? body.provider : null;
        return Promise.resolve(
          jsonRes({
            provider: "generic_linux",
            installCommand: "curl -fsSL https://opensecond.ai/install.sh | sudo sh -s -- --join-primary 'https://p#oswt_x'",
            openTcpPorts: [22, 80, 443],
            joinTransfer: {
              expiresAt: "2026-12-20T12:10:00Z",
              sourceUrl: "https://primary.example.com",
              fingerprint: "feedface12345678",
              includeMachineKey: false,
            },
          }),
        );
      }
      if (url.pathname === "/api/provisioning/runs" && init?.method === "POST") {
        const body = parseJsonBody(init);
        lastProvider = typeof body.provider === "string" ? body.provider : null;
        return Promise.resolve(
          jsonRes(
            makeRun({
              id: "prov_do",
              spec: {
                provider: "digital_ocean",
                region: "nyc3",
                size: "s-2vcpu-4gb",
                hostname: "os-do-1",
                sshKeyCount: 1,
                joinPrimary: false,
                enableEncryptedDataVolume: true,
                enableBackups: false,
                autoDeleteOnFailure: true,
              },
              stage: "failed",
              error: "Provider API timeout",
              rollback: { outcome: "destroyed", serverId: "do-99" },
            }),
            202,
          ),
        );
      }
      if (url.pathname === "/api/provisioning/runs/prov_do/events") {
        return Promise.resolve(
          sseRes([
            {
              event: "provision",
              data: {
                runId: "prov_do",
                sequence: 1,
                stage: "failed",
                elapsedMs: 1000,
                event: {
                  kind: "failed",
                  failedStage: "bootstrapping",
                  error: "Provider API timeout",
                  rollback: { outcome: "destroyed", serverId: "do-99" },
                },
                timestamp: "2026-12-20T12:00:01Z",
              },
            },
          ]),
        );
      }
      return Promise.resolve(jsonRes({}));
    };

    const { store } = renderLive(<CloudProvisionerDialog open onOpenChange={() => undefined} />, fetchImpl);
    await store.getState().connect({ primaryUrl: "http://127.0.0.1:18990", accessToken: "tok" });

    // Linux VPS flow
    fireEvent.click(await screen.findByRole("radio", { name: "Linux VPS" }));
    fireEvent.click(screen.getByRole("switch", { name: /Join & promote as Primary/i }));
    fireEvent.click(screen.getByTestId("provision-linux-render-btn"));
    expect(await screen.findByTestId("provision-install-command")).toHaveTextContent("--join-primary");
    expect(screen.getByTestId("provision-rendered-output")).toHaveTextContent("feedface12345678");
    expect(lastProvider).toBe("generic_linux");

    // DigitalOcean flow with rollback outcome
    fireEvent.click(screen.getByRole("radio", { name: "DigitalOcean" }));
    fireEvent.change(screen.getByTestId("provision-api-token"), { target: { value: "tok-test-do" } });
    fireEvent.change(screen.getByTestId("provision-ssh-keys"), {
      target: { value: "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAITestKey user@test" },
    });
    fireEvent.click(screen.getByTestId("provision-start-btn"));
    expect(await screen.findByTestId("provision-run-error")).toHaveTextContent("Provider API timeout");
    expect(screen.getByTestId("provision-progress")).toHaveTextContent("destroyed server do-99");
    expect(lastProvider).toBe("digital_ocean");
  });
});

describe("Wave 4 · HutsPage, SettingsDevicesPane & YourComputer live integration", () => {
  it("renders live companion health & cloud server runs on HutsPage and opens lazy dialogs", async () => {
    const fetchImpl: typeof fetch = (input) => {
      const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
      if (url.pathname === "/api/machines") {
        return Promise.resolve(
          jsonRes({
            at: "2026-12-20T12:00:00Z",
            machines: [{ id: "srv-1", name: "Primary Box", platform: "linux", state: "ok", status: "ok" }],
          }),
        );
      }
      if (url.pathname === "/api/runners") {
        return Promise.resolve(
          jsonRes({ runners: [{ name: "laptop-1", place: "Work Laptop", platform: "darwin", version: "0.2.0", connected: true }] }),
        );
      }
      if (url.pathname === "/api/mac") return Promise.resolve(jsonRes({ online: true, locked: false, idle: 15 }));
      if (url.pathname === "/api/provisioning/runs") {
        return Promise.resolve(jsonRes({ runs: [makeRun({ stage: "ready", ipv4: "198.51.100.7" })] }));
      }
      if (url.pathname === "/api/provisioning/providers") return Promise.resolve(jsonRes(TEST_CATALOG));
      return Promise.resolve(jsonRes({}));
    };

    const { store } = renderLive(<HutsPage />, fetchImpl);
    await store.getState().connect({ primaryUrl: "http://127.0.0.1:18990", accessToken: "tok" });

    expect(await screen.findByTestId("huts-companion-health")).toBeInTheDocument();
    await waitFor(() => {
      expect(screen.getByTestId("huts-hands-status")).toHaveTextContent("Idle 15s");
    });
    expect(screen.getByTestId("huts-runner-health-laptop-1")).toHaveTextContent("Work Laptop");
    expect(screen.getByTestId("huts-provision-runs")).toHaveTextContent("os-cloud-1");

    fireEvent.click(screen.getByTestId("huts-move-server-btn"));
    expect(await screen.findByTestId("move-server-dialog")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Close dialog" }));

    fireEvent.click(screen.getByTestId("huts-provision-cloud-btn"));
    expect(await screen.findByTestId("cloud-provisioner-dialog")).toBeInTheDocument();
  });

  it("renders SettingsDevicesPane migration & cloud hosting card and opens both lazy dialogs", async () => {
    const fetchImpl: typeof fetch = (input) => {
      const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
      if (url.pathname === "/api/provisioning/providers") return Promise.resolve(jsonRes(TEST_CATALOG));
      if (url.pathname === "/api/provisioning/runs") return Promise.resolve(jsonRes({ runs: [] }));
      return Promise.resolve(jsonRes({ runners: [], machines: [] }));
    };
    const stopped = {
      available: true,
      running: false,
      url: "http://127.0.0.1:18990",
      port: 18990,
      binaryPath: null,
      dataDir: "/tmp/os",
      logPath: "/tmp/os.log",
      keep: { whenClosed: false, atLogin: false },
      error: null,
    };
    const { store } = renderLive(
      <SettingsDevicesPane
        onStartHut={() => Promise.resolve(stopped)}
        onStopHut={() => Promise.resolve(stopped)}
        onMintLocalPairCode={() => Promise.resolve("PAIR-1234")}
      />,
      fetchImpl,
    );
    await store.getState().connect({ primaryUrl: "http://127.0.0.1:18990", accessToken: "tok" });

    expect(screen.getByTestId("settings-migration-provisioning-card")).toBeInTheDocument();
    fireEvent.click(screen.getByTestId("settings-move-server-btn"));
    expect(await screen.findByTestId("move-server-dialog")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Close dialog" }));

    fireEvent.click(screen.getByTestId("settings-provision-cloud-btn"));
    expect(await screen.findByTestId("cloud-provisioner-dialog")).toBeInTheDocument();
  });

  it("renders live paired Chrome, Hands, machines, and extra runners in ConnectionsPage YourComputer", async () => {
    const fetchImpl: typeof fetch = (input) => {
      const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
      if (url.pathname === "/api/connections/events") return new Promise<Response>(() => undefined);
      if (url.pathname === "/api/spaces") return Promise.resolve(jsonRes({ spaces: [{ id: 1, name: "Personal", slug: "personal" }] }));
      if (url.pathname === "/api/connections") {
        return Promise.resolve(
          jsonRes({
            connections: [
              {
                id: "gmail:main",
                kind: "app",
                connector: "gmail",
                label: "Personal Gmail",
                spaces: [1],
                state: "connected",
                auth: "connected",
                groups: [],
                actionsThisWeek: 3,
              },
            ],
            kpis: { connected: 1, needsYou: 0, actionsThisWeek: 3, sentWithoutOk: 0 },
          }),
        );
      }
      if (url.pathname === "/api/connections/catalog") return Promise.resolve(jsonRes({ entries: [], categories: [] }));
      if (url.pathname === "/api/connections/suggestions") {
        return Promise.resolve(jsonRes({ recommendedConnectors: [], starterPrompts: [] }));
      }
      if (url.pathname === "/api/connections/requests") return Promise.resolve(jsonRes({ requests: [] }));
      if (url.pathname === "/api/chrome/discovered") return Promise.resolve(jsonRes({ profiles: [] }));
      if (url.pathname === "/api/connections/inbound") return Promise.resolve(jsonRes({ clients: [] }));
      if (url.pathname === "/api/mac") return Promise.resolve(jsonRes({ online: true, locked: true, idle: 90 }));
      if (url.pathname === "/api/machines") {
        return Promise.resolve(
          jsonRes({
            at: "2026-12-20T12:00:00Z",
            machines: [{ id: "srv-1", name: "Home Server", platform: "linux", state: "ok", status: "ok", cpu: { usage: 24 } }],
          }),
        );
      }
      if (url.pathname === "/api/runners") {
        return Promise.resolve(
          jsonRes({
            runners: [
              { name: "srv-1", place: "Home Server", connected: true },
              { name: "remote-box", place: "Build Box", platform: "linux", version: "0.3.1", connected: false },
            ],
          }),
        );
      }
      if (url.pathname === "/api/provisioning/providers") return Promise.resolve(jsonRes(TEST_CATALOG));
      if (url.pathname === "/api/provisioning/runs") return Promise.resolve(jsonRes({ runs: [] }));
      return Promise.resolve(jsonRes({}));
    };

    const { store } = renderLive(<ConnectionsPage />, fetchImpl, {
      chrome: [
        {
          id: 7,
          name: "Profile 1",
          label: "Work",
          email: "work@example.com",
          machine: "MacBook",
          os: "darwin",
          version: "1.0.0",
          browser: "chrome",
          outdated: false,
          connected: true,
          seen: "2026-12-20T12:00:00Z",
          created: "2026-12-01T12:00:00Z",
          grant: null,
          paused: null,
          control: "agent",
          handoff: null,
          task: null,
          tasks: [],
        },
      ],
    });
    await store.getState().connect({ primaryUrl: "http://127.0.0.1:18990", accessToken: "tok" });

    expect(await screen.findByTestId("live-chrome-profile-7")).toHaveTextContent("Chrome · Work");
    expect(await screen.findByTestId("live-hands-row")).toHaveTextContent("Locked");
    expect(await screen.findByTestId("live-machine-row-srv-1")).toHaveTextContent("CPU 24%");
    expect(await screen.findByTestId("live-runner-row-remote-box")).toHaveTextContent("Build Box");
    expect(screen.queryByTestId("live-runner-row-srv-1")).not.toBeInTheDocument();

    fireEvent.click(screen.getByTestId("connections-provision-cloud-btn"));
    expect(await screen.findByTestId("cloud-provisioner-dialog")).toBeInTheDocument();
  });
});
