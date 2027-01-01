// License: PolyForm-Noncommercial-1.0.0

import { cleanup, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { parseDeepLink } from "@/app/routes.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { ChatRoomView } from "@/features/chat/ChatRoomView.tsx";
import { MessageBlocks } from "@/features/chat/MessageBlocks.tsx";
import { MessageBubble } from "@/features/chat/MessageBubble.tsx";
import { UnifiedSidebar } from "@/features/shell/UnifiedSidebar.tsx";
import { PluginRouteView } from "@/plugins/PluginRouteView.tsx";
import { PluginSlot } from "@/plugins/PluginSlot.tsx";
import { HOST_MESSAGE_BLOCKS_TOKEN, createDesktopKernel, resetDesktopKernelForTests } from "@/plugins/kernel.ts";
import { setDesktopKernel } from "@/plugins/kernelRef.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { TASKS_ROUTE_IDS, isTasksPluginEnabled } from "./tasksRouteIds.ts";

afterEach(() => {
  cleanup();
  resetDesktopKernelForTests();
  vi.restoreAllMocks();
});

describe("Tasks Desktop lazy host adapter", () => {
  it("registers tasks lazily without activating on boot and resolves all deep-link aliases via ClientKernel", () => {
    const kernel = resetDesktopKernelForTests();
    const record = kernel.listPlugins().find((entry) => entry.manifest.id === "tasks");
    expect(record).toBeDefined();
    expect(record?.enabled).toBe(true);
    expect(record?.activated).toBe(false);
    expect(isTasksPluginEnabled()).toBe(true);

    expect(parseDeepLink("opensecond://task/42")).toEqual({
      route: { kind: "extension", routeId: TASKS_ROUTE_IDS.taskDetail, params: { taskId: "42" } },
    });
    expect(parseDeepLink("opensecond://tasks")).toEqual({
      route: { kind: "extension", routeId: TASKS_ROUTE_IDS.tasks },
    });
    expect(parseDeepLink("opensecond://tasks/today")).toEqual({
      route: { kind: "extension", routeId: TASKS_ROUTE_IDS.tasks, params: { viewId: "today" } },
    });
    expect(parseDeepLink("opensecond://needs")).toEqual({
      route: { kind: "extension", routeId: TASKS_ROUTE_IDS.needsYou },
    });
    expect(parseDeepLink("opensecond://waiting")).toEqual({
      route: { kind: "extension", routeId: TASKS_ROUTE_IDS.needsYou },
    });
    expect(parseDeepLink("opensecond://projects")).toEqual({
      route: { kind: "extension", routeId: TASKS_ROUTE_IDS.projects },
    });
    expect(parseDeepLink("opensecond://project/7")).toEqual({
      route: { kind: "extension", routeId: TASKS_ROUTE_IDS.projectDetail, params: { projectId: "7" } },
    });
    expect(parseDeepLink("opensecond://goals")).toEqual({
      route: { kind: "extension", routeId: TASKS_ROUTE_IDS.goals },
    });
    expect(parseDeepLink("opensecond://goal/3")).toEqual({
      route: { kind: "extension", routeId: TASKS_ROUTE_IDS.goalDetail, params: { goalId: "3" } },
    });
    expect(parseDeepLink("opensecond://report")).toEqual({
      route: { kind: "extension", routeId: TASKS_ROUTE_IDS.weekly },
    });
    expect(parseDeepLink("opensecond://weekly")).toEqual({
      route: { kind: "extension", routeId: TASKS_ROUTE_IDS.weekly },
    });
    expect(parseDeepLink("opensecond://session/r-9")).toEqual({
      route: { kind: "extension", routeId: TASKS_ROUTE_IDS.session, params: { sessionId: "r-9" } },
    });
    expect(parseDeepLink("opensecond://sessions")).toEqual({
      route: { kind: "extension", routeId: TASKS_ROUTE_IDS.tasks },
    });
    expect(parseDeepLink("opensecond://with-agent")).toEqual({
      route: { kind: "extension", routeId: TASKS_ROUTE_IDS.tasks },
    });
    expect(parseDeepLink("opensecond://my-tasks")).toEqual({
      route: { kind: "extension", routeId: TASKS_ROUTE_IDS.tasks },
    });
  });

  it("lazily activates @opensecond/ext-tasks/desktop on route visit and wires routes, slots, decorators, and message blocks", async () => {
    const store = createWorkspaceStore({ demoMode: null });
    const kernel = resetDesktopKernelForTests({ services: { store } });

    render(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <PluginRouteView routeId={TASKS_ROUTE_IDS.tasks} />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );

    expect(await screen.findByTestId("tasks-page")).toBeInTheDocument();
    expect(kernel.isPluginActivated("tasks")).toBe(true);
    expect(kernel.resolveRoomViewOverrides().some((e) => e.pluginId === "tasks")).toBe(true);
    expect(kernel.resolveAvatarDecorators().some((e) => e.pluginId === "tasks")).toBe(true);
    expect(kernel.resolveMessageDecorators().some((e) => e.pluginId === "tasks")).toBe(true);

    const blocks = kernel.getService(HOST_MESSAGE_BLOCKS_TOKEN);
    expect(blocks?.has("issue_card")).toBe(true);
    expect(blocks?.has("issue_list")).toBe(true);
    expect(blocks?.has("issue_duplicate")).toBe(true);
    expect(blocks?.has("how_tasks_work")).toBe(true);
    store.getState().dispose();
  });

  it("renders zero task chrome and zero errors across Core shell when the tasks plugin is disabled", async () => {
    const store = createWorkspaceStore({ demoMode: null });
    const kernel = createDesktopKernel({ services: { store } });
    setDesktopKernel(kernel);

    // Activate first, then disable to prove dynamic disablement cleanly suppresses all surfaces.
    await kernel.activatePlugin("tasks");
    expect(kernel.disablePlugin("tasks")).toBe(true);
    expect(isTasksPluginEnabled()).toBe(false);

    // Deep-link aliases stop resolving when disabled.
    expect(parseDeepLink("opensecond://tasks")).toBeNull();
    expect(parseDeepLink("opensecond://needs")).toBeNull();
    expect(parseDeepLink("opensecond://goals")).toBeNull();

    // Kernel contributions & slots return empty for tasks.
    expect(kernel.resolveRoomViewOverrides().filter((e) => e.pluginId === "tasks")).toEqual([]);
    expect(kernel.resolveAvatarDecorators().filter((e) => e.pluginId === "tasks")).toEqual([]);
    expect(kernel.resolveMessageDecorators().filter((e) => e.pluginId === "tasks")).toEqual([]);

    render(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <UnifiedSidebar isMac={false} />
            <ChatRoomView roomId={1} isMac={false} onOpenExternal={vi.fn()} />
            <PluginSlot slot="sidebar_section" />
            <PluginSlot slot="settings_panel" />
            <PluginRouteView routeId={TASKS_ROUTE_IDS.tasks} />
            <MessageBlocks
              roomId={1}
              onNavigate={vi.fn()}
              onOpenExternal={vi.fn()}
              blocks={[
                {
                  kind: "how_tasks_work",
                  payload: { pillars: [{ title: "Test", summary: "Summary" }] },
                },
              ]}
            />
            <MessageBubble
              message={{
                id: 501,
                mine: false,
                text: "Normal assistant reply",
                time: "10:00",
                at: "2026-12-20T10:00:00Z",
                proposals: [
                  {
                    id: 1,
                    kind: "task",
                    title: "Proposed work",
                    summary: "Should not render when tasks disabled",
                    state: "proposed",
                  },
                ],
              }}
              roomId={1}
              authorLabel="OpenSecond"
              isPinned={false}
              isHighlighted={false}
              onReply={vi.fn()}
              onJumpToMessage={vi.fn()}
              onPinToggle={vi.fn().mockResolvedValue(undefined)}
              onOpenReport={vi.fn()}
              onOpenTrace={vi.fn()}
              onNavigate={vi.fn()}
              onOpenExternal={vi.fn()}
            />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );

    await waitFor(() => {
      expect(screen.getByTestId("plugin-route-unavailable")).toBeInTheDocument();
    });
    expect(screen.queryByTestId("tasks-sidebar-slot")).not.toBeInTheDocument();
    expect(screen.queryByTestId("tasks-settings-panel")).not.toBeInTheDocument();
    expect(screen.queryByTestId("tasks-page")).not.toBeInTheDocument();
    expect(screen.queryByTestId("message-block-how-tasks-work")).not.toBeInTheDocument();
    expect(screen.queryByText("Proposed work")).not.toBeInTheDocument();
    expect(screen.getByText("Normal assistant reply")).toBeInTheDocument();
    store.getState().dispose();
  });
});
