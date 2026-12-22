import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { resetRoomSidebar, roomSidebarStore } from "@/features/chat/sidebar/roomSidebarStore.ts";
import { afterEach, describe, expect, it, vi } from "vitest";
import { OpenSecondApiClient } from "@/api/client.ts";
import type { Machine, MachinePoint, MachinesPage } from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { renderPhase4Route } from "@/features/phase4Routes.tsx";
import { ScheduledPage } from "@/features/scheduled/ScheduledPage.tsx";
import { EnvironmentDetailPage } from "@/features/working/EnvironmentDetailPage.tsx";
import { WorkingPage } from "@/features/working/WorkingPage.tsx";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { HutCard } from "./HutCard.tsx";
import { HutSparkline } from "./HutSparkline.tsx";
import { HutsPage } from "./HutsPage.tsx";

afterEach(() => {
  cleanup();
  resetRoomSidebar();
});

function renderWithWorkspace(node: React.ReactNode, options?: { demoMode?: string | null }) {
  const store = createWorkspaceStore({ demoMode: options?.demoMode === undefined ? "preview" : options.demoMode });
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

function assertCleanRenderedText(container: HTMLElement) {
  const text = container.textContent ?? "";
  expect(text).not.toMatch(/\bNaN\b|\bundefined\b|pressure null/i);
}

describe("Devices, Activity, Scheduled & Connection Diagnostics views", () => {
  it("renders Devices page with Home badge, role banner, cross-links, sparkline SVG, and Add device dialog", () => {
    const { container, store } = renderWithWorkspace(<HutsPage />);
    expect(screen.getByTestId("huts-page")).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "Devices" })).toBeInTheDocument();
    expect(screen.getByTestId("machines-role-banner")).toBeInTheDocument();
    expect(screen.getByTestId("machines-role-badge")).toHaveTextContent("Home");
    expect(container.querySelectorAll("[data-testid^='hut-card-']").length).toBeGreaterThan(0);
    expect(container.querySelectorAll("[data-testid^='device-home-badge-']").length).toBe(1);

    // Session cross-link inside HutCard
    fireEvent.click(screen.getByTestId("hut-session-r-demo01"));
    expect(roomSidebarStore.getState().open).toBe(true);
    const activeThread = Object.values(roomSidebarStore.getState().rooms).find((r) => r.activeThreadId)?.activeThreadId;
    expect(activeThread).toMatch(/^(task:204|session:r-demo01)$/);

    // Role banner link to Device settings
    fireEvent.click(screen.getByTestId("machines-devices-link"));
    expect(store.getState().route).toEqual({ kind: "settings", pane: "devices" });

    // Bottom link to Activity
    fireEvent.click(screen.getByText("Open Activity →"));
    expect(store.getState().route).toEqual({ kind: "jobs" });

    fireEvent.click(screen.getByText("Add device"));
    expect(screen.getAllByText(/PAIR-9241/i).length).toBeGreaterThan(0);
  });

  it("renders Activity page tabs (Running, Device runs, Services, Scheduled) and cross-links", () => {
    const { container, store } = renderWithWorkspace(<WorkingPage />);
    expect(screen.getByTestId("working-page")).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "Activity" })).toBeInTheDocument();
    expect(container.querySelectorAll("[data-testid^='job-row-']").length).toBeGreaterThan(0);
    const stopButtons = screen.getAllByRole("button", { name: /stop/i });
    expect(stopButtons.length).toBeGreaterThan(0);

    // Machine chip and task badge cross-links
    fireEvent.click(screen.getByTestId("job-machine-link-unit:vite-dev"));
    expect(store.getState().route).toEqual({ kind: "machines" });
    fireEvent.click(screen.getByTestId("job-task-link-unit:vite-dev"));
    expect(roomSidebarStore.getState().open).toBe(true);
    expect(roomSidebarStore.getState().rooms[store.getState().activeRoom]?.activeThreadId).toBe("task:204");

    // Device runs tab
    fireEvent.click(screen.getByRole("tab", { name: /Device runs/i }));
    expect(screen.getByTestId("activity-session-row-r-demo01")).toBeInTheDocument();

    // Services tab
    fireEvent.click(screen.getByRole("tab", { name: /Services/i }));
    expect(screen.getByTestId("job-row-service:hut")).toBeInTheDocument();

    // Scheduled tab embeds ScheduledPage
    fireEvent.click(screen.getByRole("tab", { name: /Scheduled/i }));
    expect(screen.getByTestId("scheduled-page")).toBeInTheDocument();
    expect(screen.getByText(/Quiet hours & routines:/i)).toBeInTheDocument();
  });

  it("routes opensecond://scheduled through renderPhase4Route into Activity Scheduled tab", async () => {
    const node = renderPhase4Route(
      { kind: "scheduled" },
      {
        isMac: false,
        onStartHut: () => Promise.reject(new Error("unused")),
        onStopHut: () => Promise.reject(new Error("unused")),
        onMintLocalPairCode: () => Promise.reject(new Error("unused")),
        onOpenExternal: vi.fn(),
        onSyncServerTheme: vi.fn(),
      },
    );
    renderWithWorkspace(<>{node}</>);
    expect(await screen.findByTestId("working-page")).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: /Scheduled/i })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByTestId("scheduled-page")).toBeInTheDocument();
  });

  it("reframes EnvironmentDetailPage as Connection Diagnostics while keeping environment-detail-page testid", () => {
    const { store } = renderWithWorkspace(<EnvironmentDetailPage environmentId="gmail" />);
    expect(screen.getByTestId("environment-detail-page")).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "Connection Diagnostics" })).toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "Environments" })).not.toBeInTheDocument();
    fireEvent.click(screen.getByTestId("diagnostics-back-connections"));
    expect(store.getState().route).toEqual({ kind: "settings", pane: "connections" });
  });

  it("renders ScheduledPage watches, routines, quiet-hours notice, and notification prefs shortcut", () => {
    const { store } = renderWithWorkspace(<ScheduledPage />);
    expect(screen.getByTestId("scheduled-page")).toBeInTheDocument();
    expect(screen.getByText(/Quiet hours & routines:/i)).toBeInTheDocument();
    fireEvent.click(screen.getByText("Notification prefs"));
    expect(store.getState().route).toEqual({ kind: "settings", pane: "privacy" });
  });

  it("renders Rust GET /api/machines payloads without load5/load15, omitted gpu.procs, and omitted history", () => {
    const rustMachine: Machine = JSON.parse(
      JSON.stringify({
        id: "runner",
        name: "Example machine",
        host: "example-host",
        platform: "linux",
        state: "ok",
        status: "ok",
        seen: "2026-11-24T21:57:40.000Z",
        age: 13,
        placeable: true,
        skipWhy: null,
        warnings: [],
        cpu: { cores: 8, load1: 1.2, usage: 0.12 },
        memory: {
          total: 17179869184,
          available: 8589934592,
          used: 8589934592,
          swapTotal: 0,
          swapUsed: 0,
          pressure: null,
        },
        gpus: [
          { index: 0 },
          {
            index: 1,
            name: "NVIDIA GeForce RTX 4070",
            util: 0.25,
            memUsed: 1073741824,
            memTotal: 8589934592,
            procs: [
              { pid: 42, mem: 0 },
              { pid: 41, name: "llama-server", mem: 1073741824, unit: "example.service" },
            ],
          },
        ],
        disks: [{ path: "/data", total: 500000000000, free: 10737418240 }],
        battery: null,
        runner: {
          sessions: 2,
          queued: 0,
          open: 2,
          claude: 2,
          claudeRss: 2147483648,
          rss: 100000000,
          cap: { name: "example.slice", used: 4294967296, high: 8589934592, max: 12884901888, by: "MemoryMax" },
        },
        sessions: [
          { id: "s-1", title: "Active run", status: "running", running: true, accountName: "Work", used5h: 34.4 },
          { id: "s-2", title: null, status: null, running: false },
        ],
      }),
    ) as Machine;

    const { container } = renderWithWorkspace(<HutCard machine={rustMachine} accounts={[]} defaultDetailsOpen />);
    expect(screen.getByTestId("hut-card-runner")).toBeInTheDocument();
    expect(screen.getByText("Load 1.2")).toBeInTheDocument();
    expect(screen.getByText("GPU 0")).toBeInTheDocument();
    expect(screen.getByText("RTX 4070")).toBeInTheDocument();
    expect(screen.getByText("pid 42")).toBeInTheDocument();
    expect(screen.getByText("llama-server (pid 41) · example.service")).toBeInTheDocument();
    expect(screen.getByText("34% 5h")).toBeInTheDocument();
    expect(screen.getByText("s-2")).toBeInTheDocument();
    expect(screen.queryByText(/pressure null/i)).not.toBeInTheDocument();
    assertCleanRenderedText(container);
  });

  it("renders sparse, unknown, and offline machines cleanly without NaN, undefined, or false warnings", () => {
    const unknownMachine: Machine = {
      id: "runner-unknown",
      name: "New runner",
      state: "unknown",
      status: "never reported",
    };

    const offlineMachine: Machine = {
      id: "runner-offline",
      name: "Laptop",
      platform: "darwin",
      state: "offline",
      status: "no sample",
      seen: null,
      age: null,
      battery: { percent: null, plugged: false, state: null },
      disks: [{ path: "/data" }],
      runner: { cap: { max: 4294967296 } },
    };

    const unplaceableMachine: Machine = {
      id: "runner-low",
      name: "Busy box",
      state: "warn",
      status: "low memory",
      placeable: false,
      skipWhy: "low memory",
    };

    const { container } = renderWithWorkspace(
      <div>
        <HutCard machine={unknownMachine} accounts={[]} defaultDetailsOpen />
        <HutCard machine={offlineMachine} accounts={[]} defaultDetailsOpen />
        <HutCard machine={unplaceableMachine} accounts={[]} />
      </div>,
    );

    expect(screen.getByText("Not reported yet")).toBeInTheDocument();
    expect(screen.queryByText(/Not taking new sessions: unreachable/i)).not.toBeInTheDocument();
    expect(screen.getByText("No additional telemetry reported yet.")).toBeInTheDocument();
    expect(screen.getByText("Asleep")).toBeInTheDocument();
    expect(screen.getByText("Cap 4.0 GB")).toBeInTheDocument();
    expect(screen.getByText("Not taking new sessions: low memory")).toBeInTheDocument();
    assertCleanRenderedText(container);
  });

  it("renders HutSparkline safely when points omit timestamps or metrics", () => {
    const sparseHistory: MachinePoint[] = [
      { at: undefined, cpu: 0.5 },
      { at: "not-a-date", memAvail: 100 },
      { at: "2026-12-01T00:00:00Z", cpu: 0.4 },
      { at: "2026-12-01T01:00:00Z", memAvail: 4 * 1024 * 1024 * 1024 },
    ];

    const { container } = render(<HutSparkline history={sparseHistory} memTotalBytes={null} cpuCores={null} />);
    const svg = container.querySelector("svg");
    expect(svg).not.toBeNull();
    for (const polyline of container.querySelectorAll("polyline")) {
      expect(polyline.getAttribute("points")).not.toContain("NaN");
    }
    assertCleanRenderedText(container);
  });

  it("loads and renders live Rust GET /api/machines JSON via HutsPage without crashing", async () => {
    const rawRustPayload = JSON.stringify({
      at: "2026-11-24T21:57:53.410Z",
      thresholds: {
        minAvailableGb: 4,
        minFreeDiskGb: 15,
        maxLoadPerCore: 1.5,
        alertDiskGb: 10,
        warnDiskPct: 95,
        minCapRoomGb: 2,
        staleSeconds: 60,
        offlineSeconds: 120,
      },
      machines: [
        {
          id: "runner",
          name: "Live Workstation",
          host: "workstation.local",
          platform: "linux",
          state: "ok",
          status: "ok",
          seen: "2026-11-24T21:57:40.000Z",
          age: 13,
          placeable: true,
          warnings: [],
          cpu: { cores: 8, load1: 1.4, usage: 0.18 },
          memory: { total: 17179869184, available: 8589934592, used: 8589934592, pressure: null },
          gpus: [{ index: 0, name: "NVIDIA RTX 4090", memUsed: 1073741824, memTotal: 25769803776 }],
          disks: [{ path: "/", total: 500000000000, free: 200000000000 }],
          sessions: [{ id: "r-live-1", title: "Live turn", status: "running", running: true, used5h: 15 }],
        },
        {
          id: "runner-2",
          name: "Sparse Laptop",
          state: "unknown",
          status: "never reported",
          history: [],
        },
      ],
    } satisfies MachinesPage);

    const client = new OpenSecondApiClient({
      baseUrl: "http://127.0.0.1:18990",
      fetchImpl: () =>
        Promise.resolve(
          new Response(rawRustPayload, {
            status: 200,
            headers: { "Content-Type": "application/json" },
          }),
        ),
    });

    const store = createWorkspaceStore({ demoMode: null });
    store.setState({ connectionMode: "live", getClient: () => client });

    const { container } = render(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <HutsPage />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );

    expect(await screen.findByTestId("hut-card-runner")).toBeInTheDocument();
    expect(screen.getByTestId("hut-card-runner-2")).toBeInTheDocument();
    expect(screen.getByText("Load 1.4")).toBeInTheDocument();
    expect(screen.getByText("15% 5h")).toBeInTheDocument();
    assertCleanRenderedText(container);
  });
});
