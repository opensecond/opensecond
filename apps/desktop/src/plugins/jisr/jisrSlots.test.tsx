import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { OpenSecondApiClient } from "@/api/client.ts";
import type { JisrConfigView, JisrStatusResponse, PluginDescriptor } from "@/api/types.ts";
import { PluginSlot } from "@/plugins/PluginSlot.tsx";
import { bindDesktopKernelLifecycle, resetDesktopKernelForTests } from "@/plugins/kernel.ts";
import { clearPluginSlotRegistry } from "@/plugins/registry.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { resetJisrSummaryCache } from "./JisrSettingsPanel.tsx";

function makeJisrDescriptor(enabled = true): PluginDescriptor {
  return {
    id: "jisr",
    name: "Jisr Bridges",
    version: "0.1.0",
    description: "Strictly inbound-only external connector bridge",
    enabled,
    defaultEnabled: true,
    capabilities: ["inject_turn_context", "register_tools", "register_routes", "emit_events", "plugin_storage"],
    hooks: ["before_turn_context"],
    migrations: [{ version: 1, name: "jisr_tables" }],
    uiSlots: [{ slot: "settings.panel", slotId: "jisr-settings", title: "Jisr Bridges", priority: 60 }],
    routePrefix: "/api/plugins/jisr",
    settingsSchema: null,
    health: {
      status: enabled ? "healthy" : "disabled",
      message: "Jisr ready (disabled, inbound-only, connectors=0, events=0)",
      consecutiveFailures: 0,
      totalFailures: 0,
    },
  };
}

function makeStatus(overrides?: Partial<JisrStatusResponse>): JisrStatusResponse {
  return {
    pluginId: "jisr",
    inboundOnly: true,
    availableConnectors: ["github"],
    storageMode: "file",
    pollerActive: false,
    config: {
      enabled: false,
      backgroundPolling: false,
      injectTurnContext: false,
      pollIntervalSecs: 60,
      idlePollIntervalSecs: 300,
      maxContextTokens: 240,
      sqlitePath: "./jisr.db",
    },
    connectors: {
      configuredCount: 1,
      enabledCount: 1,
      healthyCount: 1,
      warnCount: 0,
      downCount: 0,
    },
    telemetry: {
      eventsIngested: 4,
      eventsDeduped: 1,
      syncRuns: 2,
      syncFailures: 0,
      webhooksReceived: 3,
      webhooksRejected: 0,
      webhooksIgnored: 1,
    },
    storedEventsCount: 4,
    ...overrides,
  };
}

const unbinders: (() => void)[] = [];

function createConnectedStore(mockClient: Partial<OpenSecondApiClient>, enabled = true) {
  const store = createWorkspaceStore({ demoMode: null });
  store.setState({
    connectionMode: "live",
    plugins: [makeJisrDescriptor(enabled)],
    pluginsLoaded: true,
    getClient: () => mockClient as unknown as OpenSecondApiClient,
  });
  unbinders.push(bindDesktopKernelLifecycle(store, { emitBoot: false }));
  return store;
}

let errorSpy: ReturnType<typeof vi.spyOn> | null = null;

beforeEach(() => {
  clearPluginSlotRegistry();
  resetJisrSummaryCache();
  resetDesktopKernelForTests();
  errorSpy = vi.spyOn(console, "error").mockImplementation(() => {});
});

afterEach(() => {
  cleanup();
  for (const unbind of unbinders.splice(0)) {
    unbind();
  }
  clearPluginSlotRegistry();
  resetJisrSummaryCache();
  resetDesktopKernelForTests();
  errorSpy?.mockRestore();
  errorSpy = null;
});

describe("Jisr Desktop plugin UI slots", () => {
  it("renders status KPIs and badges, toggles config flags, and unmounts when disabled", async () => {
    const initial = makeStatus();
    const updatedConfig: JisrConfigView = { ...initial.config, enabled: true };
    const refreshed = makeStatus({ config: updatedConfig });

    const getJisrPluginStatus = vi.fn().mockResolvedValueOnce(initial).mockResolvedValueOnce(refreshed);
    const updateJisrPluginConfig = vi.fn().mockResolvedValueOnce(updatedConfig);

    const store = createConnectedStore({ getJisrPluginStatus, updateJisrPluginConfig });

    render(
      <WorkspaceStoreProvider value={store}>
        <PluginSlot slot="settings.panel" context={{ pane: "connections" }} />
      </WorkspaceStoreProvider>,
    );

    const panel = await screen.findByTestId("jisr-settings-panel");
    expect(panel).toHaveTextContent("Disabled");
    expect(panel).toHaveTextContent("1 / 1");
    expect(panel).toHaveTextContent("3 / 0");
    expect(panel).toHaveTextContent("Inbound-only");
    expect(panel).toHaveTextContent("SQLite file");
    expect(panel).toHaveTextContent("GitHub");

    const bridgeSwitch = screen.getByRole("switch", { name: "Connector bridge" });
    expect(bridgeSwitch).toHaveAttribute("aria-checked", "false");
    fireEvent.click(bridgeSwitch);

    await waitFor(() => {
      expect(updateJisrPluginConfig).toHaveBeenCalledWith({ enabled: true });
      expect(screen.getByRole("switch", { name: "Connector bridge" })).toHaveAttribute("aria-checked", "true");
    });

    store.setState({ plugins: [makeJisrDescriptor(false)] });
    await waitFor(() => {
      expect(screen.queryByTestId("jisr-settings-panel")).not.toBeInTheDocument();
    });
  });

  it("contributes no sidebar section even when enabled", () => {
    const getJisrPluginStatus = vi.fn().mockResolvedValue(makeStatus());
    const store = createConnectedStore({ getJisrPluginStatus }, true);

    const { container } = render(
      <WorkspaceStoreProvider value={store}>
        <PluginSlot slot="sidebar.section" />
      </WorkspaceStoreProvider>,
    );

    expect(container.firstChild).toBeNull();
  });
});
