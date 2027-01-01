import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { CircularProgressRing, ThemeProvider, ToastProvider, ringFraction } from "@/design-system/index.ts";
import { PREVIEW_AREAS, PREVIEW_ISSUES, PREVIEW_TASK_PAGES, PREVIEW_TASK_VIEWS } from "@/features/phase3Data.ts";
import { resetTasksState, tasksStateStore } from "@/plugins/tasks/tasksStateStore.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { buildPreviewState } from "@/state/previewFixtures.ts";
import { TasksPage } from "./TasksPage.tsx";
import { LiveAgentPill } from "@/features/shell/LiveAgentPill.tsx";
import { resetRoomSidebar, roomSidebarStore } from "@/features/chat/sidebar/roomSidebarStore.ts";
import { agentTaskRoomId, collectLiveAgentWork, collectRoomAgentThreads, livePillLabel } from "@/features/shell/liveAgentWork.ts";
import { bucketPersonalTasks, deadlineLabel, deadlineTone, effortOf, nextMonday, openPersonalTasks } from "./personalTasks.ts";
import { TaskLauncherHost } from "./TaskLauncherHost.tsx";
import {
  buildProjectAreaHierarchy,
  computePlanBreakdown,
  deriveTaskIdleDiagnostic,
  filterWantsClosedTasks,
  isTaskLiveRunning,
  taskBreadcrumb,
} from "./taskHierarchy.ts";
import { isTraceMoment, threadState } from "./threadState.ts";

afterEach(() => {
  cleanup();
  resetTasksState();
  vi.unstubAllGlobals();
});

function renderWithProviders(ui: ReactNode, store = createWorkspaceStore({ demoMode: null })) {
  const result = render(
    <ThemeProvider>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>{ui}</WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
  return { ...result, store };
}

describe("Task hierarchy & plan breakdown math", () => {
  it("builds Project > Area > Task > Subtask hierarchy with rolled-up counts & findings", () => {
    const previewProjects = buildPreviewState().projects ?? [];
    const groups = buildProjectAreaHierarchy(previewProjects, PREVIEW_AREAS, PREVIEW_ISSUES);

    const desktopShell = groups.find((g) => g.projectId === 10);
    expect(desktopShell).toBeDefined();
    expect(desktopShell!.counts.done).toBeGreaterThanOrEqual(1);
    expect(desktopShell!.counts.working).toBeGreaterThanOrEqual(2);
    expect(desktopShell!.counts.openFindings).toBe(1);

    const area101 = desktopShell!.areas.find((a) => a.areaId === 101);
    expect(area101).toBeDefined();
    const task204Node = area101!.tasks.find((t) => t.issue.id === 204);
    expect(task204Node?.subtasks.map((s) => s.id)).toEqual([212, 213]);
  });

  it("computes leaf-step plan summary and groups nested substeps under parent top steps", () => {
    const plan = PREVIEW_TASK_PAGES[204]!.fullPlan!;
    const breakdown = computePlanBreakdown(plan.steps ?? []);
    expect(breakdown.total).toBe(6);
    expect(breakdown.done).toBe(4);
    expect(breakdown.doing).toBe(1);
    expect(breakdown.skipped).toBe(1);
    expect(breakdown.todo).toBe(1);
    expect(breakdown.countedLeaves.map((s) => s.id)).toEqual([1, 2, 3, 41, 42, 5]);
    const step4 = breakdown.topLevel.find((t) => t.step.id === 4);
    expect(step4?.substeps.map((s) => s.id)).toEqual([41, 42]);
  });

  it("counts leaf substeps rather than parent containers in multi-phase plans", () => {
    const breakdown = computePlanBreakdown([
      { id: 1, title: "Phase 1", state: "doing", updated: "2026-12-03T10:00:00Z" },
      { id: 2, parent: 1, title: "Leaf 1", state: "done", updated: "2026-12-03T10:00:00Z" },
      { id: 3, parent: 1, title: "Leaf 2", state: "done", updated: "2026-12-03T10:00:00Z" },
      { id: 4, parent: 1, title: "Leaf 3", state: "done", updated: "2026-12-03T10:00:00Z" },
      { id: 5, parent: 1, title: "Leaf 4", state: "done", updated: "2026-12-03T10:00:00Z" },
      { id: 6, parent: 1, title: "Leaf 5", state: "doing", updated: "2026-12-03T10:00:00Z" },
      { id: 7, parent: 1, title: "Leaf 6", state: "todo", updated: "2026-12-03T10:00:00Z" },
      { id: 8, title: "Phase 2", state: "todo", updated: "2026-12-03T10:00:00Z" },
      { id: 9, parent: 8, title: "Leaf 7", state: "todo", updated: "2026-12-03T10:00:00Z" },
      { id: 10, parent: 8, title: "Leaf 8", state: "todo", updated: "2026-12-03T10:00:00Z" },
      { id: 11, parent: 8, title: "Leaf 9", state: "todo", updated: "2026-12-03T10:00:00Z" },
    ]);

    expect(breakdown.total).toBe(9);
    expect(breakdown.done).toBe(4);
    expect(breakdown.doing).toBe(1);
    expect(breakdown.todo).toBe(4);
    expect(breakdown.countedLeaves).toHaveLength(9);
  });

  it("gates live running state strictly on live.state === 'running' and active task status", () => {
    expect(isTaskLiveRunning({ status: "working", live: { state: "running", alarm: false } })).toBe(true);
    expect(isTaskLiveRunning({ status: "todo", live: { state: "running", alarm: false } })).toBe(true);
    expect(isTaskLiveRunning({ status: "working", live: { state: "idle", alarm: false } })).toBe(false);
    expect(isTaskLiveRunning({ status: "working", live: { state: "queued", alarm: false } })).toBe(false);
    expect(isTaskLiveRunning({ status: "working", live: null })).toBe(false);
    expect(isTaskLiveRunning({ status: "waiting", live: { state: "running", alarm: false } })).toBe(false);
    expect(isTaskLiveRunning({ status: "done", live: { state: "running", alarm: false } })).toBe(false);
    expect(isTaskLiveRunning({ status: "canceled", live: { state: "running", alarm: false } })).toBe(false);
    expect(isTaskLiveRunning(null)).toBe(false);
  });
});

describe("TasksPage & TaskDetailPage UI", () => {
  it("shows only the person's own tasks across Today, Upcoming, Anytime and Done, with no agent controls", () => {
    const store = createWorkspaceStore({ demoMode: null });
    renderWithProviders(<TasksPage />, store);

    // Today: what the assistant is running sits on its own, above the person's due and late tasks.
    expect(screen.getByTestId("tasks-page")).toHaveAttribute("data-view", "today");
    expect(screen.getByTestId("running-task-301")).toHaveTextContent("Assistant working");
    expect(screen.getByTestId("personal-task-310")).toBeInTheDocument();
    expect(screen.getByTestId("personal-task-312")).toBeInTheDocument();
    for (const agentId of [204, 301, 302, 303]) expect(screen.queryByTestId(`personal-task-${agentId}`)).not.toBeInTheDocument();
    expect(screen.getByTestId("personal-task-deadline-310")).toHaveAttribute("data-tone", "overdue");
    expect(screen.getByTestId("personal-task-deadline-311")).toHaveAttribute("data-tone", "today");
    expect(screen.getByTestId("personal-task-effort-313")).toHaveTextContent("L");
    expect(screen.getByTestId("personal-task-project-311")).toHaveTextContent("Design System");

    // The old agent controls are gone.
    expect(screen.queryByRole("radiogroup", { name: /Locus of control/i })).not.toBeInTheDocument();
    expect(screen.queryByLabelText("Filter by owner")).not.toBeInTheDocument();
    expect(screen.queryByTestId("tasks-run-on-device")).not.toBeInTheDocument();
    expect(screen.queryByText("You")).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("radio", { name: /Upcoming/ }));
    expect(screen.getByTestId("personal-task-314")).toBeInTheDocument();
    expect(screen.queryByTestId("personal-task-310")).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("radio", { name: /Anytime/ }));
    expect(screen.getByTestId("personal-task-318")).toBeInTheDocument();
    expect(screen.getByTestId("personal-task-319")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("radio", { name: /Done/ }));
    expect(screen.getByTestId("personal-task-321")).toBeInTheDocument();
    expect(screen.queryByTestId("quick-add")).not.toBeInTheDocument();
  });

  it("Quick Add makes a personal task at once on Enter, with its day and effort", async () => {
    const store = createWorkspaceStore({ demoMode: null });
    renderWithProviders(<TasksPage />, store);

    fireEvent.click(screen.getByTestId("tasks-new"));
    fireEvent.click(screen.getByRole("button", { name: "Effort medium" }));
    const input = screen.getByLabelText("Add a personal task");
    fireEvent.change(input, { target: { value: "Water the plants" } });
    fireEvent.keyDown(input, { key: "Enter" });

    const row = await screen.findByText("Water the plants");
    const rowEl = row.closest("[data-testid^='personal-task-']")!;
    expect(rowEl.querySelector("[data-testid^='personal-task-effort-']")).toHaveTextContent("M");
    expect(rowEl.querySelector("[data-testid^='personal-task-deadline-']")).toHaveAttribute("data-tone", "today");
    expect(input).toHaveValue("");
  });

  it("hands a personal task to the assistant: it leaves Tasks, the room hears about it and opens", async () => {
    const store = createWorkspaceStore({ demoMode: null });
    renderWithProviders(<TasksPage />, store);

    fireEvent.click(screen.getByTestId("personal-task-handoff-311"));
    const dialog = await screen.findByTestId("handoff-dialog");
    // The task's project room is the default.
    expect(dialog).toHaveTextContent("Design System");
    fireEvent.change(screen.getByPlaceholderText(/Anything that helps/), { target: { value: "Keep it short" } });
    fireEvent.click(screen.getByTestId("handoff-confirm"));

    await waitFor(() => expect(screen.queryByTestId("personal-task-311")).not.toBeInTheDocument());
    expect(store.getState().route).toEqual({ kind: "room", roomId: 3 });
    const sent = store.getState().roomMessages[3] ?? [];
    expect(sent.some((m) => m.mine && m.text.includes("Review the onboarding copy") && m.text.includes("Keep it short"))).toBe(true);
  });
});

describe("TasksPage against a live hut", () => {
  const openTask = {
    ...PREVIEW_ISSUES.find((i) => i.id === 204)!,
    owner: "owner",
    today: false,
    deadline: null,
    id: 901,
    key: "E-901",
    title: "An open task",
    status: "todo",
    section: undefined,
  };
  const doneTask = {
    ...PREVIEW_ISSUES.find((i) => i.id === 204)!,
    owner: "owner",
    id: 902,
    key: "E-902",
    title: "A done task",
    status: "done",
    section: undefined,
  };

  function liveHut() {
    const asked: URLSearchParams[] = [];
    const fetchMock = vi.fn((input: RequestInfo | URL) => {
      const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
      let body: unknown = {};
      if (url.pathname === "/api/task-views") body = { views: PREVIEW_TASK_VIEWS };
      if (url.pathname === "/api/tasks") {
        asked.push(url.searchParams);
        body = { tasks: url.searchParams.get("closed") === "1" ? [doneTask] : [openTask] };
      }
      return Promise.resolve(new Response(JSON.stringify(body), { status: 200, headers: { "content-type": "application/json" } }));
    });
    vi.stubGlobal("fetch", fetchMock);
    const store = createWorkspaceStore({ demoMode: null });
    store.setState({ connectionMode: "live", activeUrl: "http://100.64.0.5:8787" });
    return { store, asked };
  }

  it("asks only for the person's open tasks, and for finished ones only once Done opens", async () => {
    const { store, asked } = liveHut();
    renderWithProviders(<TasksPage initialViewId="anytime" />, store);

    expect(await screen.findByTestId("personal-task-901")).toBeInTheDocument();
    expect(screen.queryByTestId("personal-task-902")).not.toBeInTheDocument();
    expect(asked).toHaveLength(1);
    expect(asked[0]?.get("closed")).toBeNull();
    expect(asked[0]?.get("owner")).toBe("owner");
    expect(asked[0]?.get("status")).toBe("todo,working,waiting");

    fireEvent.click(screen.getByRole("radio", { name: /Done/ }));
    expect(await screen.findByTestId("personal-task-902")).toBeInTheDocument();
    expect(screen.queryByTestId("personal-task-901")).not.toBeInTheDocument();
    expect(asked.some((q) => q.get("closed") === "1" && q.get("owner") === "owner")).toBe(true);
  });

  it("a filter wants closed tasks only when its state asks for done or archived", () => {
    expect(filterWantsClosedTasks({ text: "", facets: [] })).toBe(false);
    expect(filterWantsClosedTasks({ text: "", facets: [{ facet: "state", values: ["running", "needs_you"] }] })).toBe(false);
    expect(filterWantsClosedTasks({ text: "", facets: [{ facet: "owner", values: ["owner"] }] })).toBe(false);
    expect(filterWantsClosedTasks({ text: "", facets: [{ facet: "state", values: ["done"] }] })).toBe(true);
    expect(filterWantsClosedTasks({ text: "", facets: [{ facet: "state", values: ["archived"] }] })).toBe(true);
  });
});

describe("Task creation assignment, immediate kickoff, live Working SSE & idle diagnostics", () => {
  it("New Task from the command palette opens Tasks with the quick-add line ready", async () => {
    const store = createWorkspaceStore({ demoMode: null });
    renderWithProviders(
      <>
        <TaskLauncherHost />
        <TasksPage />
      </>,
      store,
    );
    tasksStateStore.getState().openTaskLauncher({ mode: "create" });
    await waitFor(() => expect(store.getState().route).toEqual({ kind: "tasks" }));
    await waitFor(() => expect(document.activeElement).toBe(screen.getByLabelText("Add a personal task")));
    expect(tasksStateStore.getState().taskLauncher).toBeNull();
  });

  it("keeps the assistant's tasks out of Tasks even as they start, while the live pill picks them up", async () => {
    const base = PREVIEW_ISSUES.find((i) => i.id === 204)!;
    const agentTask = {
      ...base,
      id: 960,
      key: "E-960",
      title: "Live stream test task",
      owner: "assistant" as const,
      status: "todo" as const,
      today: true,
      live: { state: "todo", alarm: false },
      plan: { done: 1, total: 3, current: { id: 1, title: "Verify SSE badge", state: "doing" } },
      updated: "2026-12-06T00:00:00Z",
    };
    const mine = { ...agentTask, id: 961, key: "E-961", title: "My own errand", owner: "owner" as const, live: null, plan: null };
    const store = createWorkspaceStore({ demoMode: null });
    const baseState = store.getState().state!;
    store.setState({ state: { ...baseState, issues: [agentTask, mine], sessions: [] } });

    renderWithProviders(
      <>
        <TasksPage />
        <LiveAgentPill />
      </>,
      store,
    );

    expect(screen.getByTestId("personal-task-961")).toBeInTheDocument();
    expect(screen.queryByTestId("personal-task-960")).not.toBeInTheDocument();
    expect(screen.queryByTestId("live-agent-pill")).not.toBeInTheDocument();

    tasksStateStore.getState().applyTaskLiveEvent(
      {
        taskId: 960,
        status: "working",
        state: "running",
        doing: "Running cargo test",
        planStep: "Verify SSE badge",
        updatedAt: "2026-12-06T00:02:00Z",
      },
      store,
    );
    const pill = await screen.findByTestId("live-agent-pill");
    expect(pill).toHaveTextContent("1 working · Verify SSE badge");
    // The pill stays inside the sidebar: a full-width wrapper, a clipped button, a label that shrinks and ends in "…".
    expect(pill.parentElement).toHaveClass("flex", "w-full", "min-w-0");
    expect(pill).toHaveClass("w-full", "max-w-full", "min-w-0", "overflow-hidden");
    expect(screen.getByText("1 working · Verify SSE badge")).toHaveClass("min-w-0", "flex-1", "truncate");
    expect(screen.queryByTestId("personal-task-960")).not.toBeInTheDocument();

    fireEvent.click(screen.getByTestId("live-agent-pill"));
    fireEvent.click(await screen.findByTestId("live-work-task:960"));
    expect(roomSidebarStore.getState().open).toBe(true);
    expect(roomSidebarStore.getState().rooms[2]?.activeThreadId).toBe("task:960");
    expect(store.getState().route).toEqual({ kind: "room", roomId: 2 });
    resetRoomSidebar();
  });

  it("counts live agent work once: running assistant tasks, then device runs no such task covers", () => {
    const baseState = buildPreviewState(1);
    const rooms = baseState.rooms ?? [];
    const running = {
      ...PREVIEW_ISSUES[0]!,
      id: 299,
      owner: "assistant",
      status: "working" as const,
      pid: 11,
      threadRoom: null,
      live: { state: "running", alarm: false, since: "2026-12-06T00:00:00Z", doing: "Writing tests" },
      plan: { done: 2, total: 5, current: { id: 9, title: "Write migration notes", state: "doing" as const } },
    };
    const linkedRun = { ...baseState.sessions![0]!, id: "r-linked", status: "running", tasks: [299], room: 1 };
    const looseRun = { ...baseState.sessions![0]!, id: "r-loose", title: "Loose scratch run", status: "running", tasks: [], room: 2 };
    const stoppedRun = { ...looseRun, id: "r-stopped", status: "idle" };
    const personalRunning = { ...running, id: 298, owner: "owner" };

    const items = collectLiveAgentWork({ issues: [running, personalRunning], sessions: [linkedRun, looseRun, stoppedRun], rooms });
    // The linked run folds into its task; a session at work on your own task is work going on too.
    expect(items.map((i) => i.id).sort()).toEqual(["session:r-loose", "task:298", "task:299"]);
    const task = items.find((i) => i.id === "task:299")!;
    expect(task).toMatchObject({ roomId: 3, roomName: "Design System", planDone: 2, planTotal: 5, step: "Write migration notes" });
    expect(task).toMatchObject({ sessionId: "r-linked", policy: "coding", state: "running" });
    expect(items.find((i) => i.id === "task:298")).toMatchObject({ policy: "direct" });
    expect(items.find((i) => i.id === "session:r-loose")).toMatchObject({ roomId: 2, sessionId: "r-loose", taskId: null });
    expect(livePillLabel(items)).toBe("3 working");
    expect(livePillLabel([task])).toBe("1 working · Write migration notes");
    const running1 = (step: string) => livePillLabel([{ ...task, step }]);
    expect(running1("Running: Locate git repository and inspect status")).toBe("1 working · Locate git repository and i…");
    expect(running1("running:   cargo test")).toBe("1 working · cargo test");
    expect(running1("Running:")).toBe("1 working");
    expect(running1("Rerunning: the suite")).toBe("1 working · Rerunning: the suite");
    expect(collectLiveAgentWork({ issues: [], sessions: [stoppedRun], rooms })).toEqual([]);
  });

  it("lists a room's live threads only — running, waiting or just finished — by thread room, project room, then main", () => {
    const now = Date.parse("2026-12-09T12:00:00Z");
    const rooms = [
      ...(buildPreviewState(1).rooms ?? []),
      { id: 40, name: "E-401 thread", unread: 0, needs: 0, busy: false, active: true, parent: 4, task: 401 },
    ];
    const base = {
      ...PREVIEW_ISSUES[0]!,
      owner: "assistant",
      status: "todo" as const,
      section: null,
      live: null,
      plan: null,
      threadRoom: null,
    };
    const running = { status: "working" as const, live: { state: "running", alarm: false } };
    const issues = [
      { ...base, id: 401, pid: 11, threadRoom: 40, ...running },
      { ...base, id: 402, pid: 11, status: "waiting" as const },
      { ...base, id: 403, pid: null, ...running },
      { ...base, id: 404, pid: 11, status: "done" as const, doneAt: "2026-12-09T11:50:00Z" },
      { ...base, id: 405, pid: 11, status: "done" as const, doneAt: "2026-12-09T09:00:00Z" },
      { ...base, id: 406, pid: 11, plan: { done: 0, total: 4 } },
      { ...base, id: 407, pid: 11, status: "working" as const, plan: { done: 3, total: 3 } },
    ];
    const input = { issues, sessions: [], rooms };

    expect(agentTaskRoomId(issues[0]!, rooms)).toBe(4);
    // Waiting, then the just-finished ones; never the unstarted backlog (406) or work finished long ago (405).
    const room3 = collectRoomAgentThreads(3, input, 12, now);
    expect(room3.map((t) => t.taskId)).toEqual([402, 404, 407]);
    expect(room3.map((t) => t.finished)).toEqual([false, true, true]);
    expect(collectRoomAgentThreads(4, input, 12, now).map((t) => t.taskId)).toEqual([401]);
    expect(collectRoomAgentThreads(1, input, 12, now).map((t) => t.taskId)).toEqual([403]);
  });

  it("reads the server's one list: the pill and a room's island show the same work, with newer live words laid over", () => {
    const rooms = buildPreviewState(1).rooms ?? [];
    const updated = "2026-12-09T11:00:00Z";
    const executions = [
      {
        id: "task:501",
        policy: "guarded",
        state: "running",
        task: 501,
        key: "E-501",
        session: "w-501",
        room: 3,
        title: "Worker task",
        step: "Run the tests",
        planDone: 1,
        planTotal: 4,
        updated,
      },
      {
        id: "task:502",
        policy: "coding",
        state: "running",
        task: 502,
        key: "E-502",
        session: "r-502",
        room: 3,
        title: "Coding task",
        step: "Running: cargo build",
        place: "Workstation",
        updated,
      },
      {
        id: "session:r-9",
        policy: "direct",
        state: "running",
        session: "r-9",
        room: 3,
        title: "My session",
        step: "Editing",
        place: "MacBook Pro",
        updated,
      },
      { id: "task:503", policy: "guarded", state: "waiting", task: 503, room: 3, title: "Asks you", updated },
      { id: "task:504", policy: "guarded", state: "finished", task: 504, room: 4, title: "Done here", planDone: 3, planTotal: 3, updated },
    ];
    const input = { issues: [], sessions: [], rooms, executions };
    const pill = collectLiveAgentWork(input);
    expect(pill.map((i) => i.id)).toEqual(["task:501", "task:502", "session:r-9"]);
    const island = collectRoomAgentThreads(3, input);
    expect(island.map((i) => i.id)).toEqual(["task:501", "task:502", "session:r-9", "task:503"]);
    expect(island.slice(0, 3)).toEqual(pill);
    expect(island[1]).toMatchObject({ policy: "coding", place: "Workstation", sessionId: "r-502", roomName: "Design System" });
    expect(collectRoomAgentThreads(4, input).map((i) => [i.id, i.finished])).toEqual([["task:504", true]]);

    // A newer live event on a listed task wins: it waits on you now, and its step moves on.
    const taskLiveById = {
      501: { taskId: 501, status: "waiting" as const, state: "waiting", updatedAt: "2026-12-09T11:05:00Z" },
      502: { taskId: 502, status: "working" as const, state: "running", planStep: "Fix the lints", updatedAt: "2026-12-09T11:05:00Z" },
    };
    const live = collectRoomAgentThreads(3, { ...input, taskLiveById });
    expect(live.find((i) => i.id === "task:501")).toMatchObject({ state: "waiting", waiting: true, running: false });
    expect(live.find((i) => i.id === "task:502")?.step).toBe("Fix the lints");
    // An older one is ignored.
    const stale = { 501: { ...taskLiveById[501], updatedAt: "2026-12-09T10:00:00Z" } };
    expect(collectRoomAgentThreads(3, { ...input, taskLiveById: stale })[0]).toMatchObject({ id: "task:501", running: true });

    // Canonical server fields propagate cleanly, and a legacy SSE transition clears stale canonical fields.
    const canonicalExec = {
      id: "task:505",
      policy: "guarded",
      state: "running",
      task: 505,
      room: 3,
      title: "Canonical work",
      updated,
      workState: "working",
      threadGroup: "working",
      surface: "team_drawer",
      drawerLead: "eng-lead",
      statusSummary: "Canonical status line",
    };
    const canonicalItem = collectRoomAgentThreads(3, { issues: [], sessions: [], rooms, executions: [canonicalExec] })[0];
    expect(canonicalItem).toMatchObject({
      workState: "working",
      threadGroup: "working",
      surface: "team_drawer",
      drawerLead: "eng-lead",
      statusSummary: "Canonical status line",
    });
    const clearedItem = collectRoomAgentThreads(3, {
      issues: [],
      sessions: [],
      rooms,
      executions: [canonicalExec],
      taskLiveById: {
        505: { taskId: 505, status: "waiting", state: "waiting", updatedAt: "2026-12-09T11:05:00Z" },
      },
    })[0];
    expect(clearedItem).toMatchObject({
      state: "waiting",
      workState: null,
      threadGroup: null,
      surface: null,
      drawerLead: null,
      statusSummary: null,
    });
  });

  it("places work in its project's room even though every room's parent is Main", () => {
    const now = Date.parse("2026-12-09T12:00:00Z");
    const rooms = [
      { id: 1, name: "Main", unread: 0, needs: 0, busy: false, active: true },
      { id: 14, name: "Website", unread: 0, needs: 0, busy: false, active: true, parent: 1, project: 12 },
      { id: 17, name: "E-701 thread", unread: 0, needs: 0, busy: false, active: true, parent: 14, task: 701 },
    ];
    const base = { ...PREVIEW_ISSUES[0]!, owner: "assistant", status: "working" as const, section: null, plan: null };
    const live = { state: "running", alarm: false };
    const issues = [
      { ...base, id: 701, pid: 12, threadRoom: 17, live },
      { ...base, id: 702, pid: 12, threadRoom: 99, live },
      { ...base, id: 703, pid: null, threadRoom: null, live },
    ];
    const session = { ...buildPreviewState(1).sessions![0]!, id: "r-t", status: "running", tasks: [], room: 1, threadRoom: 17 };
    const input = { issues, sessions: [session], rooms };
    expect(agentTaskRoomId(issues[0]!, rooms)).toBe(14);
    expect(agentTaskRoomId(issues[1]!, rooms)).toBe(14);
    expect(collectRoomAgentThreads(14, input, 12, now).map((t) => t.id)).toEqual(
      expect.arrayContaining(["task:701", "task:702", "session:r-t"]),
    );
    expect(collectRoomAgentThreads(1, input, 12, now).map((t) => t.id)).toEqual(["task:703"]);
  });

  it("sorts personal tasks into Today, Upcoming, Anytime and Done", () => {
    const base = { ...PREVIEW_ISSUES[1]!, owner: "owner", status: "todo" as const, section: null, today: false, due: null, decideBy: null };
    const today = "2026-12-09";
    const buckets = bucketPersonalTasks(
      [
        { ...base, id: 1, title: "late", deadline: "2026-12-07" },
        { ...base, id: 2, title: "pinned", today: true, deadline: null },
        { ...base, id: 3, title: "later", deadline: "2026-12-12" },
        { ...base, id: 4, title: "tomorrow", deadline: "2026-12-10" },
        { ...base, id: 5, title: "someday", deadline: null },
        { ...base, id: 6, title: "done", deadline: null, status: "done" as const, doneAt: "2026-12-08T10:00:00Z" },
        { ...base, id: 7, title: "theirs", owner: "assistant", deadline: "2026-12-09" },
      ],
      today,
    );
    expect(buckets.today.map((t) => t.id)).toEqual([1, 2]);
    expect(buckets.upcoming.map((g) => [g.day, g.tasks.map((t) => t.id)])).toEqual([
      ["2026-12-10", [4]],
      ["2026-12-12", [3]],
    ]);
    expect(buckets.anytime.map((t) => t.id)).toEqual([5]);
    expect(buckets.done.map((t) => t.id)).toEqual([6]);
    expect(deadlineTone("2026-12-07", today)).toBe("overdue");
    expect(deadlineLabel("2026-12-07", today)).toBe("2d late");
    expect(deadlineLabel("2026-12-10", today)).toBe("Tomorrow");
    expect(effortOf("small")).toBe("S");
    expect(effortOf("XL")).toBe("L");
    expect(nextMonday("2026-12-09")).toBe("2026-12-14");
    expect(
      openPersonalTasks([
        { ...base, id: 8 },
        { ...base, id: 9, owner: "assistant" },
      ]).map((t) => t.id),
    ).toEqual([8]);
  });
});

describe("Task Thread hierarchy (ADR 0038)", () => {
  it("places a subtask under its room and parent: Room › Parent › Task", () => {
    const parent = { ...PREVIEW_ISSUES[0]!, id: 10, key: "E-10", parent: null, pid: 7 };
    const sub = { ...PREVIEW_ISSUES[0]!, id: 11, key: "E-11", parent: 10, pid: 7 };
    const rooms = [
      { id: 1, name: "Main" },
      { id: 4, name: "Desktop app", project: 7 },
      { id: 90, name: "E-10 thread", project: 7, task: 10 },
    ] as unknown as import("@/api/types.ts").RoomRow[];
    expect(taskBreadcrumb(sub, [parent, sub], rooms, "Ember").map((c) => c.label)).toEqual(["Desktop app", "E-10", "E-11"]);
    const loose = { ...sub, id: 12, key: "E-12", parent: null, pid: null };
    expect(taskBreadcrumb(loose, [loose], rooms, "Ember")).toEqual([{ label: "Main", room: 1 }, { label: "E-12" }]);
  });
});

describe("Task Thread: one honest state, live activity and result first", () => {
  it("derives one state, keeping active runs and watch/unit runners working past plan completion while guarding stale overlays", () => {
    const running = { status: "working" as const, live: { state: "running", alarm: false }, plan: { done: 3, total: 5 } };
    expect(threadState(running)).toMatchObject({ state: "running", label: "Working" });
    expect(threadState({ ...running, plan: { done: 5, total: 5 } })).toMatchObject({
      state: "ready",
      label: "Ready for review",
      complete: true,
    });
    expect(
      threadState({
        status: "working",
        live: { state: "running", alarm: false, run: { machine: "runner", thread: "r-5", worker: false } },
        plan: { done: 5, total: 5 },
      }),
    ).toMatchObject({ state: "running", label: "Working", complete: true });
    expect(
      threadState({
        status: "working",
        live: {
          state: "scheduled",
          alarm: false,
          runner: "watch:4",
          watch: { id: 4, title: "CI checks", nextAt: "2026-12-09T12:05:00Z", every: 5 },
        },
        plan: { done: 5, total: 5 },
      }),
    ).toMatchObject({ state: "running", label: "Working", complete: true });
    expect(
      threadState({
        status: "working",
        live: { state: "running", alarm: false, runner: "unit:deploy-job" },
        plan: { done: 5, total: 5 },
      }),
    ).toMatchObject({ state: "running", label: "Working", complete: true });
    expect(
      deriveTaskIdleDiagnostic(
        {
          id: 99,
          key: "E-99",
          title: "Ran via session",
          owner: "assistant",
          status: "todo",
          priority: 2,
          today: false,
          body: null,
          updated: "2026-12-09T12:00:00Z",
          live: { state: "todo", alarm: false, last: { ended: "2026-12-09T11:55:00Z", line: "Completed cleanly." } },
        },
        "Assistant",
      ),
    ).toBeNull();
    expect(
      deriveTaskIdleDiagnostic(
        {
          id: 100,
          key: "E-100",
          title: "Linked session task",
          owner: "assistant",
          status: "todo",
          priority: 2,
          today: false,
          body: null,
          updated: "2026-12-09T12:00:00Z",
          live: { state: "todo", alarm: false },
          links: [{ kind: "thread", ref: "r-100" }],
        } as Parameters<typeof deriveTaskIdleDiagnostic>[0],
        "Assistant",
      ),
    ).toBeNull();
    expect(threadState({ ...running, status: "waiting" as const })).toMatchObject({ state: "waiting", label: "Needs you" });
    expect(threadState({ ...running, status: "done" as const })).toMatchObject({ state: "done", label: "Done" });
    expect(threadState({ ...running, live: { state: "failed", alarm: true } })).toMatchObject({ state: "failed" });
    expect(threadState({ status: "todo" as const, live: null, plan: null })).toMatchObject({ state: "ready", label: "Not running" });
    expect(
      threadState({
        status: "todo" as const,
        live: { state: "todo", alarm: false, threadState: "running", statusLabel: "Working" },
        plan: { done: 4, total: 4 },
      }),
    ).toMatchObject({ state: "running", label: "Working" });
    expect(isTraceMoment({ who: "system", text: "Created by assistant" })).toBe(true);
    expect(isTraceMoment({ who: "assistant", text: "Ticked: Write the first draft" })).toBe(true);
    expect(isTraceMoment({ who: "owner", text: "Keep it warm." })).toBe(false);
  });

  it("draws a determinate ring: a live sliver at 0/N, amber while waiting, a check once complete", () => {
    expect(ringFraction(0, 5, "running")).toBeCloseTo(0.12);
    expect(ringFraction(3, 5, "running")).toBeCloseTo(0.6);
    expect(ringFraction(0, 5, "idle")).toBe(0);
    expect(ringFraction(2, 5, "done")).toBe(1);
    const { container } = render(
      <>
        <CircularProgressRing done={2} total={4} state="waiting" />
        <CircularProgressRing done={5} total={5} state="done" size={40} />
      </>,
    );
    const [waiting, done] = Array.from(container.querySelectorAll("[data-ring-state]"));
    expect(waiting).toHaveAttribute("data-ring-state", "waiting");
    expect(waiting).toHaveAccessibleName("2 of 4 steps");
    expect(waiting!.querySelectorAll("circle")[1]).toHaveAttribute("stroke", "var(--eh-warn)");
    expect(done!.querySelector("path")).not.toBeNull();
  });
});
