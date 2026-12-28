import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { OpenSecondApiClient } from "@/api/client.ts";
import type { PerceiveConfigView, PerceiveSummaryResponse, PluginDescriptor } from "@/api/types.ts";
import { PluginSlot } from "@/plugins/PluginSlot.tsx";
import { bindDesktopKernelLifecycle, resetDesktopKernelForTests } from "@/plugins/kernel.ts";
import { clearPluginSlotRegistry } from "@/plugins/registry.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { resetPerceiveSummaryCache } from "./PerceiveSettingsPanel.tsx";

function makePerceiveDescriptor(enabled = true): PluginDescriptor {
  return {
    id: "perceive",
    name: "Perceive",
    version: "0.1.0",
    description:
      "Calibrated dual-track conversational perception wrapping opensecond-perceive with v2 manifest/calibration loading and Local/Hosted backend seams.",
    enabled,
    defaultEnabled: true,
    capabilities: [
      "read_turns",
      "inject_turn_context",
      "observe_turns",
      "register_tools",
      "register_routes",
      "emit_events",
      "plugin_storage",
    ],
    hooks: ["before_turn_context", "after_turn"],
    migrations: [{ version: 1, name: "perceive_tables" }],
    uiSlots: [{ slot: "settings.panel", slotId: "perceive-settings", title: "Perceive", priority: 55 }],
    routePrefix: "/api/plugins/perceive",
    settingsSchema: null,
    health: {
      status: enabled ? "healthy" : "disabled",
      message: "Perceive ready (backend=local_llama_cpp, cal=loaded, verified=true, decisions=4, failures=0)",
      consecutiveFailures: 0,
      totalFailures: 0,
    },
  };
}

function makeSummary(overrides?: Partial<PerceiveSummaryResponse>): PerceiveSummaryResponse {
  return {
    pluginId: "perceive",
    config: {
      backend: "local_llama_cpp",
      injectTurnContext: true,
      observeTurns: true,
      modelId: "perceive-1.7b",
      modelVersion: "v2",
      quantization: "Q4_K_M",
      localEndpointUrl: "http://127.0.0.1:8080",
      inferenceTimeoutMs: 2500,
      maxContextTokens: 240,
    },
    backend: {
      kind: "local_llama_cpp",
      label: "local llama-server (127.0.0.1)",
      configured: true,
      reachable: true,
      detail: "HTTP 200 from 127.0.0.1",
    },
    calibration: {
      loaded: true,
      source: "calibration.json",
      calibrationPath: "./calibration.json",
      tauLow: 0.36,
      tauHigh: 0.88,
      targetRiskAlpha: 0.05,
      calibrationN: 512,
      plattSlope: 5.2,
      plattIntercept: -2.4,
      plattL2Reg: 0.01,
      minMutationMargin: 0.75,
      confidenceFeature: "decision_composite",
      onlineUpdates: 1,
    },
    artifact: {
      weightsBundled: false,
      recommendedModelId: "perceive-1.7b",
      recommendedModelVersion: "v2",
      recommendedQuantizations: ["Q4_K_M", "Q8_0"],
      verified: true,
      manifestLoaded: true,
    },
    grounding: {
      active: true,
      consumers: ["memory"],
      packetsEmitted: 4,
      packetsDelivered: 4,
    },
    telemetry: {
      totalDecisions: 4,
      acceptedLocal: 3,
      escalated: 1,
      abstained: 0,
      mutatedClaims: 2,
      quarantinedClaims: 1,
      saturationWarnings: 0,
      backendFailures: 0,
      feedbackUpdates: 1,
    },
    storedDecisionsCount: 4,
    ...overrides,
  };
}

const unbinders: (() => void)[] = [];

function createConnectedStore(mockClient: Partial<OpenSecondApiClient>, enabled = true) {
  const store = createWorkspaceStore({ demoMode: null });
  store.setState({
    connectionMode: "live",
    plugins: [makePerceiveDescriptor(enabled)],
    pluginsLoaded: true,
    getClient: () => mockClient as unknown as OpenSecondApiClient,
  });
  unbinders.push(bindDesktopKernelLifecycle(store, { emitBoot: false }));
  return store;
}

let errorSpy: ReturnType<typeof vi.spyOn> | null = null;

beforeEach(() => {
  clearPluginSlotRegistry();
  resetPerceiveSummaryCache();
  resetDesktopKernelForTests();
  errorSpy = vi.spyOn(console, "error").mockImplementation(() => {});
});

afterEach(() => {
  cleanup();
  for (const unbind of unbinders.splice(0)) {
    unbind();
  }
  clearPluginSlotRegistry();
  resetPerceiveSummaryCache();
  resetDesktopKernelForTests();
  errorSpy?.mockRestore();
  errorSpy = null;
});

describe("Perceive Desktop plugin UI slots", () => {
  it("renders backend status, calibration badges, toggles hook flags, and unmounts when disabled", async () => {
    const initial = makeSummary();
    const updatedConfig: PerceiveConfigView = { ...initial.config, observeTurns: false };
    const refreshed = makeSummary({ config: updatedConfig });

    const getPerceivePluginSummary = vi.fn().mockResolvedValueOnce(initial).mockResolvedValueOnce(refreshed);
    const updatePerceivePluginConfig = vi.fn().mockResolvedValueOnce(updatedConfig);

    const store = createConnectedStore({ getPerceivePluginSummary, updatePerceivePluginConfig });

    render(
      <WorkspaceStoreProvider value={store}>
        <PluginSlot slot="settings.panel" context={{ pane: "connections" }} />
      </WorkspaceStoreProvider>,
    );

    const panel = await screen.findByTestId("perceive-settings-panel");
    expect(panel).toHaveTextContent("local llama-server (127.0.0.1)");
    expect(panel).toHaveTextContent("0.36 / 0.88");
    expect(panel).toHaveTextContent("calibration.json");
    expect(panel).toHaveTextContent("SHA-256 verified");
    expect(panel).toHaveTextContent("No bundled weights");

    const observeSwitch = screen.getByRole("switch", { name: "Observe turns" });
    expect(observeSwitch).toHaveAttribute("aria-checked", "true");
    fireEvent.click(observeSwitch);

    await waitFor(() => {
      expect(updatePerceivePluginConfig).toHaveBeenCalledWith({ observeTurns: false });
      expect(screen.getByRole("switch", { name: "Observe turns" })).toHaveAttribute("aria-checked", "false");
    });

    store.setState({ plugins: [makePerceiveDescriptor(false)] });
    await waitFor(() => {
      expect(screen.queryByTestId("perceive-settings-panel")).not.toBeInTheDocument();
    });
  });

  it("contributes no sidebar section even when enabled", () => {
    const getPerceivePluginSummary = vi.fn().mockResolvedValue(makeSummary());
    const store = createConnectedStore({ getPerceivePluginSummary }, true);

    const { container } = render(
      <WorkspaceStoreProvider value={store}>
        <PluginSlot slot="sidebar.section" />
      </WorkspaceStoreProvider>,
    );

    expect(container.firstChild).toBeNull();
  });
});
