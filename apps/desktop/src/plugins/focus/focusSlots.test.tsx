import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { resetRoomSidebar, roomSidebarStore } from "@/features/chat/sidebar/roomSidebarStore.ts";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { OpenSecondApiClient } from "@/api/client.ts";
import type {
  FocusConfigView,
  FocusFrameView,
  FocusRoomStateResponse,
  FocusSummaryResponse,
  PluginDescriptor,
  PluginLiveEvent,
} from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { ChatRoomView } from "@/features/chat/ChatRoomView.tsx";
import { resetFocusRailState as resetWorkStrip, setFocusOpen } from "@/features/chat/focusRailStore.ts";
import { PluginSlot } from "@/plugins/PluginSlot.tsx";
import { bindDesktopKernelLifecycle, desktopKernel, resetDesktopKernelForTests } from "@/plugins/kernel.ts";
import { clearPluginSlotRegistry, registerBuiltInPluginSlots } from "@/plugins/registry.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { resetFocusSummaryCache } from "./focusSummaryCache.ts";

function makeFocusDescriptor(enabled = true): PluginDescriptor {
  return {
    id: "focus",
    name: "Focus Stack & Plan DAG",
    version: "0.1.0",
    description: "Zero-I/O Grosz & Sidner discourse focus stack and dual task DAG",
    enabled,
    defaultEnabled: true,
    capabilities: ["read_tasks", "read_rooms", "read_turns", "inject_turn_context", "observe_turns", "plugin_storage"],
    hooks: ["before_turn_context", "after_turn", "on_task_event", "on_signal_event"],
    migrations: [{ version: 1, name: "focus_tables" }],
    uiSlots: [
      { slot: "chat.rightRail", slotId: "focus-stack-rail", title: "Focus Stack & Plan DAG", priority: 80 },
      { slot: "task.badge", slotId: "focus-task-badge", title: "Focus Frontier", priority: 60 },
      { slot: "command.palette", slotId: "focus-commands", title: "Focus Stack Actions", priority: 50 },
      { slot: "settings.panel", slotId: "focus-settings", title: "Focus Engine", priority: 70 },
    ],
    routePrefix: "/api/plugins/focus",
    settingsSchema: null,
    health: {
      status: enabled ? "healthy" : "disabled",
      message: "Focus engine ready (turns=2, signals=1, tasks=1)",
      consecutiveFailures: 0,
      totalFailures: 0,
    },
  };
}

function emptyRoomState(roomId = 1): FocusRoomStateResponse {
  return {
    roomId,
    scopeId: `room:${roomId}`,
    activeFrameId: null,
    stack: [],
    returnStack: [],
    frames: [],
    steps: [],
    edges: [],
    candidates: [],
    recentSignals: [],
    extraction: {
      abstainedTurns: 0,
      label: "Manual only",
      mode: "manual_and_tasks_only",
      perceiveReady: false,
      structuredConfigured: false,
    },
    updatedAt: 0,
  };
}

function populatedRoomState(roomId = 1): FocusRoomStateResponse {
  return {
    roomId,
    scopeId: `room:${roomId}`,
    activeFrameId: "hotfix",
    stack: ["rel-v2", "hotfix"],
    returnStack: [
      {
        frameId: "rel-v2",
        title: "Release v2",
        status: "suspended",
        progress: 0.25,
        readyStepCount: 1,
        blockedStepCount: 1,
      },
    ],
    frames: [
      {
        id: "hotfix",
        origin: "owner",
        title: "Hotfix Latency Bug",
        summary: "Fix p99 cache timeout",
        status: "active",
        priority: 1,
        pinned: false,
        keywords: ["hotfix", "latency"],
        constraints: [],
        progress: 0.5,
        completedWeight: 1,
        totalWeight: 2,
        readyStepCount: 1,
        blockedStepCount: 1,
        descendantCount: 0,
        activation: 0.9,
        recentTurnCount: 2,
        updatedAt: 1700000100,
      },
      {
        id: "rel-v2",
        origin: "owner",
        title: "Release v2",
        summary: "Ship v2 API gateway",
        status: "suspended",
        priority: 1,
        pinned: true,
        keywords: ["release"],
        constraints: [],
        progress: 0.25,
        completedWeight: 1,
        totalWeight: 4,
        readyStepCount: 1,
        blockedStepCount: 1,
        descendantCount: 0,
        activation: 0.5,
        recentTurnCount: 1,
        updatedAt: 1700000000,
      },
    ],
    steps: [
      {
        id: "s-patch",
        frameId: "hotfix",
        title: "Patch pool timeout",
        status: "doing",
        weight: 1,
        notes: null,
        ready: true,
        blockedBy: [],
        updatedAt: 1700000100,
      },
      {
        id: "s-verify",
        frameId: "hotfix",
        title: "Verify p99 drop",
        status: "todo",
        weight: 1,
        notes: null,
        ready: false,
        blockedBy: ["step:s-patch"],
        updatedAt: 1700000100,
      },
    ],
    edges: [{ kind: "precedence", fromKind: "step", fromId: "s-patch", toKind: "step", toId: "s-verify", weight: 1 }],
    candidates: [
      {
        id: "cand-1",
        provisionalTitle: "Weekly Budget Review",
        keywords: ["budget", "review"],
        reinforcements: 1,
        steps: [],
        createdAt: 1700000090,
        lastSeenAt: 1700000090,
      },
    ],
    recentSignals: [],
    extraction: {
      abstainedTurns: 0,
      label: "Manual only",
      mode: "manual_and_tasks_only",
      perceiveReady: false,
      structuredConfigured: false,
    },
    updatedAt: 1700000100,
  };
}

function sampleSummary(): FocusSummaryResponse {
  return {
    initialized: true,
    scopes: [
      {
        scopeId: "room:1",
        roomId: 1,
        activeFrameId: "hotfix",
        activeFrameTitle: "Hotfix Latency Bug",
        frameCount: 2,
        candidateCount: 1,
        updatedAt: 1700000100,
      },
    ],
    taskFrontiers: [
      {
        taskId: 42,
        roomId: 1,
        frameId: "task-42",
        title: "Verify Focus UI",
        status: "active",
        isActiveOnStack: true,
        progress: 0.65,
        readyStepCount: 2,
        blockedStepCount: 0,
      },
    ],
    totalFrames: 2,
    activeFrames: 1,
    totalCandidates: 1,
    routedTurns: 2,
    signalsScored: 1,
    taskSyncs: 1,
    lastRouteDecision: "attach",
    extraction: sampleConfig().status,
  };
}

function sampleConfig(enabled = true): FocusConfigView {
  return {
    enabled,
    status: {
      enabled,
      mode: "manual_and_tasks_only",
      configuredMode: "auto_lite",
      label: enabled ? "Manual only" : "Off",
      hint: "Sign in to use Ember Lite",
      perceiveReady: false,
      structuredConfigured: false,
      abstainedTurns: 0,
    },
  };
}

const unbinders: (() => void)[] = [];

function createConnectedStore(mockClient: Partial<OpenSecondApiClient>) {
  const store = createWorkspaceStore({ demoMode: null });
  store.setState({
    connectionMode: "live",
    plugins: [makeFocusDescriptor(true)],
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
  resetFocusSummaryCache();
  resetDesktopKernelForTests();
  errorSpy = vi.spyOn(console, "error").mockImplementation(() => {});
});

afterEach(() => {
  cleanup();
  for (const unbind of unbinders.splice(0)) {
    unbind();
  }
  resetRoomSidebar();
  resetWorkStrip();
  clearPluginSlotRegistry();
  resetFocusSummaryCache();
  resetDesktopKernelForTests();
  localStorage.clear();
  errorSpy?.mockRestore();
  errorSpy = null;
});

describe("Focus Desktop plugin UI slots", () => {
  it("keeps chat.rightRail cleanly collapsed when room has no focus frames and expands on user toggle", async () => {
    const getFocusState = vi.fn().mockResolvedValue(emptyRoomState(1));
    const store = createConnectedStore({ getFocusState });

    render(
      <WorkspaceStoreProvider value={store}>
        <PluginSlot slot="chat.rightRail" context={{ roomId: 1 }} />
      </WorkspaceStoreProvider>,
    );

    const rail = await screen.findByTestId("focus-right-rail");
    expect(rail).toHaveAttribute("data-collapsed", "true");
    await waitFor(() => {
      expect(getFocusState).toHaveBeenCalledWith(1);
    });

    fireEvent.click(screen.getByRole("button", { name: "Expand Focus Stack" }));
    await waitFor(() => {
      expect(screen.getByTestId("focus-right-rail")).toHaveAttribute("data-collapsed", "false");
    });
    expect(screen.getByTestId("focus-explainer")).toHaveTextContent(
      "Focus keeps track of what you're working on in this room.It follows your messages, task plans and anything you pin, so replies stay on track.",
    );
    fireEvent.click(screen.getByRole("button", { name: "New focus frame" }));
    expect(screen.getByRole("textbox", { name: "New focus title" })).toBeInTheDocument();
  });

  it("shows a sign-in notice in an empty Focus while Ember Lite waits for a sign-in, and opens Account", async () => {
    const waiting: FocusRoomStateResponse = { ...emptyRoomState(1), extraction: sampleConfig(true).status };
    const store = createConnectedStore({ getFocusState: vi.fn().mockResolvedValue(waiting) });
    render(
      <WorkspaceStoreProvider value={store}>
        <PluginSlot slot="chat.rightRail" context={{ roomId: 1, forceExpanded: true }} />
      </WorkspaceStoreProvider>,
    );

    const notice = await screen.findByTestId("focus-reading-notice");
    expect(notice).toHaveTextContent("Sign in to turn on automatic Focus via Ember Lite");
    expect(screen.getByTestId("focus-explainer")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Sign in" }));
    expect(store.getState().route).toEqual({ kind: "settings", pane: "account" });
  });

  it("sends another unavailable Built-in AI to its settings, and stays clean once something reads turns", async () => {
    const status = sampleConfig(true).status;
    const custom: FocusRoomStateResponse = {
      ...emptyRoomState(1),
      extraction: { ...status, configuredMode: "custom_endpoint", hint: "Add your model's address to use it" },
    };
    const store = createConnectedStore({ getFocusState: vi.fn().mockResolvedValue(custom) });
    const { unmount } = render(
      <WorkspaceStoreProvider value={store}>
        <PluginSlot slot="chat.rightRail" context={{ roomId: 1, forceExpanded: true }} />
      </WorkspaceStoreProvider>,
    );
    expect(await screen.findByTestId("focus-reading-notice")).toHaveTextContent("Add your model's address to use it");
    fireEvent.click(screen.getByRole("button", { name: "Built-in AI settings" }));
    expect(store.getState().route).toEqual({ kind: "settings", pane: "privacy" });
    expect(sessionStorage.getItem("opensecond:reveal")).toBe("builtin-ai");
    sessionStorage.clear();
    unmount();

    // Signed out of Ember Lite but reading on this device: the normal empty state.
    const local: FocusRoomStateResponse = { ...emptyRoomState(1), extraction: { ...status, mode: "perceive_local" } };
    const getFocusState = vi.fn().mockResolvedValue(local);
    render(
      <WorkspaceStoreProvider value={createConnectedStore({ getFocusState })}>
        <PluginSlot slot="chat.rightRail" context={{ roomId: 1, forceExpanded: true }} />
      </WorkspaceStoreProvider>,
    );
    await waitFor(() => expect(getFocusState).toHaveBeenCalled());
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(screen.getByTestId("focus-explainer")).toBeInTheDocument();
    expect(screen.queryByTestId("focus-reading-notice")).not.toBeInTheDocument();
  });

  it("renders the active frame, progress, steps and paused frames, and updates live on SSE plugin_event", async () => {
    const initial = populatedRoomState(1);
    const updated: FocusRoomStateResponse = {
      ...initial,
      frames: initial.frames.map((f) => (f.id === "hotfix" ? { ...f, progress: 1.0, blockedStepCount: 0, readyStepCount: 0 } : f)),
      steps: initial.steps.map((s) => ({ ...s, status: "done", ready: false, blockedBy: [] })),
      candidates: [],
    };

    const getFocusState = vi.fn().mockResolvedValueOnce(initial).mockResolvedValueOnce(updated);
    const mutateFocusFrame = vi.fn().mockResolvedValue(updated);
    const mutateFocusStep = vi.fn().mockResolvedValue(updated);

    const store = createConnectedStore({ getFocusState, mutateFocusFrame, mutateFocusStep });

    render(
      <WorkspaceStoreProvider value={store}>
        <PluginSlot slot="chat.rightRail" context={{ roomId: 1 }} />
      </WorkspaceStoreProvider>,
    );

    await waitFor(() => {
      expect(screen.getByText("Hotfix Latency Bug")).toBeInTheDocument();
    });

    expect(screen.getByText("50%")).toBeInTheDocument();
    expect(screen.getByText("Patch pool timeout")).toBeInTheDocument();
    expect(screen.getByText("Verify p99 drop")).toBeInTheDocument();
    // Semantic candidates stay out of the rail.
    expect(screen.queryByText("Weekly Budget Review")).not.toBeInTheDocument();
    expect(screen.queryByText(/Candidates/)).not.toBeInTheDocument();
    expect(screen.getByText("Paused")).toBeInTheDocument();

    // Resuming a paused frame activates it.
    fireEvent.click(screen.getByRole("button", { name: "Resume Release v2" }));
    await waitFor(() => {
      expect(mutateFocusFrame).toHaveBeenCalledWith({ roomId: 1, action: "activate", frameId: "rel-v2" });
    });

    // Simulate incoming SSE plugin_event -> triggers live re-fetch and updates progress to 100%.
    const evt: PluginLiveEvent = {
      pluginId: "focus",
      topic: "stack_updated",
      payload: { roomId: 1, activeFrameId: "hotfix" },
      emittedAt: "2026-12-06T12:15:00Z",
    };
    store.getState().applyPluginEvent(evt);

    await waitFor(() => {
      expect(screen.getByText("100%")).toBeInTheDocument();
    });
  });

  it("stays calm (no reading-mode clutter or candidates) with a linked task chip and read-only task steps", async () => {
    const base = populatedRoomState(1);
    const taskState: FocusRoomStateResponse = {
      ...base,
      activeFrameId: "task-42",
      stack: ["task-42"],
      returnStack: [],
      frames: [
        {
          ...base.frames[0]!,
          id: "task-42",
          title: "Quarterly invoice export",
          summary: "Export quarterly invoices as CSV for the accountants.",
          taskId: 42,
          origin: "task",
          progress: 0.5,
          readyStepCount: 1,
          blockedStepCount: 0,
        },
      ],
      steps: [
        { ...base.steps[0]!, id: "task-42-step-1", frameId: "task-42", title: "Write the CSV exporter", status: "done" },
        {
          ...base.steps[1]!,
          id: "task-42-step-2",
          frameId: "task-42",
          title: "Add exporter tests",
          status: "todo",
          ready: true,
          blockedBy: [],
        },
      ],
      edges: [],
      candidates: Array.from({ length: 7 }, (_, i) => ({
        id: `cand-${i}`,
        provisionalTitle: `Semantic suggestion ${i}`,
        keywords: [],
        reinforcements: 1,
        createdAt: 1700000000,
        lastSeenAt: 1700000000,
        confidence: 0.9 - i * 0.05,
        goalSummary: i === 0 ? "Review the onboarding email sequence." : null,
        steps: i === 0 ? ["Audit current emails"] : [],
      })),
      extraction: {
        enabled: true,
        mode: "llm_structured",
        label: "Semantic model",
        perceiveReady: false,
        structuredConfigured: true,
        abstainedTurns: 3,
        lastAbstainReason: "chitchat_ack does not change focus",
      },
    };
    const getFocusState = vi.fn().mockResolvedValue(taskState);
    const mutateFocusStep = vi.fn();
    const store = createConnectedStore({ getFocusState, mutateFocusStep });

    render(
      <WorkspaceStoreProvider value={store}>
        <PluginSlot slot="chat.rightRail" context={{ roomId: 1 }} />
      </WorkspaceStoreProvider>,
    );

    await waitFor(() => {
      expect(screen.getByText("Quarterly invoice export")).toBeInTheDocument();
    });
    expect(screen.queryByTestId("focus-extraction-mode")).not.toBeInTheDocument();
    expect(screen.queryByText("Semantic model")).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Test" })).not.toBeInTheDocument();
    expect(screen.queryByRole("radiogroup")).not.toBeInTheDocument();
    expect(screen.queryByTestId("focus-explainer")).not.toBeInTheDocument();
    expect(screen.getByText("Export quarterly invoices as CSV for the accountants.")).toBeInTheDocument();
    expect(screen.getByText("1/2 steps")).toBeInTheDocument();
    expect(screen.getByText("Steps from T-42 plan")).toBeInTheDocument();

    const step = screen.getByRole("checkbox", { name: "Write the CSV exporter" });
    expect(step).toHaveAttribute("aria-checked", "true");
    expect(step).toBeDisabled();
    expect(screen.queryByRole("textbox", { name: "New step title" })).not.toBeInTheDocument();

    expect(screen.queryByText(/Semantic suggestion/)).not.toBeInTheDocument();
    expect(screen.queryByText("Review the onboarding email sequence.")).not.toBeInTheDocument();

    fireEvent.click(screen.getByText("T-42"));
    expect(roomSidebarStore.getState().open).toBe(true);
    expect(roomSidebarStore.getState().rooms[store.getState().activeRoom]?.activeThreadId).toBe("task:42");
  });

  it("lists return-stack frames first, then other open frames, in one Paused list with no sweep", async () => {
    const base = populatedRoomState(1);
    const frame = (id: string, title: string, status: FocusFrameView["status"]): FocusFrameView => ({
      ...base.frames[1]!,
      id,
      title,
      status,
    });
    const state: FocusRoomStateResponse = {
      ...base,
      frames: [
        base.frames[0]!,
        frame("docs", "Docs refresh", "suspended"),
        frame("old", "Old launch", "completed"),
        frame("gone", "Archived idea", "archived"),
        base.frames[1]!,
      ],
    };
    const store = createConnectedStore({ getFocusState: vi.fn().mockResolvedValue(state) });

    render(
      <WorkspaceStoreProvider value={store}>
        <PluginSlot slot="chat.rightRail" context={{ roomId: 1 }} />
      </WorkspaceStoreProvider>,
    );

    await screen.findByText("Hotfix Latency Bug");
    const resume = screen.getAllByRole("button", { name: /^Resume / }).map((b) => b.getAttribute("aria-label"));
    expect(resume).toEqual(["Resume Release v2", "Resume Docs refresh"]);
    expect(screen.queryByText("Old launch")).not.toBeInTheDocument();
    expect(screen.queryByText("Archived idea")).not.toBeInTheDocument();
    expect(screen.queryByText("Return Stack (1)")).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Clear stale focus items" })).not.toBeInTheDocument();
  });

  it("shows a demo frame with its steps in Preview Mode", async () => {
    const store = createWorkspaceStore({ demoMode: null });
    store.setState({ connectionMode: "preview", plugins: [makeFocusDescriptor(true)], pluginsLoaded: true });
    unbinders.push(bindDesktopKernelLifecycle(store, { emitBoot: false }));

    render(
      <WorkspaceStoreProvider value={store}>
        <PluginSlot slot="chat.rightRail" context={{ roomId: 1 }} />
      </WorkspaceStoreProvider>,
    );

    expect(await screen.findByText("Alpha 14 release notes")).toBeInTheDocument();
    expect(screen.getByText("Pinned")).toBeInTheDocument();
    expect(screen.getByText("2/4 steps")).toBeInTheDocument();
    expect(screen.getByRole("checkbox", { name: "Group by area" })).toHaveAttribute("aria-checked", "true");
  });

  it("shows only Turn on Focus when Focus is off, and turns it on", async () => {
    const base = populatedRoomState(1);
    const off: FocusRoomStateResponse = { ...base, extraction: sampleConfig(false).status };
    const on: FocusRoomStateResponse = { ...base, extraction: sampleConfig(true).status };
    const getFocusState = vi.fn().mockResolvedValueOnce(off).mockResolvedValue(on);
    const setFocusConfig = vi.fn().mockResolvedValue(sampleConfig(true));
    const store = createConnectedStore({ getFocusState, setFocusConfig });

    render(
      <WorkspaceStoreProvider value={store}>
        <PluginSlot slot="chat.rightRail" context={{ roomId: 1, forceExpanded: true }} />
      </WorkspaceStoreProvider>,
    );

    const turnOn = await screen.findByRole("button", { name: "Turn on Focus" });
    expect(screen.queryByText("Hotfix Latency Bug")).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "New focus frame" })).not.toBeInTheDocument();

    fireEvent.click(turnOn);
    await waitFor(() => expect(setFocusConfig).toHaveBeenCalledWith({ enabled: true }));
    expect(await screen.findByText("Hotfix Latency Bug")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Turn on Focus" })).not.toBeInTheDocument();
  });

  it("renders task.badge, command.palette, and settings.panel slots using summary telemetry", async () => {
    const getFocusSummary = vi.fn().mockResolvedValue(sampleSummary());
    const refreshPlugins = vi.fn().mockResolvedValue(undefined);
    const onClose = vi.fn();

    const store = createConnectedStore({ getFocusSummary });
    store.setState({ refreshPlugins });

    render(
      <WorkspaceStoreProvider value={store}>
        <PluginSlot slot="task.badge" inline context={{ taskId: 42 }} />
        <PluginSlot slot="task.badge" inline context={{ taskId: 999 }} />
        <PluginSlot slot="command.palette" context={{ query: "focus", onClose }} />
        <PluginSlot slot="settings.panel" context={{ pane: "connections" }} />
      </WorkspaceStoreProvider>,
    );

    await waitFor(() => {
      expect(screen.getByTestId("focus-task-badge-42")).toHaveTextContent("Active Focus · 65%");
    });
    expect(screen.queryByTestId("focus-task-badge-999")).not.toBeInTheDocument();

    const palette = await screen.findByTestId("focus-command-palette");
    expect(palette).toBeInTheDocument();
    fireEvent.click(await screen.findByText("Jump to Focus: Hotfix Latency Bug"));
    expect(onClose).toHaveBeenCalledTimes(1);

    const settingsCard = await screen.findByTestId("focus-settings-panel");
    expect(settingsCard).toHaveTextContent("Focus Stack & Plan DAG");
    expect(settingsCard).toHaveTextContent("Last route: attach");
    const toggle = await screen.findByRole("switch", { name: "Focus" });
    await waitFor(() => expect(toggle).toHaveAttribute("aria-checked", "true"));
    expect(settingsCard).toHaveTextContent("Using Manual only");
    expect(screen.queryByRole("radiogroup")).not.toBeInTheDocument();
  });

  it("turns Focus off and on from Settings and links to the Built-in AI & Privacy card", async () => {
    const getFocusSummary = vi.fn().mockResolvedValue({
      ...sampleSummary(),
      extraction: { ...sampleConfig().status, mode: "auto_lite", label: "Ember Lite", hint: null },
    });
    const setFocusConfig = vi.fn().mockImplementation(({ enabled }: { enabled: boolean }) => Promise.resolve(sampleConfig(enabled)));
    const store = createConnectedStore({ getFocusSummary, setFocusConfig });
    store.setState({ refreshPlugins: vi.fn().mockResolvedValue(undefined) });

    render(
      <WorkspaceStoreProvider value={store}>
        <PluginSlot slot="settings.panel" context={{ pane: "connections" }} />
      </WorkspaceStoreProvider>,
    );

    const card = await screen.findByTestId("focus-settings-panel");
    const toggle = await screen.findByRole("switch", { name: "Focus" });
    await waitFor(() => expect(card).toHaveTextContent("Using Ember Lite"));

    fireEvent.click(toggle);
    await waitFor(() => expect(setFocusConfig).toHaveBeenCalledWith({ enabled: false }));
    await waitFor(() => expect(toggle).toHaveAttribute("aria-checked", "false"));
    expect(card).not.toHaveTextContent("Using");

    fireEvent.click(toggle);
    await waitFor(() => expect(setFocusConfig).toHaveBeenLastCalledWith({ enabled: true }));
    await waitFor(() => expect(toggle).toHaveAttribute("aria-checked", "true"));
    expect(screen.getByTestId("focus-status-hint")).toHaveTextContent("Sign in to use Ember Lite");

    fireEvent.click(screen.getByRole("button", { name: "Uses Built-in AI & Privacy settings →" }));
    expect(store.getState().route).toEqual({ kind: "settings", pane: "privacy" });
    expect(sessionStorage.getItem("opensecond:reveal")).toBe("builtin-ai");
    sessionStorage.clear();
  });

  it("isolates a throwing Focus slot inside PluginErrorBoundary without crashing the host shell", async () => {
    clearPluginSlotRegistry();
    desktopKernel.registerSlot("focus", "focus-stack-rail", () =>
      Promise.resolve({
        default: () => {
          throw new Error("Simulated Focus panel failure");
        },
      }),
    );

    const store = createConnectedStore({ getFocusState: vi.fn().mockResolvedValue(emptyRoomState(1)) });

    render(
      <WorkspaceStoreProvider value={store}>
        <div data-testid="chat-shell-ok">Chat Shell Alive</div>
        <PluginSlot slot="chat.rightRail" context={{ roomId: 1 }} />
      </WorkspaceStoreProvider>,
    );

    await waitFor(() => {
      expect(screen.getByTestId("plugin-slot-error-focus-focus-stack-rail")).toBeInTheDocument();
    });
    expect(screen.getByTestId("chat-shell-ok")).toBeInTheDocument();
  });

  it("hides Focus right rail in ChatRoomView behind the persisted opt-in toggle and applies scroll bounds", async () => {
    const getFocusState = vi.fn().mockResolvedValue(populatedRoomState(1));
    const store = createConnectedStore({ getFocusState });

    render(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <div className="flex h-[600px]">
              <ChatRoomView roomId={1} isMac={false} onOpenExternal={vi.fn()} />
            </div>
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );

    expect(screen.queryByTestId("focus-right-rail")).not.toBeInTheDocument();

    act(() => setFocusOpen(true));
    expect(localStorage.getItem("opensecond:chat-focus-inspector")).toBe("true");

    const rail = await screen.findByTestId("focus-right-rail");
    expect(rail).toHaveAttribute("data-collapsed", "false");
    expect(rail.style.height).toBe("100%");
    expect(rail.style.minHeight).toBe("0");
    expect(rail.style.overflowY).toBe("auto");
    expect(rail.parentElement?.className).toContain("h-full");
    expect(rail.parentElement?.className).toContain("min-h-0");
    expect(rail.parentElement?.className).toContain("overflow-hidden");
  });
});
