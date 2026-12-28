import { resetRoomSidebar, roomSidebarStore } from "@/features/chat/sidebar/roomSidebarStore.ts";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { OpenSecondApiClient } from "@/api/client.ts";
import type {
  BriefingsConfigView,
  BriefingsDigestResponse,
  BriefingsSummaryResponse,
  PluginDescriptor,
  PluginLiveEvent,
} from "@/api/types.ts";
import { PluginSlot } from "@/plugins/PluginSlot.tsx";
import { bindDesktopKernelLifecycle, desktopKernel, resetDesktopKernelForTests } from "@/plugins/kernel.ts";
import { clearPluginSlotRegistry } from "@/plugins/registry.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { resetBriefingsSummaryCache } from "./briefingsSummaryCache.ts";

function makeBriefingsDescriptor(enabled = true): PluginDescriptor {
  return {
    id: "briefings",
    name: "Briefings & Digests",
    version: "0.1.0",
    description: "Pre-meeting preparation tasks, nightly memory review orchestration, and report-mode digests",
    enabled,
    defaultEnabled: true,
    capabilities: [
      "read_tasks",
      "read_rooms",
      "read_turns",
      "read_calendar",
      "read_memory",
      "read_signals",
      "inject_turn_context",
      "register_tools",
      "register_routes",
      "emit_events",
      "plugin_storage",
    ],
    hooks: ["before_turn_context", "on_task_event", "on_signal_event"],
    migrations: [{ version: 1, name: "briefings_tables" }],
    uiSlots: [
      { slot: "settings.panel", slotId: "briefings-settings", title: "Briefings & Digests", priority: 65 },
      { slot: "sidebar.section", slotId: "briefings-sidebar", title: "Briefings", priority: 60 },
    ],
    routePrefix: "/api/plugins/briefings",
    settingsSchema: null,
    health: {
      status: enabled ? "healthy" : "disabled",
      message: "Briefings ready (context_frames=1, tasks=2, signals=1)",
      consecutiveFailures: 0,
      totalFailures: 0,
    },
  };
}

function makeSummary(overrides?: Partial<BriefingsSummaryResponse>): BriefingsSummaryResponse {
  return {
    initialized: true,
    config: {
      meetingPrepEnabled: true,
      nightlyReviewEnabled: true,
      reportDigestEnabled: true,
      contextTokenBudget: 420,
      lastNightlyRunDay: "2026-12-06",
    },
    activePrepsCount: 1,
    totalPrepsCount: 2,
    upcomingMeetingsCount: 1,
    pendingTrialsCount: 2,
    untriagedCandidatesCount: 1,
    pendingFactsCount: 1,
    recentRunsCount: 3,
    signalsCount: 1,
    contextFramesServed: 1,
    taskEventsObserved: 2,
    signalEventsObserved: 1,
    reportDigest: {
      totalNoted: 4,
      totalSuppressed: 2,
      uniquePeers: 2,
      recent: [{ address: "127.0.0.1", path: "/api/state", notedAt: 1700000000 }],
    },
    activePreps: [
      {
        dedupKey: "Design Review@2026-12-06T11:00:00Z",
        meetingTitle: "Design Review",
        meetingStart: "2026-12-06T11:00:00Z",
        localTime: "11:00",
        location: "Room 2",
        peopleCount: 3,
        taskId: 77,
        status: "active",
        briefText: "Prepare review points.",
        createdAt: 1700000000,
        updatedAt: 1700000000,
      },
    ],
    recentRuns: [],
    recentSignals: [],
    ...overrides,
  };
}

const unbinders: (() => void)[] = [];

function createConnectedStore(mockClient: Partial<OpenSecondApiClient>) {
  const store = createWorkspaceStore({ demoMode: null });
  store.setState({
    connectionMode: "live",
    plugins: [makeBriefingsDescriptor(true)],
    pluginsLoaded: true,
    getClient: () => mockClient as unknown as OpenSecondApiClient,
  });
  unbinders.push(bindDesktopKernelLifecycle(store, { emitBoot: false }));
  return store;
}

let errorSpy: ReturnType<typeof vi.spyOn> | null = null;

beforeEach(() => {
  clearPluginSlotRegistry();
  resetBriefingsSummaryCache();
  resetDesktopKernelForTests();
  errorSpy = vi.spyOn(console, "error").mockImplementation(() => {});
});

afterEach(() => {
  cleanup();
  for (const unbind of unbinders.splice(0)) {
    unbind();
  }
  clearPluginSlotRegistry();
  resetBriefingsSummaryCache();
  resetDesktopKernelForTests();
  errorSpy?.mockRestore();
  errorSpy = null;
});

describe("Briefings Desktop plugin UI slots", () => {
  it("renders settings.panel metrics, toggles plugin config switches, generates digests, and refreshes on SSE plugin_event", async () => {
    const initial = makeSummary();
    const updatedConfig: BriefingsConfigView = {
      ...initial.config,
      meetingPrepEnabled: false,
    };
    const refreshed = makeSummary({
      config: updatedConfig,
      activePrepsCount: 2,
      totalPrepsCount: 3,
    });
    const generatedDigest: BriefingsDigestResponse = {
      runId: "morning_brief-1",
      kind: "morning_brief",
      title: "Morning Brief (2026-12-06)",
      markdown: "# Morning Brief (2026-12-06)\n\n- **11:00** — Design Review\n",
      persisted: true,
      includeInContext: false,
      generatedAt: 1700000100,
    };

    const getBriefingsSummary = vi.fn().mockResolvedValueOnce(initial).mockResolvedValue(refreshed);
    const updateBriefingsConfig = vi.fn().mockResolvedValue(updatedConfig);
    const generateBriefingsDigest = vi.fn().mockResolvedValue(generatedDigest);

    const store = createConnectedStore({
      getBriefingsSummary,
      updateBriefingsConfig,
      generateBriefingsDigest,
    });

    render(
      <WorkspaceStoreProvider value={store}>
        <PluginSlot slot="settings.panel" context={{ pane: "connections" }} />
      </WorkspaceStoreProvider>,
    );

    const panel = await screen.findByTestId("briefings-settings-panel");
    expect(panel).toBeInTheDocument();
    await waitFor(() => {
      expect(screen.getByText("1 / 2")).toBeInTheDocument();
    });
    expect(screen.getByText("Last nightly: 2026-12-06")).toBeInTheDocument();

    const prepSwitch = screen.getByRole("switch", { name: "Automatic meeting prep" });
    expect(prepSwitch).toHaveAttribute("aria-checked", "true");
    fireEvent.click(prepSwitch);

    await waitFor(() => {
      expect(updateBriefingsConfig).toHaveBeenCalledWith({ meetingPrepEnabled: false });
    });

    fireEvent.click(screen.getByRole("button", { name: "Generate digest" }));
    await waitFor(() => {
      expect(generateBriefingsDigest).toHaveBeenCalledWith({ kind: "morning_brief", persist: true });
    });
    expect(await screen.findByTestId("briefings-digest-preview")).toBeInTheDocument();
    expect(screen.getByText("Morning Brief (2026-12-06)")).toBeInTheDocument();

    const sseEvent: PluginLiveEvent = {
      pluginId: "briefings",
      topic: "prep_created",
      payload: { dedupKey: "Sync@2026-12-06T12:00:00Z" },
      emittedAt: "2026-12-06T10:30:00Z",
    };
    store.setState({ pluginEvents: [sseEvent] });

    await waitFor(() => {
      expect(screen.getByText("2 / 3")).toBeInTheDocument();
    });
  });

  it("renders sidebar.section active preps and navigates to the linked task on click", async () => {
    const getBriefingsSummary = vi.fn().mockResolvedValue(makeSummary());
    const store = createConnectedStore({ getBriefingsSummary });
    const navSpy = vi.spyOn(store.getState(), "navigate");

    render(
      <WorkspaceStoreProvider value={store}>
        <PluginSlot slot="sidebar.section" context={{ route: { kind: "room", roomId: 1 } }} />
      </WorkspaceStoreProvider>,
    );

    const section = await screen.findByTestId("briefings-sidebar-section");
    expect(section).toBeInTheDocument();
    const prepRow = await screen.findByTestId("briefings-sidebar-prep-Design Review@2026-12-06T11:00:00Z");
    fireEvent.click(prepRow);
    expect(roomSidebarStore.getState().open).toBe(true);
    expect(roomSidebarStore.getState().rooms[store.getState().activeRoom]?.activeThreadId).toBe("task:77");
    expect(navSpy).not.toHaveBeenCalledWith({ kind: "task", taskId: 77 });
    resetRoomSidebar();
  });

  it("isolates a failing briefings slot inside PluginErrorBoundary", async () => {
    clearPluginSlotRegistry();
    desktopKernel.registerSlot("briefings", "briefings-settings", () =>
      Promise.resolve({
        default: () => {
          throw new Error("boom in briefings panel");
        },
      }),
    );

    const store = createConnectedStore({});

    render(
      <WorkspaceStoreProvider value={store}>
        <PluginSlot slot="settings.panel" context={{ pane: "connections" }} />
      </WorkspaceStoreProvider>,
    );

    expect(await screen.findByTestId("plugin-slot-error-briefings-briefings-settings")).toBeInTheDocument();
    expect(screen.getByText(/Briefings & Digests failed to render/i)).toBeInTheDocument();
    expect(screen.getByText(/boom in briefings panel/i)).toBeInTheDocument();
  });

  it("renders action-oriented empty state in Briefings sidebar section and navigates on click", async () => {
    const getBriefingsSummary = vi.fn().mockResolvedValue(makeSummary({ activePreps: [], activePrepsCount: 0 }));
    const store = createConnectedStore({ getBriefingsSummary });

    render(
      <WorkspaceStoreProvider value={store}>
        <PluginSlot slot="sidebar.section" context={{ route: { kind: "room", roomId: 1 } }} />
      </WorkspaceStoreProvider>,
    );

    await screen.findByTestId("briefings-sidebar-section");
    fireEvent.click(screen.getByRole("button", { name: /Briefings/i }));
    const cta = await screen.findByTestId("briefings-sidebar-empty-action");
    fireEvent.click(cta);
    expect(store.getState().route).toEqual({ kind: "settings", pane: "connections", pluginId: "briefings" });
  });
});
