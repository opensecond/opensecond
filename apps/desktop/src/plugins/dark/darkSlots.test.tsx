import { cleanup, render } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { OpenSecondApiClient } from "@/api/client.ts";
import type { DarkSummaryResponse, PluginDescriptor } from "@/api/types.ts";
import { PluginSlot } from "@/plugins/PluginSlot.tsx";
import { bindDesktopKernelLifecycle, resetDesktopKernelForTests } from "@/plugins/kernel.ts";
import { clearPluginSlotRegistry } from "@/plugins/registry.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { resetDarkSummaryCache } from "./darkSummaryCache.ts";

function makeDarkDescriptor(enabled = true): PluginDescriptor {
  return {
    id: "dark",
    name: "Dark Room Policy",
    version: "0.1.0",
    description: "Off-the-record room isolation invariants, local-first routing policy, and local model sampling parameters",
    enabled,
    defaultEnabled: true,
    capabilities: ["read_dark_status", "register_routes", "emit_events", "plugin_storage"],
    hooks: [],
    migrations: [{ version: 1, name: "dark_tables" }],
    uiSlots: [{ slot: "settings.panel", slotId: "dark-settings", title: "Dark Room Policy", priority: 50 }],
    routePrefix: "/api/plugins/dark",
    settingsSchema: null,
    health: {
      status: enabled ? "healthy" : "disabled",
      message: "Dark policy ready (isolated=dark.db, local_replies=2, cloud_fallbacks=0)",
      consecutiveFailures: 0,
      totalFailures: 0,
    },
  };
}

function makeSummary(overrides?: Partial<DarkSummaryResponse>): DarkSummaryResponse {
  return {
    pluginId: "dark",
    config: {
      preferLocal: true,
      allowCloudFallback: true,
      localTemperature: 0.1,
      localTopK: 50,
      localRepeatPenalty: 1.05,
      localMaxTokens: 8192,
    },
    isolation: {
      isolatedFileName: "dark.db",
      excludedFromBackups: true,
      zeroAssistantTools: true,
      zeroTurnHooks: true,
      storeInitialized: false,
    },
    routing: {
      cloudLabel: "Claude Opus",
      localLabel: "Qwen 3 Local",
      localConfigured: true,
      busy: false,
    },
    telemetry: {
      localReplies: 2,
      cloudFallbacks: 0,
      clears: 1,
      configUpdates: 1,
    },
    revisionsCount: 1,
    ...overrides,
  };
}

const unbinders: (() => void)[] = [];

function createConnectedStore(mockClient: Partial<OpenSecondApiClient>, enabled = true) {
  const store = createWorkspaceStore({ demoMode: null });
  store.setState({
    connectionMode: "live",
    plugins: [makeDarkDescriptor(enabled)],
    pluginsLoaded: true,
    getClient: () => mockClient as unknown as OpenSecondApiClient,
  });
  unbinders.push(bindDesktopKernelLifecycle(store, { emitBoot: false }));
  return store;
}

let errorSpy: ReturnType<typeof vi.spyOn> | null = null;

beforeEach(() => {
  clearPluginSlotRegistry();
  resetDarkSummaryCache();
  resetDesktopKernelForTests();
  errorSpy = vi.spyOn(console, "error").mockImplementation(() => {});
});

afterEach(() => {
  cleanup();
  for (const unbind of unbinders.splice(0)) {
    unbind();
  }
  clearPluginSlotRegistry();
  resetDarkSummaryCache();
  resetDesktopKernelForTests();
  errorSpy?.mockRestore();
  errorSpy = null;
});

describe("Dark Desktop plugin UI slots", () => {
  it("contributes no sidebar section even when enabled", () => {
    const getDarkPluginSummary = vi.fn().mockResolvedValue(makeSummary());
    const store = createConnectedStore({ getDarkPluginSummary }, true);

    const { container } = render(
      <WorkspaceStoreProvider value={store}>
        <PluginSlot slot="sidebar.section" />
      </WorkspaceStoreProvider>,
    );

    expect(container.firstChild).toBeNull();
  });

  it("isn't shown in Settings by the built-in slots", () => {
    clearPluginSlotRegistry();
    resetDesktopKernelForTests();
    const getDarkPluginSummary = vi.fn().mockResolvedValue(makeSummary());
    const store = createConnectedStore({ getDarkPluginSummary }, true);

    const { container } = render(
      <WorkspaceStoreProvider value={store}>
        <PluginSlot slot="settings.panel" context={{ pane: "connections" }} />
      </WorkspaceStoreProvider>,
    );

    expect(container.firstChild).toBeNull();
    expect(getDarkPluginSummary).not.toHaveBeenCalled();
  });
});
