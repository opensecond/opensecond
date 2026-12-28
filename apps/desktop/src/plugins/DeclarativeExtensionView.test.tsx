import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { ReactElement } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { HealthConfigUpdateRequest, HealthPluginSummaryResponse } from "@opensecond/api-types";
import { createClientKernel, type HostHttpClient } from "@opensecond/client-kernel";
import type {
  DeclarativeViewProvider,
  ExtensionViewActionEvent,
  ExtensionViewDocument,
  ExtensionViewNode,
} from "@opensecond/client-kernel/ui";
import { HEALTH_PLUGIN_ID, createHealthDeclarativeViewProvider, createHealthSummaryStore } from "@opensecond/ext-health";
import type { PluginDescriptor } from "@/api/types.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { DeclarativeExtensionView } from "./DeclarativeExtensionView.tsx";
import { setDesktopKernel } from "./kernelRef.ts";
import { PluginSlot } from "./PluginSlot.tsx";

afterEach(() => {
  cleanup();
  setDesktopKernel(null);
});

const fullDocument: ExtensionViewDocument = {
  id: "demo-view",
  title: "Demo Extension",
  nodes: [
    {
      kind: "kpi_grid",
      id: "kpis",
      items: [
        { id: "k1", label: "Active", value: "4", detail: "Running now", tone: "success" },
        { id: "k2", label: "Errors", value: "1", tone: "danger" },
      ],
    },
    {
      kind: "metric_row",
      id: "metric-latency",
      label: "Latency",
      detail: "p95",
      value: "42 ms",
      tone: "warn",
    },
    {
      kind: "toggle_row",
      id: "toggle-sync",
      label: "Auto sync",
      description: "Keep records warm",
      checked: true,
      actionId: "sync.toggle",
    },
    {
      kind: "list_row",
      id: "row-alpha",
      title: "Alpha item",
      subtitle: "Ready",
      badge: "New",
      tone: "success",
      actionId: "item.open",
    },
    {
      kind: "action_row",
      id: "actions",
      actions: [
        { id: "run", label: "Run now", variant: "primary" },
        { id: "disabled-act", label: "Disabled", disabled: true },
        { id: "loading-act", label: "Loading", loading: true },
      ],
    },
    {
      kind: "notice",
      id: "notice-1",
      tone: "danger",
      title: "Sync paused",
      body: "Reconnect to resume",
      action: { id: "reconnect", label: "Reconnect" },
    },
    {
      kind: "field",
      id: "field-name",
      label: "Profile name",
      fieldKind: "text",
      value: "Default",
      placeholder: "Enter name",
      actionId: "field.name",
    },
    {
      kind: "field",
      id: "field-limit",
      label: "Retry limit",
      fieldKind: "number",
      value: 3,
      actionId: "field.limit",
    },
    {
      kind: "field",
      id: "field-mode",
      label: "Sync mode",
      fieldKind: "select",
      value: "fast",
      options: [
        { value: "fast", label: "Fast" },
        { value: "safe", label: "Safe" },
      ],
      actionId: "field.mode",
    },
    {
      kind: "section",
      id: "collapsible-sec",
      title: "Advanced",
      subtitle: "Extra controls",
      badge: "Beta",
      collapsible: true,
      defaultExpanded: false,
      action: { id: "sec.reset", label: "Reset", variant: "ghost" },
      children: [{ kind: "metric_row", id: "nested-metric", label: "Nested", value: "99" }],
    },
  ],
};

describe("DeclarativeExtensionView", () => {
  it("renders all 8 node kinds, toggles collapsible sections, and dispatches interactions", () => {
    const events: ExtensionViewActionEvent[] = [];
    render(
      <DeclarativeExtensionView
        document={fullDocument}
        onAction={(evt) => {
          events.push(evt);
        }}
      />,
    );

    expect(screen.getByText("Demo Extension")).toBeInTheDocument();
    expect(screen.getByText("Active")).toBeInTheDocument();
    expect(screen.getByText("4")).toBeInTheDocument();
    expect(screen.getByText("Latency")).toBeInTheDocument();
    expect(screen.getByText("42 ms")).toBeInTheDocument();
    expect(screen.getByRole("alert")).toHaveTextContent("Sync paused");

    // Collapsible section starts collapsed.
    expect(screen.queryByText("Nested")).not.toBeInTheDocument();
    const toggleBtn = screen.getByRole("button", { name: /Advanced/ });
    expect(toggleBtn).toHaveAttribute("aria-expanded", "false");
    fireEvent.click(toggleBtn);
    expect(toggleBtn).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByText("Nested")).toBeInTheDocument();
    fireEvent.click(toggleBtn);
    expect(screen.queryByText("Nested")).not.toBeInTheDocument();

    // Enabled, disabled, and loading actions.
    fireEvent.click(screen.getByRole("button", { name: "Run now" }));
    fireEvent.click(screen.getByRole("button", { name: "Disabled" }));
    const loadingBtn = screen.getByRole("button", { name: "Loading" });
    expect(loadingBtn).toHaveAttribute("aria-busy", "true");
    fireEvent.click(loadingBtn);
    fireEvent.click(screen.getByRole("button", { name: "Reconnect" }));
    fireEvent.click(screen.getByRole("button", { name: "Reset" }));

    // Toggle, list row, and fields.
    fireEvent.click(screen.getByRole("switch", { name: "Auto sync" }));
    fireEvent.click(screen.getByRole("button", { name: /Alpha item/ }));
    fireEvent.change(screen.getByLabelText("Profile name"), { target: { value: "Work" } });
    fireEvent.change(screen.getByLabelText("Retry limit"), { target: { value: "7" } });
    fireEvent.change(screen.getByLabelText("Sync mode"), { target: { value: "safe" } });

    expect(events).toEqual([
      { actionId: "run" },
      { actionId: "reconnect" },
      { actionId: "sec.reset" },
      { actionId: "sync.toggle", value: false },
      { actionId: "item.open", value: "row-alpha" },
      { actionId: "field.name", value: "Work" },
      { actionId: "field.limit", value: 7 },
      { actionId: "field.mode", value: "safe" },
    ]);
  });

  it("renders emptyText when document has no nodes", () => {
    render(<DeclarativeExtensionView document={{ id: "empty-doc", title: "Empty", nodes: [], emptyText: "Nothing here yet." }} />);
    expect(screen.getByText("Nothing here yet.")).toBeInTheDocument();
  });

  it("subscribes to DeclarativeViewProvider updates via useSyncExternalStore and forwards onAction", () => {
    let currentDoc: ExtensionViewDocument = {
      id: "live-doc",
      nodes: [{ kind: "metric_row", id: "m1", label: "Count", value: "1" }],
    };
    const listeners = new Set<() => void>();
    const onAction = vi.fn();
    const provider: DeclarativeViewProvider = {
      subscribe: (listener) => {
        listeners.add(listener);
        return () => listeners.delete(listener);
      },
      getDocument: () => currentDoc,
      onAction,
    };

    render(<DeclarativeExtensionView provider={provider} />);
    expect(screen.getByText("1")).toBeInTheDocument();

    act(() => {
      currentDoc = {
        id: "live-doc",
        nodes: [
          { kind: "metric_row", id: "m1", label: "Count", value: "2" },
          { kind: "action_row", actions: [{ id: "bump", label: "Bump" }] },
        ],
      };
      for (const listener of listeners) listener();
    });

    expect(screen.getByText("2")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Bump" }));
    expect(onAction).toHaveBeenCalledWith({ actionId: "bump" });
  });

  it("triggers lazy onSlot:* activation on the kernel when PluginSlot mounts", async () => {
    const kernel = createClientKernel({ platform: "desktop" });
    const loader = vi.fn(() =>
      Promise.resolve({
        manifest: {
          id: "lazy-rail-ext",
          name: "Lazy Rail",
          version: "0.1.0",
          description: "Activated lazily on slot mount",
          capabilities: ["ui_slots" as const],
          activationEvents: ["onSlot:right_rail" as const],
          uiSlots: [{ slot: "right_rail" as const, slotId: "lazy-rail", title: "Lazy Rail", priority: 10 }],
        },
        setup: (ctx: { registerSlot: (id: string, load: () => Promise<{ default: () => ReactElement }>) => void }) => {
          ctx.registerSlot("lazy-rail", () =>
            Promise.resolve({
              default: () => <div data-testid="lazy-rail-mounted">Activated lazily</div>,
            }),
          );
        },
      }),
    );

    kernel.registerLazyPlugin(
      {
        id: "lazy-rail-ext",
        name: "Lazy Rail",
        version: "0.1.0",
        description: "Activated lazily on slot mount",
        capabilities: ["ui_slots"],
        activationEvents: ["onSlot:right_rail"],
        uiSlots: [{ slot: "right_rail", slotId: "lazy-rail", title: "Lazy Rail", priority: 10 }],
      },
      loader,
    );
    setDesktopKernel(kernel);

    const store = createWorkspaceStore({ demoMode: null });
    const pluginDesc: PluginDescriptor = {
      id: "lazy-rail-ext",
      name: "Lazy Rail",
      version: "0.1.0",
      description: "Activated lazily on slot mount",
      enabled: true,
      defaultEnabled: true,
      capabilities: ["ui_slots"],
      hooks: [],
      migrations: [],
      uiSlots: [{ slot: "chat.rightRail", slotId: "lazy-rail", title: "Lazy Rail", priority: 10 }],
      routePrefix: null,
      settingsSchema: null,
      health: { status: "healthy", consecutiveFailures: 0, totalFailures: 0 },
    };
    store.setState({ plugins: [pluginDesc] });

    expect(kernel.isPluginActivated("lazy-rail-ext")).toBe(false);

    render(
      <WorkspaceStoreProvider value={store}>
        <PluginSlot slot="chat.rightRail" />
      </WorkspaceStoreProvider>,
    );

    await waitFor(() => {
      expect(loader).toHaveBeenCalledTimes(1);
      expect(screen.getByTestId("lazy-rail-mounted")).toBeInTheDocument();
    });
    expect(kernel.isPluginActivated("lazy-rail-ext")).toBe(true);
  });

  it("renders real @opensecond/ext-health declarative view provider end-to-end and dispatches toggle updates", async () => {
    const summary: HealthPluginSummaryResponse = {
      pluginId: HEALTH_PLUGIN_ID,
      config: { turnContextEnabled: true, autoCloseWalkTasks: true, stepsTarget: 8000, minWalkMinutes: 20 },
      today: { date: "2026-12-28", steps: 6420, exerciseMin: 28, moveMin: 24, stepsTarget: 8000, openWalkTasks: 1 },
      sync: { healthAt: "2026-12-28T12:00:00Z", screentimeAt: null, timeZone: "UTC", notSentWhy: null, notSentAt: null, loggedWalkDays: 1 },
      counts: { syncEventsCount: 2, walkClosuresCount: 1, contextFramesServed: 3, taskEventsObserved: 4 },
      recentSyncEvents: [],
      recentWalkClosures: [],
    };
    const http: HostHttpClient = {
      get: vi.fn(() => Promise.resolve(summary)) as HostHttpClient["get"],
      post: vi.fn() as HostHttpClient["post"],
      put: vi.fn() as HostHttpClient["put"],
      patch: vi.fn() as HostHttpClient["patch"],
      delete: vi.fn() as HostHttpClient["delete"],
    };
    const store = createHealthSummaryStore(() => http);
    await store.refresh();

    const onUpdateConfig = vi.fn((patch: HealthConfigUpdateRequest) =>
      Promise.resolve({
        turnContextEnabled: patch.turnContextEnabled ?? summary.config.turnContextEnabled,
        autoCloseWalkTasks: patch.autoCloseWalkTasks ?? summary.config.autoCloseWalkTasks,
        stepsTarget: patch.stepsTarget ?? summary.config.stepsTarget,
        minWalkMinutes: patch.minWalkMinutes ?? summary.config.minWalkMinutes,
      }),
    );
    const provider = createHealthDeclarativeViewProvider({ store, surface: "settings", onUpdateConfig });

    render(<DeclarativeExtensionView provider={provider} />);
    expect(screen.getByText("6420 / 8000")).toBeInTheDocument();
    expect(screen.getByText("28 min")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("switch", { name: "Turn-context injection" }));
    await waitFor(() => {
      expect(onUpdateConfig).toHaveBeenCalledWith({ turnContextEnabled: false });
    });
  });

  it("supports custom testId, bare single-section rendering, and node/action data-testid propagation", () => {
    const { container, rerender } = render(
      <DeclarativeExtensionView
        testId="custom-root-panel"
        document={fullDocument}
        nodeTestIdMap={{ "metric-latency": "mapped-latency", "row-alpha": "mapped-alpha" }}
        actionTestIdMap={{ run: "mapped-run-btn", reconnect: "mapped-reconnect-btn" }}
      />,
    );

    expect(screen.getByTestId("custom-root-panel")).toBeInTheDocument();
    expect(screen.queryByTestId("declarative-view-demo-view")).not.toBeInTheDocument();
    expect(screen.getByTestId("kpis")).toBeInTheDocument();
    expect(screen.getByTestId("k1")).toBeInTheDocument();
    expect(screen.getByTestId("mapped-latency")).toBeInTheDocument();
    expect(screen.getByTestId("toggle-sync")).toBeInTheDocument();
    expect(screen.getByTestId("mapped-alpha")).toBeInTheDocument();
    expect(screen.getByTestId("actions")).toBeInTheDocument();
    expect(screen.getByTestId("mapped-run-btn")).toBeInTheDocument();
    expect(screen.getByTestId("notice-1")).toBeInTheDocument();
    expect(screen.getByTestId("mapped-reconnect-btn")).toBeInTheDocument();
    expect(screen.getByTestId("collapsible-sec")).toBeInTheDocument();

    const sidebarDoc: ExtensionViewDocument = {
      id: "sidebar-doc",
      title: "Sidebar Title",
      nodes: [
        {
          kind: "section",
          id: "sidebar-section",
          title: "Sidebar",
          collapsible: true,
          defaultExpanded: true,
          children: [
            {
              kind: "notice",
              id: "sidebar-empty",
              tone: "neutral",
              title: "Nothing yet",
              action: { id: "open_settings", label: "Configure" },
            },
            {
              kind: "list_row",
              id: "prep-1",
              title: "Prep item",
            },
          ],
        },
      ],
    };

    rerender(
      <DeclarativeExtensionView bare document={sidebarDoc} nodeTestIdMap={(id) => (id.startsWith("prep-") ? `mapped-${id}` : undefined)} />,
    );

    expect(container.firstElementChild?.tagName).toBe("SECTION");
    expect(screen.getByTestId("sidebar-section")).toBeInTheDocument();
    expect(screen.queryByText("Sidebar Title")).not.toBeInTheDocument();
    expect(screen.getByTestId("sidebar-empty-action")).toBeInTheDocument();
    expect(screen.getByTestId("mapped-prep-1")).toBeInTheDocument();
  });

  it("renders select fields in segmentedFieldIds as a radiogroup and updates collapsible sections dynamically", () => {
    const events: ExtensionViewActionEvent[] = [];
    let currentDoc: ExtensionViewDocument = {
      id: "dyn-doc",
      nodes: [
        {
          kind: "field",
          id: "mode-select",
          label: "Mode",
          fieldKind: "select",
          value: "active",
          options: [
            { value: "active", label: "Active" },
            { value: "shadow", label: "Shadow" },
          ],
          actionId: "mode.set",
        },
        {
          kind: "section",
          id: "dyn-sec",
          title: "Dynamic Section",
          collapsible: true,
          defaultExpanded: true,
          children: [{ kind: "metric_row", id: "dyn-child", label: "Inside", value: "OK" }],
        },
      ],
    };
    const listeners = new Set<() => void>();
    const provider: DeclarativeViewProvider = {
      subscribe: (listener) => {
        listeners.add(listener);
        return () => listeners.delete(listener);
      },
      getDocument: () => currentDoc,
      onAction: (evt) => {
        events.push(evt);
      },
    };

    const emitDoc = (next: ExtensionViewDocument) => {
      act(() => {
        currentDoc = next;
        for (const listener of listeners) listener();
      });
    };

    render(
      <DeclarativeExtensionView provider={provider} segmentedFieldIds={["mode-select"]} nodeTestIdMap={{ "mode-select": "mode-ctrl" }} />,
    );

    expect(screen.getByTestId("mode-ctrl")).toBeInTheDocument();
    expect(screen.getByRole("radiogroup", { name: "Mode" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("radio", { name: "Shadow" }));
    expect(events).toEqual([{ actionId: "mode.set", value: "shadow" }]);

    // Starts expanded; defaultExpanded flips to false -> collapses; user click expands again.
    expect(screen.getByTestId("dyn-child")).toBeInTheDocument();
    emitDoc({
      ...currentDoc,
      nodes: [
        currentDoc.nodes[0]!,
        { ...(currentDoc.nodes[1] as Extract<ExtensionViewNode, { kind: "section" }>), defaultExpanded: false },
      ],
    });
    expect(screen.queryByTestId("dyn-child")).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: /Dynamic Section/ }));
    expect(screen.getByTestId("dyn-child")).toBeInTheDocument();

    // Flipping back false then true auto-expands.
    emitDoc({
      ...currentDoc,
      nodes: [currentDoc.nodes[0]!, { ...(currentDoc.nodes[1] as Extract<ExtensionViewNode, { kind: "section" }>), defaultExpanded: true }],
    });
    expect(screen.getByTestId("dyn-child")).toBeInTheDocument();
  });
});
