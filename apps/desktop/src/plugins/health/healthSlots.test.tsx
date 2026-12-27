import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { OpenSecondApiClient } from "@/api/client.ts";
import type { HealthConfigView, HealthPluginSummaryResponse, PluginDescriptor, PluginLiveEvent } from "@/api/types.ts";
import { PluginSlot } from "@/plugins/PluginSlot.tsx";
import { bindDesktopKernelLifecycle, resetDesktopKernelForTests } from "@/plugins/kernel.ts";
import { clearPluginSlotRegistry, registerBuiltInPluginSlots } from "@/plugins/registry.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { resetHealthSummaryCache } from "./healthSummaryCache.ts";

function makeHealthDescriptor(enabled = true): PluginDescriptor {
  return {
    id: "health",
    name: "Personal Health & Screen Time",
    version: "0.1.0",
    description: "Apple Health daily summaries, Mac Screen Time ingestion, walk task auto-closure, and health turn context",
    enabled,
    defaultEnabled: true,
    capabilities: [
      "read_health",
      "read_tasks",
      "inject_turn_context",
      "register_tools",
      "register_routes",
      "emit_events",
      "plugin_storage",
    ],
    hooks: ["before_turn_context", "on_task_event"],
    migrations: [{ version: 1, name: "health_tables" }],
    uiSlots: [
      { slot: "settings.panel", slotId: "health-settings", title: "Personal Health & Screen Time", priority: 55 },
      { slot: "sidebar.section", slotId: "health-sidebar", title: "Health", priority: 40 },
    ],
    routePrefix: "/api/plugins/health",
    settingsSchema: null,
    health: {
      status: enabled ? "healthy" : "disabled",
      message: "Health ready (syncs=2, walks_closed=1)",
      consecutiveFailures: 0,
      totalFailures: 0,
    },
  };
}

function makeSummary(overrides?: Partial<HealthPluginSummaryResponse>): HealthPluginSummaryResponse {
  return {
    pluginId: "health",
    config: {
      turnContextEnabled: true,
      autoCloseWalkTasks: true,
      stepsTarget: 8000,
      minWalkMinutes: 20,
    },
    today: {
      date: "2026-12-06",
      steps: 6420,
      exerciseMin: 28,
      moveMin: 24,
      stepsTarget: 8000,
      openWalkTasks: 1,
    },
    sync: {
      healthAt: "2026-12-06T12:00:00Z",
      screentimeAt: null,
      timeZone: "UTC",
      notSentWhy: null,
      notSentAt: null,
      loggedWalkDays: 1,
    },
    counts: {
      syncEventsCount: 2,
      walkClosuresCount: 1,
      contextFramesServed: 3,
      taskEventsObserved: 4,
    },
    recentSyncEvents: [],
    recentWalkClosures: [],
    ...overrides,
  };
}

const unbinders: (() => void)[] = [];

function createConnectedStore(mockClient: Partial<OpenSecondApiClient>, enabled = true) {
  const store = createWorkspaceStore({ demoMode: null });
  store.setState({
    connectionMode: "live",
    plugins: [makeHealthDescriptor(enabled)],
    pluginsLoaded: true,
    getClient: () => mockClient as unknown as OpenSecondApiClient,
  });
  unbinders.push(bindDesktopKernelLifecycle(store, { emitBoot: false }));
  return store;
}

let errorSpy: ReturnType<typeof vi.spyOn> | null = null;

beforeEach(() => {
  clearPluginSlotRegistry();
  registerBuiltInPluginSlots();
  resetHealthSummaryCache();
  resetDesktopKernelForTests();
  errorSpy = vi.spyOn(console, "error").mockImplementation(() => {});
});

afterEach(() => {
  cleanup();
  for (const unbind of unbinders.splice(0)) {
    unbind();
  }
  clearPluginSlotRegistry();
  resetHealthSummaryCache();
  resetDesktopKernelForTests();
  errorSpy?.mockRestore();
  errorSpy = null;
});

describe("Health Desktop plugin UI slots", () => {
  it("renders settings.panel KPIs, toggles switches, and refreshes on SSE plugin_event", async () => {
    const initial = makeSummary();
    const updatedConfig: HealthConfigView = { ...initial.config, autoCloseWalkTasks: false };
    const refreshed = makeSummary({
      config: updatedConfig,
      today: { ...initial.today, steps: 9120 },
    });

    const getHealthPluginSummary = vi.fn().mockResolvedValueOnce(initial).mockResolvedValueOnce(refreshed).mockResolvedValueOnce(refreshed);
    const updateHealthPluginConfig = vi.fn().mockResolvedValueOnce(updatedConfig);

    const store = createConnectedStore({ getHealthPluginSummary, updateHealthPluginConfig });

    render(
      <WorkspaceStoreProvider value={store}>
        <PluginSlot slot="settings.panel" context={{ pane: "connections" }} />
      </WorkspaceStoreProvider>,
    );

    const panel = await screen.findByTestId("health-settings-panel");
    expect(panel).toHaveTextContent("6420 / 8000");
    expect(panel).toHaveTextContent("28 min");

    const autoCloseSwitch = screen.getByRole("switch", { name: "Auto-close walk tasks" });
    expect(autoCloseSwitch).toHaveAttribute("aria-checked", "true");
    fireEvent.click(autoCloseSwitch);

    await waitFor(() => {
      expect(updateHealthPluginConfig).toHaveBeenCalledWith({ autoCloseWalkTasks: false });
      expect(screen.getByRole("switch", { name: "Auto-close walk tasks" })).toHaveAttribute("aria-checked", "false");
    });

    const sseEvt: PluginLiveEvent = {
      pluginId: "health",
      topic: "health_synced",
      payload: { daysSaved: 1 },
      emittedAt: "2026-12-06T12:15:00.000Z",
    };
    store.getState().applyPluginEvent(sseEvt);

    await waitFor(() => {
      expect(panel).toHaveTextContent("9120 / 8000");
    });
  });

  it("renders sidebar.section with today's steps and unmounts cleanly when disabled", async () => {
    const getHealthPluginSummary = vi.fn().mockResolvedValue(makeSummary());
    const store = createConnectedStore({ getHealthPluginSummary }, true);

    render(
      <WorkspaceStoreProvider value={store}>
        <PluginSlot slot="sidebar.section" />
      </WorkspaceStoreProvider>,
    );

    const row = await screen.findByTestId("health-sidebar-today");
    expect(row).toHaveTextContent("6420 / 8000 steps");
    fireEvent.click(row);
    expect(store.getState().route).toEqual({ kind: "settings", pane: "connections", pluginId: "health" });

    store.setState({ plugins: [makeHealthDescriptor(false)] });
    await waitFor(() => {
      expect(screen.queryByTestId("health-sidebar-section")).not.toBeInTheDocument();
    });
  });

  it("renders action-oriented empty state in Health sidebar section when no steps or walks exist", async () => {
    const base = makeSummary();
    const getHealthPluginSummary = vi.fn().mockResolvedValue({
      ...base,
      today: { ...base.today, steps: null, openWalkTasks: 0 },
    });
    const store = createConnectedStore({ getHealthPluginSummary }, true);

    render(
      <WorkspaceStoreProvider value={store}>
        <PluginSlot slot="sidebar.section" />
      </WorkspaceStoreProvider>,
    );

    await screen.findByTestId("health-sidebar-section");
    fireEvent.click(screen.getByRole("button", { name: /Health/i }));
    const cta = await screen.findByTestId("health-sidebar-empty-action");
    fireEvent.click(cta);
    expect(store.getState().route).toEqual({ kind: "settings", pane: "connections", pluginId: "health" });
  });
});
