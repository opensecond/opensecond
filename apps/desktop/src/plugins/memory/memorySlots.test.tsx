import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { OpenSecondApiClient } from "@/api/client.ts";
import type { MemoryConfigView, MemoryProfileResponse, MemorySummaryResponse, PluginDescriptor, PluginLiveEvent } from "@/api/types.ts";
import { PluginSlot } from "@/plugins/PluginSlot.tsx";
import { bindDesktopKernelLifecycle, desktopKernel, resetDesktopKernelForTests } from "@/plugins/kernel.ts";
import { clearPluginSlotRegistry } from "@/plugins/registry.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { resetMemorySummaryCache } from "./memorySummaryCache.ts";

function makeMemoryDescriptor(enabled = true): PluginDescriptor {
  return {
    id: "memory",
    name: "Memory & Retrieval",
    version: "0.1.0",
    description: "Long-term memory synthesis, curated turn cues, recall orchestration, and turn learning observations",
    enabled,
    defaultEnabled: true,
    capabilities: [
      "read_tasks",
      "read_rooms",
      "read_turns",
      "read_memory",
      "read_signals",
      "inject_turn_context",
      "register_tools",
      "register_routes",
      "emit_events",
      "plugin_storage",
    ],
    hooks: ["before_turn_context", "after_turn", "on_task_event", "on_signal_event"],
    migrations: [{ version: 1, name: "memory_tables" }],
    uiSlots: [
      { slot: "settings.panel", slotId: "memory-settings", title: "Memory & Retrieval", priority: 70 },
      { slot: "sidebar.section", slotId: "memory-sidebar", title: "Memory Cues", priority: 55 },
    ],
    routePrefix: "/api/plugins/memory",
    settingsSchema: null,
    health: {
      status: enabled ? "healthy" : "disabled",
      message: "Memory ready (context_frames=3, turns=4, searches=1)",
      consecutiveFailures: 0,
      totalFailures: 0,
    },
  };
}

function makeSummary(overrides?: Partial<MemorySummaryResponse>): MemorySummaryResponse {
  return {
    pluginId: "memory",
    config: {
      turnContextEnabled: true,
      afterTurnLearningEnabled: true,
      signalObservationEnabled: true,
      autoMatchFacts: true,
      autoMatchEpisodes: true,
      contextTokenBudget: 640,
    },
    facts: {
      total: 8,
      confirmed: 6,
      pending: 2,
      pinned: 1,
      hidden: 0,
      sensitive: 0,
      tombstones: 1,
    },
    learning: {
      lessons: 3,
      activeTrials: 1,
      recentCorrections: 2,
      untriagedCandidates: 1,
    },
    recall: {
      indexedDocs: 42,
      embeddedDocs: 42,
      hasEmbedder: true,
      embedModel: "test-embed-384",
    },
    profile: {
      day: "2026-12-06",
      estimatedTokens: 64,
      eligibleFacts: 6,
      markdown: "People:\n- Dr. Rami [people/dr-rami]",
    },
    cuesCount: 1,
    observationsCount: 4,
    contextFramesServed: 3,
    turnsObserved: 4,
    taskEventsObserved: 2,
    signalEventsObserved: 1,
    searchesObserved: 1,
    episodesPushed: 0,
    activeCues: [
      {
        cueId: "cue-dentist",
        title: "Dentist hours",
        content: "Clinic closes at 17:00",
        factId: "people/dr-rami",
        roomId: 9,
        priority: 90,
        includeInContext: true,
        source: "manual",
        createdAt: 1700000000,
        updatedAt: 1700000000,
      },
    ],
    recentObservations: [],
    ...overrides,
  };
}

const unbinders: (() => void)[] = [];

function createConnectedStore(mockClient: Partial<OpenSecondApiClient>) {
  const store = createWorkspaceStore({ demoMode: null });
  store.setState({
    connectionMode: "live",
    plugins: [makeMemoryDescriptor(true)],
    pluginsLoaded: true,
    getClient: () => mockClient as unknown as OpenSecondApiClient,
  });
  unbinders.push(bindDesktopKernelLifecycle(store, { emitBoot: false }));
  return store;
}

let errorSpy: ReturnType<typeof vi.spyOn> | null = null;

beforeEach(() => {
  clearPluginSlotRegistry();
  resetMemorySummaryCache();
  resetDesktopKernelForTests();
  errorSpy = vi.spyOn(console, "error").mockImplementation(() => {});
});

afterEach(() => {
  cleanup();
  for (const unbind of unbinders.splice(0)) {
    unbind();
  }
  clearPluginSlotRegistry();
  resetMemorySummaryCache();
  resetDesktopKernelForTests();
  errorSpy?.mockRestore();
  errorSpy = null;
});

describe("Memory Desktop plugin UI slots", () => {
  it("renders settings.panel KPIs, toggles switches, previews profile, and refreshes on SSE plugin_event", async () => {
    const initial = makeSummary();
    const updatedConfig: MemoryConfigView = {
      ...initial.config,
      autoMatchFacts: false,
    };
    const refreshed = makeSummary({
      config: updatedConfig,
      cuesCount: 2,
      contextFramesServed: 5,
    });
    const previewResponse: MemoryProfileResponse = {
      day: "2026-12-06",
      estimatedTokens: 48,
      eligibleFacts: 6,
      profileMarkdown: "People:\n- Dr. Rami: Dentist [people/dr-rami]",
      projectSlice: "",
      promptSection: "About the user...",
      snapshotId: null,
    };

    const getMemorySummary = vi.fn().mockResolvedValueOnce(initial).mockResolvedValue(refreshed);
    const updateMemoryConfig = vi.fn().mockResolvedValue(updatedConfig);
    const getMemoryProfile = vi.fn().mockResolvedValue(previewResponse);

    const store = createConnectedStore({
      getMemorySummary,
      updateMemoryConfig,
      getMemoryProfile,
    });

    render(
      <WorkspaceStoreProvider value={store}>
        <PluginSlot slot="settings.panel" context={{ pane: "connections" }} />
      </WorkspaceStoreProvider>,
    );

    expect(await screen.findByTestId("memory-settings-panel")).toBeInTheDocument();
    await waitFor(() => {
      expect(screen.getByText("6 / 8")).toBeInTheDocument();
    });
    expect(screen.getByText("3 + 1")).toBeInTheDocument();
    expect(screen.getByText("42")).toBeInTheDocument();
    expect(screen.getByText("1 (3 served)")).toBeInTheDocument();

    const autoMatchSwitch = screen.getByRole("switch", { name: "Auto-match confirmed facts" });
    expect(autoMatchSwitch).toHaveAttribute("aria-checked", "true");
    fireEvent.click(autoMatchSwitch);

    await waitFor(() => {
      expect(updateMemoryConfig).toHaveBeenCalledWith({ autoMatchFacts: false });
    });

    fireEvent.click(screen.getByRole("button", { name: "Preview profile" }));
    await waitFor(() => {
      expect(getMemoryProfile).toHaveBeenCalledWith({ persistSnapshot: false });
    });
    expect(await screen.findByTestId("memory-profile-preview")).toBeInTheDocument();
    expect(screen.getByText(/Owner Profile \(2026-12-06\)/)).toBeInTheDocument();

    const sseEvent: PluginLiveEvent = {
      pluginId: "memory",
      topic: "cue_upserted",
      payload: { cueId: "cue-2" },
      emittedAt: "2026-12-06T10:35:00Z",
    };
    store.setState({ pluginEvents: [sseEvent] });

    await waitFor(() => {
      expect(screen.getByText("2 (5 served)")).toBeInTheDocument();
    });
  });

  it("renders sidebar.section cues and navigates to the linked room on click", async () => {
    const getMemorySummary = vi.fn().mockResolvedValue(makeSummary());
    const store = createConnectedStore({ getMemorySummary });
    const navSpy = vi.spyOn(store.getState(), "navigate");

    render(
      <WorkspaceStoreProvider value={store}>
        <PluginSlot slot="sidebar.section" context={{ route: { kind: "room", roomId: 1 } }} />
      </WorkspaceStoreProvider>,
    );

    expect(await screen.findByTestId("memory-sidebar-section")).toBeInTheDocument();
    const cueRow = await screen.findByTestId("memory-sidebar-cue-cue-dentist");
    fireEvent.click(cueRow);
    expect(navSpy).toHaveBeenCalledWith({ kind: "room", roomId: 9 });
  });

  it("isolates a failing memory slot inside PluginErrorBoundary", async () => {
    clearPluginSlotRegistry();
    desktopKernel.registerSlot("memory", "memory-settings", () =>
      Promise.resolve({
        default: () => {
          throw new Error("boom in memory panel");
        },
      }),
    );

    const store = createConnectedStore({});

    render(
      <WorkspaceStoreProvider value={store}>
        <PluginSlot slot="settings.panel" context={{ pane: "connections" }} />
      </WorkspaceStoreProvider>,
    );

    expect(await screen.findByTestId("plugin-slot-error-memory-memory-settings")).toBeInTheDocument();
    expect(screen.getByText(/Memory & Retrieval failed to render/i)).toBeInTheDocument();
    expect(screen.getByText(/boom in memory panel/i)).toBeInTheDocument();
  });

  it("renders action-oriented empty state in Memory sidebar section and navigates on click", async () => {
    const getMemorySummary = vi.fn().mockResolvedValue(makeSummary({ activeCues: [], cuesCount: 0 }));
    const store = createConnectedStore({ getMemorySummary });

    render(
      <WorkspaceStoreProvider value={store}>
        <PluginSlot slot="sidebar.section" context={{ route: { kind: "room", roomId: 1 } }} />
      </WorkspaceStoreProvider>,
    );

    await screen.findByTestId("memory-sidebar-section");
    fireEvent.click(screen.getByRole("button", { name: /Memory Cues/i }));
    const cta = await screen.findByTestId("memory-sidebar-empty-action");
    fireEvent.click(cta);
    expect(store.getState().route).toEqual({ kind: "settings", pane: "connections", pluginId: "memory" });
  });
});
