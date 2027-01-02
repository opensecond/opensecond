// License: PolyForm-Noncommercial-1.0.0

import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { DelegationGroupBlock } from "@/api/types.ts";
import { parseDeepLink } from "@/app/routes.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { MessageBlocks } from "@/features/chat/MessageBlocks.tsx";
import { SettingsPage } from "@/features/settings/SettingsPage.tsx";
import { WorkspaceHeader } from "@/features/shell/WorkspaceHeader.tsx";
import { PluginRouteView } from "@/plugins/PluginRouteView.tsx";
import { PluginSlot } from "@/plugins/PluginSlot.tsx";
import { resetDesktopKernelForTests } from "@/plugins/kernel.ts";
import { notifyDesktopKernelChange } from "@/plugins/kernelRef.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { AGENTS_PLUGIN_ID, TEAMMATES_PAGE_ROUTE_ID, getAgentsRuntime, isAgentsPluginEnabled } from "./agentsRouteIds.ts";

afterEach(() => {
  cleanup();
  localStorage.clear();
  resetDesktopKernelForTests();
});

function renderWithStore(ui: ReactNode, store = createWorkspaceStore({ demoMode: "preview" })) {
  return render(
    <ThemeProvider>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>{ui}</WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
}

describe("Desktop @opensecond/ext-agents lazy plugin adapter", () => {
  it("stays disabled by default on brand-new Minimal Core installs with zero teammate chrome", () => {
    const store = createWorkspaceStore({ demoMode: "preview" });
    const kernel = resetDesktopKernelForTests({ services: { store } });

    const record = kernel.listPlugins().find((p) => p.manifest.id === AGENTS_PLUGIN_ID);
    expect(record).toBeDefined();
    expect(record?.manifest.serverManaged).toBe(true);
    expect(record?.manifest.defaultEnabled).toBe(false);
    expect(record?.enabled).toBe(false);
    expect(isAgentsPluginEnabled()).toBe(false);
    expect(getAgentsRuntime()).toBeNull();

    // Deep links to teammates/agents do not resolve while disabled.
    expect(parseDeepLink("opensecond://teammates")).toBeNull();
    expect(parseDeepLink("opensecond://agents")).toBeNull();

    // Zero contribution points active while disabled.
    expect(kernel.resolveComposerMentionProviders()).toHaveLength(0);
    expect(kernel.resolveRoomHeaderExtensions()).toHaveLength(0);
    expect(kernel.resolveRoomInspectorPanels()).toHaveLength(0);

    // Settings hides the Agents nav pane cleanly while disabled.
    renderWithStore(
      <SettingsPage isMac={false} onStartHut={vi.fn()} onStopHut={vi.fn()} onMintLocalPairCode={vi.fn()} onSyncServerTheme={vi.fn()} />,
      store,
    );
    expect(screen.queryByTestId("settings-nav-agents")).not.toBeInTheDocument();
  });

  it("lazily loads ext-agents-desktop on enable, wires routes/slots/sockets/blocks, and tears down cleanly on disable", async () => {
    const store = createWorkspaceStore({ demoMode: "preview" });
    const kernel = resetDesktopKernelForTests({ services: { store } });

    kernel.enablePlugin(AGENTS_PLUGIN_ID);
    expect(await kernel.activatePlugin(AGENTS_PLUGIN_ID)).toBe(true);
    notifyDesktopKernelChange();

    expect(isAgentsPluginEnabled()).toBe(true);
    expect(getAgentsRuntime()).not.toBeNull();

    // Deep-link alias delegation resolves teammates & agents to extension route.
    expect(parseDeepLink("opensecond://teammates")).toEqual({
      route: { kind: "extension", routeId: TEAMMATES_PAGE_ROUTE_ID },
    });
    expect(parseDeepLink("opensecond://agents")).toEqual({
      route: { kind: "extension", routeId: TEAMMATES_PAGE_ROUTE_ID },
    });

    // Contribution points registered.
    expect(kernel.resolveComposerMentionProviders().map((e) => e.id)).toContain("agents-mentions");
    expect(kernel.resolveRoomHeaderExtensions().map((e) => e.id)).toContain("agents-roster");
    expect(kernel.resolveRoomInspectorPanels().map((e) => e.id)).toContain("agents-info");

    // Teammates extension route renders TeammatesPage.
    const { unmount: unmountRoute } = renderWithStore(<PluginRouteView routeId={TEAMMATES_PAGE_ROUTE_ID} />, store);
    await waitFor(() => {
      expect(screen.getByTestId("teammates-page")).toBeInTheDocument();
    });
    unmountRoute();

    // Sidebar and settings plugin slots mount when server descriptor marks agents enabled.
    store.setState({
      pluginsLoaded: true,
      plugins: [
        {
          id: AGENTS_PLUGIN_ID,
          name: "Teammates",
          version: "0.1.0",
          description: "Bots & Teammates",
          enabled: true,
          defaultEnabled: false,
          capabilities: ["ui_slots", "routes", "lifecycle", "services", "events"],
          hooks: [],
          migrations: [],
          uiSlots: [
            { slot: "sidebar_section", slotId: "agents-sidebar", title: "Teammates", priority: 40 },
            { slot: "settings_panel", slotId: "agents-settings", title: "Teammates", priority: 40 },
          ],
          routePrefix: null,
          settingsSchema: null,
          source: "builtin",
          health: { status: "healthy", consecutiveFailures: 0, totalFailures: 0 },
        },
      ],
    });

    const { unmount: unmountSlots } = renderWithStore(
      <>
        <PluginSlot slot="sidebar_section" />
        <PluginSlot slot="settings_panel" />
        <WorkspaceHeader isMac={false} />
      </>,
      store,
    );
    await waitFor(() => {
      expect(screen.getByTestId("agents-sidebar-open-teammates")).toBeInTheDocument();
      expect(screen.getByTestId("agents-settings-panel")).toBeInTheDocument();
      expect(screen.getByTestId("room-roster-pill")).toBeInTheDocument();
    });
    unmountSlots();

    // Message blocks (`delegation_group`, `second_opinion`, `bot_hatched`) render through HOST_MESSAGE_BLOCKS_TOKEN.
    const delegationPayload: DelegationGroupBlock = {
      groupId: "dlg-test",
      parentThreadId: 100,
      summaryTitle: "Parallel audit",
      rollupPolicy: "on_all_siblings_terminal",
      completed: 1,
      failed: 0,
      canceled: 0,
      total: 2,
      children: [
        { threadId: 101, title: "Check logs", assigneeAgentId: "coder", state: "running", depth: 1, fenceToken: 1, budgetSpentCents: 10 },
        {
          threadId: 102,
          title: "Check metrics",
          assigneeAgentId: "scout",
          state: "completed",
          depth: 1,
          fenceToken: 1,
          budgetSpentCents: 5,
        },
      ],
    };
    const { unmount: unmountBlocks } = renderWithStore(
      <MessageBlocks
        roomId={1}
        blocks={[
          { kind: "delegation_group", payload: delegationPayload },
          { kind: "second_opinion", payload: { teammate: { id: "scout", name: "Scout" }, askedBy: "you", text: "Looks good." } },
          { kind: "bot_hatched", payload: { agentId: "helper-1", name: "Helper", purpose: "Triage alerts", dmRoomId: 9 } },
        ]}
        onNavigate={vi.fn()}
        onOpenExternal={vi.fn()}
      />,
      store,
    );
    expect(screen.getByTestId("delegation-group-summary")).toBeInTheDocument();
    expect(screen.getByTestId("second-opinion")).toBeInTheDocument();
    expect(screen.getByTestId("bot-hatched-block")).toBeInTheDocument();
    unmountBlocks();

    // Disabling live cleanly disposes runtime and all sockets.
    act(() => {
      kernel.disablePlugin(AGENTS_PLUGIN_ID);
      notifyDesktopKernelChange();
    });
    expect(isAgentsPluginEnabled()).toBe(false);
    expect(getAgentsRuntime()).toBeNull();
    expect(parseDeepLink("opensecond://teammates")).toBeNull();
    expect(kernel.resolveComposerMentionProviders()).toHaveLength(0);
    expect(kernel.resolveRoomHeaderExtensions()).toHaveLength(0);
    expect(kernel.resolveRoomInspectorPanels()).toHaveLength(0);
  });
});
