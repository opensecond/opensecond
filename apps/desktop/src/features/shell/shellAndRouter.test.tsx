import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { App } from "@/app/App.tsx";
import { parseDeepLink, PHASE_ROUTE_META, routeKey, routeTitle, type DesktopRoute } from "@/app/routes.ts";
import { WorkspaceShell } from "@/app/WorkspaceShell.tsx";
import { builtInTheme, ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { enableAgentsPluginForTest } from "@/plugins/agents/enableAgentsForTest.ts";
import { BROWSER_PAGE_ROUTE_ID } from "@/plugins/browser/index.ts";
import { CALENDAR_PAGE_ROUTE_ID } from "@/plugins/calendar/index.ts";
import { DIARY_PAGE_ROUTE_ID, DIARY_QUICK_NOTE_ROUTE_ID } from "@/plugins/diary/index.ts";
import { desktopKernel, resetDesktopKernelForTests } from "@/plugins/kernel.ts";
import { LAB_PAGE_ROUTE_ID } from "@/plugins/lab/index.ts";
import { MEMORY_PAGE_ROUTE_ID } from "@/plugins/memory/index.ts";
import { ONBOARDING_PAGE_ROUTE_ID } from "@/plugins/onboarding/index.ts";
import { TASKS_ROUTE_IDS } from "@/plugins/tasks/tasksRouteIds.ts";
import { resetTasksState, tasksStateStore } from "@/plugins/tasks/tasksStateStore.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore, readSidebarOpen } from "@/state/workspaceStore.ts";
import { CANVAS_SHARE_DEFAULT, CANVAS_SHARE_MAX, CANVAS_SHARE_MIN, clampCanvasShare } from "@/features/chat/ReportSplitPane.tsx";
import { agentSubtitle, foldedRooms, listSidebarRooms, openRooms, splitAgentRooms } from "./sidebarRooms.ts";
import { SpotlightDialog } from "./SpotlightDialog.tsx";
import { collectSystemHealthIssues, SystemHealthPopover } from "./SystemHealthPopover.tsx";
import type { AgentRow, RoomRow } from "@/api/types.ts";

afterEach(() => {
  cleanup();
  localStorage.clear();
  resetTasksState();
  resetDesktopKernelForTests();
});

describe("Desktop router & opensecond:// deep links", () => {
  it("defines route metadata and stable keys across Core workspace pages and extension routes", () => {
    void desktopKernel;
    expect(Object.keys(PHASE_ROUTE_META).length).toBeGreaterThanOrEqual(20);
    expect(routeKey({ kind: "room", roomId: 2 })).toBe("room:2");
    expect(routeKey({ kind: "extension", routeId: TASKS_ROUTE_IDS.taskDetail, params: { taskId: "42" } })).toBe(
      "extension:tasks.detail:taskId=42",
    );
    expect(routeKey({ kind: "settings", pane: "appearance" })).toBe("settings:appearance");
    expect(routeTitle({ kind: "extension", routeId: TASKS_ROUTE_IDS.needsYou }, null)).toBe("Needs You");
    expect(routeTitle({ kind: "extension", routeId: TASKS_ROUTE_IDS.tasks }, null)).toBe("Tasks");
    expect(routeTitle({ kind: "extension", routeId: BROWSER_PAGE_ROUTE_ID }, null)).toBe("Live Browser");
    expect(routeTitle({ kind: "extension", routeId: CALENDAR_PAGE_ROUTE_ID }, null)).toBe("Calendar");
    expect(routeTitle({ kind: "extension", routeId: DIARY_PAGE_ROUTE_ID }, null)).toBe("Diary");
    expect(routeTitle({ kind: "extension", routeId: DIARY_QUICK_NOTE_ROUTE_ID }, null)).toBe("Quick Note");
    expect(routeTitle({ kind: "extension", routeId: LAB_PAGE_ROUTE_ID }, null)).toBe("Lab");
    expect(routeTitle({ kind: "extension", routeId: MEMORY_PAGE_ROUTE_ID }, null)).toBe("Memory");
    expect(routeTitle({ kind: "extension", routeId: ONBOARDING_PAGE_ROUTE_ID }, null)).toBe("Setup Wizard");
  });

  it("parses deep links across Core routes and delegates extension aliases via ClientKernel", () => {
    resetDesktopKernelForTests();
    expect(parseDeepLink("opensecond://browser")).toEqual({
      route: { kind: "extension", routeId: BROWSER_PAGE_ROUTE_ID },
    });
    expect(parseDeepLink("opensecond://calendar")).toEqual({
      route: { kind: "extension", routeId: CALENDAR_PAGE_ROUTE_ID },
    });
    expect(parseDeepLink("opensecond://diary")).toEqual({
      route: { kind: "extension", routeId: DIARY_PAGE_ROUTE_ID },
    });
    expect(parseDeepLink("opensecond://note")).toEqual({
      route: { kind: "extension", routeId: DIARY_QUICK_NOTE_ROUTE_ID },
    });
    expect(parseDeepLink("opensecond://lab")).toEqual({
      route: { kind: "extension", routeId: LAB_PAGE_ROUTE_ID },
    });
    expect(parseDeepLink("opensecond://memory")).toEqual({
      route: { kind: "extension", routeId: MEMORY_PAGE_ROUTE_ID },
    });
    expect(parseDeepLink("opensecond://onboarding")).toEqual({
      route: { kind: "extension", routeId: ONBOARDING_PAGE_ROUTE_ID },
    });
    expect(parseDeepLink("opensecond://setup")).toEqual({
      route: { kind: "extension", routeId: ONBOARDING_PAGE_ROUTE_ID },
    });
    expect(parseDeepLink("opensecond://chat?room=3&text=hello%20world")).toEqual({
      route: { kind: "room", roomId: 3 },
      draftText: "hello world",
    });
    expect(parseDeepLink("opensecond://task/42")).toEqual({
      route: { kind: "extension", routeId: TASKS_ROUTE_IDS.taskDetail, params: { taskId: "42" } },
    });
    expect(parseDeepLink("opensecond://approval/9")).toEqual({ route: { kind: "approval", approvalId: 9 } });
    expect(parseDeepLink("opensecond://sessions")).toEqual({
      route: { kind: "extension", routeId: TASKS_ROUTE_IDS.tasks },
    });
    expect(parseDeepLink("opensecond://session/r-1")).toEqual({
      route: { kind: "extension", routeId: TASKS_ROUTE_IDS.session, params: { sessionId: "r-1" } },
    });
    expect(parseDeepLink("opensecond://dark")).toEqual({ route: { kind: "room", roomId: 1 } });
    expect(parseDeepLink("opensecond://with-agent")).toEqual({
      route: { kind: "extension", routeId: TASKS_ROUTE_IDS.tasks },
    });
    expect(parseDeepLink("opensecond://my-tasks")).toEqual({
      route: { kind: "extension", routeId: TASKS_ROUTE_IDS.tasks },
    });
    expect(parseDeepLink("opensecond://tasks?owner=assistant")).toEqual({
      route: { kind: "extension", routeId: TASKS_ROUTE_IDS.tasks, params: { owner: "assistant" } },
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
    expect(parseDeepLink("opensecond://project/10")).toEqual({
      route: { kind: "extension", routeId: TASKS_ROUTE_IDS.projectDetail, params: { projectId: "10" } },
    });
    expect(parseDeepLink("opensecond://goals")).toEqual({
      route: { kind: "extension", routeId: TASKS_ROUTE_IDS.goals },
    });
    expect(parseDeepLink("opensecond://goal/2")).toEqual({
      route: { kind: "extension", routeId: TASKS_ROUTE_IDS.goalDetail, params: { goalId: "2" } },
    });
    expect(parseDeepLink("opensecond://report")).toEqual({
      route: { kind: "extension", routeId: TASKS_ROUTE_IDS.weekly },
    });
    expect(parseDeepLink("opensecond://weekly")).toEqual({
      route: { kind: "extension", routeId: TASKS_ROUTE_IDS.weekly },
    });
    expect(parseDeepLink("https://opensecond.ai")).toBeNull();
  });
});

describe("SpotlightDialog & WorkspaceShell navigation", () => {
  it("filters items and executes selected route via keyboard ArrowDown + Enter", () => {
    const store = createWorkspaceStore({ demoMode: "spotlight" });
    render(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <SpotlightDialog isMac={false} />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );

    const dialog = screen.getByTestId("spotlight-dialog");
    const input = screen.getByLabelText("Search channels, commands, tasks, projects, and views");
    fireEvent.change(input, { target: { value: "Design System" } });
    fireEvent.keyDown(dialog, { key: "Enter" });

    expect(store.getState().spotlightOpen).toBe(false);
    expect(store.getState().activeRoom).toBe(3);
  });

  it("finds the panes that left the sidebar in Spotlight and opens each straight in Settings", async () => {
    await enableAgentsPluginForTest();
    const cases: Array<[string, string]> = [
      ["Activity & scheduled", "activity"],
      ["Devices pairing", "devices"],
      ["Teammates & approvals", "agents"],
      ["Memory about you", "aboutYou"],
      ["Connections", "connections"],
    ];
    for (const [query, pane] of cases) {
      const store = createWorkspaceStore({ demoMode: "spotlight" });
      render(
        <ThemeProvider>
          <ToastProvider>
            <WorkspaceStoreProvider value={store}>
              <SpotlightDialog isMac={false} />
            </WorkspaceStoreProvider>
          </ToastProvider>
        </ThemeProvider>,
      );
      fireEvent.change(screen.getByLabelText("Search channels, commands, tasks, projects, and views"), { target: { value: query } });
      fireEvent.keyDown(screen.getByTestId("spotlight-dialog"), { key: "Enter" });
      expect(store.getState().route).toEqual({ kind: "settings", pane });
      cleanup();
    }
  });

  it("keeps the Weekly Report and Goals in Spotlight now they are out of the sidebar", () => {
    const cases: Array<[string, DesktopRoute]> = [
      ["Weekly Report", { kind: "extension", routeId: TASKS_ROUTE_IDS.weekly }],
      ["Goals ultimate concern", { kind: "extension", routeId: TASKS_ROUTE_IDS.goals }],
    ];
    for (const [query, route] of cases) {
      const store = createWorkspaceStore({ demoMode: "spotlight" });
      render(
        <ThemeProvider>
          <ToastProvider>
            <WorkspaceStoreProvider value={store}>
              <SpotlightDialog isMac={false} />
            </WorkspaceStoreProvider>
          </ToastProvider>
        </ThemeProvider>,
      );
      fireEvent.change(screen.getByLabelText("Search channels, commands, tasks, projects, and views"), { target: { value: query } });
      fireEvent.keyDown(screen.getByTestId("spotlight-dialog"), { key: "Enter" });
      expect(store.getState().route).toEqual(route);
      cleanup();
    }
  });

  it("navigates sidebar triage routes, maintains history, and goes back cleanly", async () => {
    const store = createWorkspaceStore({ demoMode: null });
    render(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <WorkspaceShell
              isMac={false}
              onStartHut={() => Promise.reject(new Error("unused"))}
              onStopHut={() => Promise.reject(new Error("unused"))}
              onMintLocalPairCode={() => Promise.reject(new Error("unused"))}
              onSaveSession={() => Promise.resolve()}
              onOpenExternal={vi.fn()}
              onSyncServerTheme={vi.fn()}
            />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );

    // An assistant the person never named is "OpenSecond", pinned first; there is no Needs you entry, and what waits for
    // your yes is a warm dot on the assistant's row that opens it.
    expect(screen.getByTestId("sidebar-row-1")).toHaveTextContent("OpenSecond");
    expect(screen.queryByTestId("sidebar-nav-with-agent")).not.toBeInTheDocument();
    expect(screen.queryByTestId("sidebar-nav-needs")).not.toBeInTheDocument();

    fireEvent.click(screen.getByTestId("sidebar-row-1-waiting"));
    expect(store.getState().route).toEqual({ kind: "extension", routeId: TASKS_ROUTE_IDS.needsYou });
    expect(await screen.findByTestId("needs-you-page")).toBeInTheDocument();

    store.getState().goBack();
    expect(store.getState().route).toEqual({ kind: "room", roomId: 1 });

    // Show all sidebar sections does not bring back Tasks, Notes, Review, With Ember, Approvals or Goals.
    store.getState().setShowAllSidebarSections(true);
    expect(screen.queryByTestId("sidebar-nav-tasks")).not.toBeInTheDocument();
    expect(screen.queryByTestId("sidebar-nav-diary")).not.toBeInTheDocument();
    expect(screen.queryByTestId("sidebar-nav-review")).not.toBeInTheDocument();
    expect(screen.queryByTestId("sidebar-nav-with-agent")).not.toBeInTheDocument();
    expect(screen.queryByTestId("sidebar-nav-approvals")).not.toBeInTheDocument();
    // Underlying routes remain reachable directly via extension routes.
    store.getState().navigate({ kind: "extension", routeId: TASKS_ROUTE_IDS.tasks });
    expect(store.getState().route).toEqual({ kind: "extension", routeId: TASKS_ROUTE_IDS.tasks });
    expect(await screen.findByTestId("tasks-page")).toBeInTheDocument();
    // Every section is out, and none of them offers the Dark room.
    expect(screen.queryByText(/Dark Room/i)).not.toBeInTheDocument();
    localStorage.clear();
  });

  it("caps empty-query Spotlight to Top-8 plain commands and gates Design System Gallery behind devToolsEnabled", () => {
    const storeHidden = createWorkspaceStore({ demoMode: "spotlight" });
    render(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={storeHidden}>
            <SpotlightDialog isMac={false} />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );
    expect(screen.queryByText("Open Design System Gallery")).not.toBeInTheDocument();
    expect(screen.getByText("8 shown")).toBeInTheDocument();
    expect(screen.getByText("New Task")).toBeInTheDocument();
    const search = screen.getByLabelText("Search channels, commands, tasks, projects, and views");
    fireEvent.change(search, { target: { value: "dark" } });
    expect(screen.queryByText(/Dark Room/i)).not.toBeInTheDocument();
    fireEvent.change(search, { target: { value: "" } });
    fireEvent.click(screen.getByText("Run on Device"));
    expect(tasksStateStore.getState().taskLauncher).toEqual({ mode: "run" });
    expect(screen.queryByText(/New Session/i)).not.toBeInTheDocument();
    cleanup();

    const storeShown = createWorkspaceStore({ demoMode: "spotlight" });
    render(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={storeShown}>
            <SpotlightDialog isMac={false} devToolsEnabled />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );
    expect(screen.getByText("Open Design System Gallery")).toBeInTheDocument();
    cleanup();

    const storeLive = createWorkspaceStore({ demoMode: null });
    storeLive.setState({ connectionMode: "live", activeUrl: "http://127.0.0.1:44141" });
    render(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={storeLive}>
            <WorkspaceShell
              isMac={false}
              onStartHut={() => Promise.reject(new Error("unused"))}
              onStopHut={() => Promise.reject(new Error("unused"))}
              onMintLocalPairCode={() => Promise.reject(new Error("unused"))}
              onSaveSession={() => Promise.resolve()}
              onOpenExternal={vi.fn()}
              onSyncServerTheme={vi.fn()}
            />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );
    const shell = screen.getByTestId("workspace-shell");
    expect(shell).toHaveAttribute("data-connection-mode", "live");
    expect(screen.queryByText("SSE v3 Live")).not.toBeInTheDocument();
    expect(screen.queryByText("Shell Preview")).not.toBeInTheDocument();
    expect(screen.queryByText("Server Link")).not.toBeInTheDocument();
    expect(screen.queryByText("http://127.0.0.1:44141")).not.toBeInTheDocument();
    expect(screen.queryByText("Design System Gallery")).not.toBeInTheDocument();
    expect(screen.queryByText("Offline")).not.toBeInTheDocument();
  });
});

describe("Sidebar rooms & shell health", () => {
  it("splits external agent rooms from regular project rooms and handles open/folded/thread rooms", () => {
    const rooms: RoomRow[] = [
      { id: 1, name: "OpenSecond", unread: 0, needs: 0, busy: false, active: true },
      { id: 2, name: "Desktop Shell", unread: 0, needs: 0, busy: false, active: true, project: 10 },
      { id: 3, name: "Paused Project", unread: 0, needs: 0, busy: false, active: false, status: "paused", project: 11 },
      { id: 4, name: "Archived Project", unread: 0, needs: 0, busy: false, active: false, status: "archived", project: 12 },
      { id: 5, name: "Task Thread", unread: 0, needs: 0, busy: false, active: true, project: 10, task: 99 },
      { id: 9, name: "Support Room", unread: 3, needs: 1, busy: false, active: true },
    ];
    const agents: AgentRow[] = [
      { id: "main", name: "Ember", principal: "owner", room: 1, enabled: true, pendingApprovals: 0 },
      { id: "support-bot", name: "Support Bot", principal: "Support Team", room: 9, enabled: true, pendingApprovals: 0 },
      { id: "ops-helper", name: "Ops Helper", principal: "Ops Team", room: 10, enabled: false, pendingApprovals: 0 },
    ];

    const split = splitAgentRooms(rooms, agents);
    expect(split.rooms.map((r) => r.id)).toEqual([1, 2, 3, 4]);
    expect(split.agents.map((a) => ({ id: a.agent.id, roomId: a.room.id, name: a.room.name }))).toEqual([
      { id: "support-bot", roomId: 9, name: "Support Bot" },
      { id: "ops-helper", roomId: 10, name: "Ops Helper" },
    ]);

    expect(openRooms(split.rooms).map((r) => r.id)).toEqual([1, 2]);
    expect(foldedRooms(split.rooms).map((r) => r.id)).toEqual([3]);

    const partitioned = listSidebarRooms(rooms, agents);
    expect(partitioned.mainRoom?.id).toBe(1);
    expect(partitioned.regularRooms.map((r) => r.id)).toEqual([2, 3]);
    expect(partitioned.agentRooms).toHaveLength(2);

    const withDirect = [...rooms, { id: 12, name: "Headless DM", unread: 0, needs: 0, busy: false, active: true, kind: "direct" as const }];
    expect(openRooms(withDirect).map((r) => r.id)).not.toContain(12);
    expect(listSidebarRooms(withDirect, agents).regularRooms.map((r) => r.id)).not.toContain(12);

    expect(agentSubtitle(agents[1]!, split.agents[0]!.room)).toBe("Works for Support Team");
    expect(agentSubtitle(agents[2]!, split.agents[1]!.room)).toBe("Works for Ops Team · Off");
    expect(agentSubtitle(agents[1]!, { ...split.agents[0]!.room, busy: true, doing: "Triaging inbox" })).toBe("Triaging inbox");
  });

  it("toggles the sidebar with both Ctrl+\\ and fallback Ctrl+B", async () => {
    window.history.replaceState({}, "", "/?demo=preview&route=needs");
    render(<App />);
    const shell = await screen.findByTestId("workspace-shell");
    const initial = shell.getAttribute("data-sidebar");
    fireEvent.keyDown(window, { key: "\\", code: "Backslash", ctrlKey: true });
    await waitFor(() => expect(shell.getAttribute("data-sidebar")).not.toBe(initial));
    fireEvent.keyDown(window, { key: "b", code: "KeyB", ctrlKey: true });
    await waitFor(() => expect(shell.getAttribute("data-sidebar")).toBe(initial));
    window.history.replaceState({}, "", "/");
  });

  it("aggregates System Health issues across Machines, Activity, and Connections and navigates in 1 click", async () => {
    const emptyIssues = collectSystemHealthIssues({ state: null, machines: [], environments: null, jobs: [] });
    expect(emptyIssues).toEqual([]);

    let machineState: "ok" | "offline" = "offline";
    let envChecks = 0;

    const fetchImpl: typeof fetch = (input) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      const pathname = new URL(url).pathname;

      if (pathname === "/api/state") {
        return Promise.resolve(
          new Response(
            JSON.stringify({
              room: 1,
              rooms: [{ id: 1, name: "OpenSecond", active: true, unread: 0, needs: 0, busy: false }],
              on: true,
              busy: false,
              chat: [],
              earlier: false,
              usage: [{ id: "acct-1", name: "Work Account", loggedIn: false, used5h: 10, used7d: 20 }],
            }),
            { status: 200, headers: { "Content-Type": "application/json" } },
          ),
        );
      }
      if (pathname === "/api/theme") {
        return Promise.resolve(
          new Response(JSON.stringify(builtInTheme), { status: 200, headers: { "Content-Type": "application/json" } }),
        );
      }
      if (pathname === "/api/machines") {
        return Promise.resolve(
          new Response(
            JSON.stringify({
              at: new Date().toISOString(),
              machines:
                machineState === "offline"
                  ? [
                      {
                        id: "build-box",
                        name: "Archive Node",
                        state: "offline",
                        status: "Asleep",
                        placeable: false,
                        skipWhy: "No heartbeat",
                      },
                    ]
                  : [{ id: "build-box", name: "Archive Node", state: "ok", status: "ok", placeable: true }],
            }),
            { status: 200, headers: { "Content-Type": "application/json" } },
          ),
        );
      }
      if (pathname === "/api/jobs") {
        return Promise.resolve(
          new Response(
            JSON.stringify({
              at: new Date().toISOString(),
              jobs:
                machineState === "offline"
                  ? [
                      {
                        id: "job-fail-1",
                        name: "nightly-index",
                        title: "Nightly index",
                        state: "failed",
                        exit: "exit 1",
                        ports: [],
                        stop: false,
                        clear: true,
                      },
                    ]
                  : [],
            }),
            { status: 200, headers: { "Content-Type": "application/json" } },
          ),
        );
      }
      if (pathname === "/api/environments") {
        envChecks += 1;
        return Promise.resolve(
          new Response(
            JSON.stringify({
              at: new Date().toISOString(),
              summary: { ok: machineState === "offline" ? 0 : 1, warn: 0, down: machineState === "offline" ? 1 : 0 },
              groups: [
                {
                  id: "connections",
                  title: "Apps",
                  items: [
                    {
                      id: "gmail",
                      group: "connections",
                      name: "Gmail",
                      icon: "mail",
                      tint: "orange",
                      state: machineState === "offline" ? "down" : "ok",
                      status: machineState === "offline" ? "Token expired" : "Connected",
                      detail: "Inbox sync",
                      error: machineState === "offline" ? "OAuth refresh failed" : undefined,
                      facts: [],
                      lists: [],
                      actions: [{ id: "check", label: "Check now" }],
                    },
                  ],
                },
              ],
            }),
            { status: 200, headers: { "Content-Type": "application/json" } },
          ),
        );
      }
      return Promise.resolve(new Response(JSON.stringify({}), { status: 200, headers: { "Content-Type": "application/json" } }));
    };

    const store = createWorkspaceStore({ fetchImpl });
    await store.getState().connect({ primaryUrl: "http://127.0.0.1:18990", accessToken: "tok" });

    render(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <SystemHealthPopover />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );

    const trigger = await screen.findByTestId("system-health-trigger");
    await waitFor(() => {
      expect(trigger).toHaveTextContent("4 issues");
    });

    fireEvent.click(trigger);
    const popover = await screen.findByTestId("system-health-popover");
    expect(within(popover).getByTestId("health-group-machines")).toHaveTextContent("Archive Node");
    expect(within(popover).getByTestId("health-group-activity")).toHaveTextContent("Nightly index");
    expect(within(popover).getByTestId("health-group-connections")).toHaveTextContent("Gmail");
    expect(within(popover).getByTestId("health-group-connections")).toHaveTextContent("Work Account");

    // 1-click jump to Connection Diagnostics
    fireEvent.click(within(popover).getByTestId("health-issue-env:gmail"));
    expect(store.getState().route).toEqual({ kind: "environment", environmentId: "gmail" });

    // Re-open, trigger Check now after recovery -> calm healthy dot
    machineState = "ok";
    store.setState((s) => ({
      ...s,
      state: s.state ? { ...s.state, usage: [{ id: "acct-1", name: "Work Account", loggedIn: true, used5h: 10, used7d: 20 }] } : s.state,
    }));
    const prevChecks = envChecks;
    fireEvent.click(screen.getByTestId("system-health-trigger"));
    fireEvent.click(await screen.findByTestId("system-health-check-now"));
    await waitFor(() => expect(envChecks).toBeGreaterThan(prevChecks));
    await waitFor(() => {
      expect(screen.getByTestId("system-health-trigger")).toHaveAttribute("aria-label", "System Health: All systems healthy");
    });

    store.getState().dispose();
  });
});

function renderShell(store: ReturnType<typeof createWorkspaceStore>) {
  return render(
    <ThemeProvider>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>
          <WorkspaceShell
            isMac={false}
            onStartHut={() => Promise.reject(new Error("unused"))}
            onStopHut={() => Promise.reject(new Error("unused"))}
            onMintLocalPairCode={() => Promise.reject(new Error("unused"))}
            onSaveSession={() => Promise.resolve()}
            onOpenExternal={vi.fn()}
            onSyncServerTheme={vi.fn()}
          />
        </WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
}

describe("Quiet shell geometry", () => {
  it("opens the sidebar by default on wide windows and as a rail below 1024px unless a choice was stored", () => {
    const width = window.innerWidth;
    try {
      Object.defineProperty(window, "innerWidth", { configurable: true, value: 900 });
      expect(readSidebarOpen()).toBe(false);
      Object.defineProperty(window, "innerWidth", { configurable: true, value: 1440 });
      expect(readSidebarOpen()).toBe(true);
      localStorage.setItem("opensecond:sidebar-open", "false");
      expect(readSidebarOpen()).toBe(false);
    } finally {
      Object.defineProperty(window, "innerWidth", { configurable: true, value: width });
    }
  });

  it("shows Settings in the page beside the sidebar, and Escape returns to the page underneath", async () => {
    const store = createWorkspaceStore({ demoMode: null });
    renderShell(store);

    store.getState().navigate({ kind: "extension", routeId: TASKS_ROUTE_IDS.needsYou });
    store.getState().navigate({ kind: "settings", pane: "appearance" });

    const page = await screen.findByTestId("settings-page");
    expect(await within(page).findByTestId("settings-rail")).toBeInTheDocument();
    expect(within(page).getByTestId("settings-island")).toBeInTheDocument();
    expect(within(page).queryByTestId("workspace-sidebar")).not.toBeInTheDocument();
    // The workspace sidebar stays beside Settings, in reach (W1.7).
    expect(screen.getByTestId("workspace-sidebar")).toBeInTheDocument();
    expect(screen.queryByTestId("settings-overlay")).not.toBeInTheDocument();

    fireEvent.click(within(page).getByTestId("settings-nav-updates"));
    expect(store.getState().route).toEqual({ kind: "settings", pane: "updates" });

    fireEvent.keyDown(window, { key: "Escape" });
    await waitFor(() => expect(screen.queryByTestId("settings-page")).not.toBeInTheDocument());
    expect(store.getState().route).toEqual({ kind: "extension", routeId: TASKS_ROUTE_IDS.needsYou });
    expect(store.getState().history.some((h) => h.kind === "settings")).toBe(false);
  });

  it("keeps the canvas split between 32% and 67% and defaults it to 60%", () => {
    expect(CANVAS_SHARE_DEFAULT).toBe(0.6);
    expect(clampCanvasShare(0.1)).toBe(CANVAS_SHARE_MIN);
    expect(clampCanvasShare(0.9)).toBe(CANVAS_SHARE_MAX);
    expect(clampCanvasShare(Number.NaN)).toBe(CANVAS_SHARE_DEFAULT);
    expect(clampCanvasShare(0.5)).toBe(0.5);
  });
});
