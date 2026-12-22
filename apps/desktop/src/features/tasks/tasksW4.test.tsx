import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import type { ReactNode } from "react";
import { resetRoomSidebar, roomSidebarStore } from "@/features/chat/sidebar/roomSidebarStore.ts";
import { afterEach, describe, expect, it } from "vitest";
import type { Issue, TaskArtifact } from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { buildPreviewState } from "@/state/previewFixtures.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { TasksPage } from "./TasksPage.tsx";
import { liveDetailModel, livePlan, liveRounds, taskTeammate, whenLabel } from "./tasksW4Live.ts";

afterEach(() => {
  cleanup();
  resetRoomSidebar();
  window.history.replaceState(null, "", "/");
});

function renderPage(ui: ReactNode, store = createWorkspaceStore({ demoMode: null })) {
  render(
    <ThemeProvider>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>{ui}</WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
  return store;
}

const NOW = new Date("2026-12-21T15:00:00");

function art(id: number, round: number, at: string, name: string): TaskArtifact {
  return { id, kind: "image", name, url: `https://files.example.com/${name}`, at, round, position: id % 10 };
}

const waitingTask: Issue = {
  id: 7001,
  key: "E-7001",
  title: "Redo the signup screen",
  owner: "assistant",
  agent: "coder",
  status: "waiting",
  section: "idle",
  priority: 2,
  spaceId: 1,
  channelId: null,
  updated: "2026-12-21T09:05:00",
  last: "Round 2 has the shorter form. Two screens.",
  action: "Pick a round",
  plan: { done: 1, total: 3, current: { title: "You pick one" } },
  artifacts: [
    art(1, 1, "2026-12-20T10:00:00", "01-form.png"),
    art(11, 2, "2026-12-21T09:00:00", "01-short-form.png"),
    art(12, 2, "2026-12-21T09:00:05", "02-done-state.png"),
  ],
} as Issue;

const runningTask: Issue = {
  id: 7002,
  key: "E-7002",
  title: "Sort the receipts folder",
  owner: "assistant",
  agent: "everyday",
  status: "working",
  section: "in_progress",
  priority: 2,
  spaceId: 1,
  updated: "2026-12-21T08:00:00",
  plan: { done: 1, total: 4, current: { title: "Read the folder" } },
} as Issue;

describe("Tasks W4.1 in the frame's preview (?demo=1)", () => {
  it("draws the frame's list and the pricing page with its rounds, ask and plan", () => {
    window.history.replaceState(null, "", "/?demo=1");
    renderPage(<TasksPage />);

    expect(screen.getByTestId("tasks-page")).toHaveAttribute("data-look", "w4.1");
    expect(screen.getByRole("radio", { name: /Today\s*5/ })).toHaveAttribute("aria-checked", "true");
    expect(screen.getByRole("radio", { name: /Done\s*18/ })).toBeInTheDocument();
    expect(screen.getByTestId("tasks-demo-pricing")).toHaveAttribute("aria-current", "true");
    expect(screen.getByTestId("tasks-demo-flight")).toHaveTextContent("$248 seat held until midnight · Scout");
    expect(screen.getByTestId("tasks-finished-today")).toHaveTextContent("18 done this week");

    const detail = screen.getByTestId("tasks-detail");
    expect(within(detail).getByTestId("tasks-detail-status")).toHaveTextContent("Waiting on you");
    expect(within(detail).getByTestId("tasks-detail-title")).toHaveTextContent("Redesign the Northstar pricing page");
    expect(within(detail).getByRole("tab", { name: "Round 3 · Latest" })).toHaveAttribute("aria-selected", "true");
    expect(within(detail).getByTestId("tasks-round-screens")).toHaveTextContent("03 FAQ");
    expect(within(detail).getByTestId("tasks-detail-plan")).toHaveTextContent("2 of 4");

    // Another round shows its own screens; a superseded row opens it too.
    fireEvent.click(within(detail).getByRole("tab", { name: "Round 2" }));
    expect(within(detail).getByTestId("tasks-round-screens")).toHaveTextContent("02 FAQ");
    expect(within(detail).getByTestId("tasks-round-screens")).not.toHaveTextContent("03 FAQ");

    fireEvent.click(screen.getByTestId("tasks-demo-q4"));
    expect(screen.getByTestId("tasks-demo-q4")).toHaveAttribute("aria-current", "true");
    expect(screen.getByTestId("tasks-demo-pricing")).toHaveAttribute("aria-current", "false");
  });

  it("answers the ask with a toast", async () => {
    window.history.replaceState(null, "", "/?demo=1");
    renderPage(<TasksPage />);
    fireEvent.click(screen.getByTestId("tasks-detail-yes"));
    expect(await screen.findByText("Kept Round 3")).toBeInTheDocument();
  });
});

describe("Tasks W4.1 from the workspace's own tasks", () => {
  function storeWith(issues: Issue[]) {
    const store = createWorkspaceStore({ demoMode: null });
    const base = buildPreviewState();
    store.setState({ state: { ...base, issues: [...issues, ...(base.issues ?? []).filter((i) => i.owner === "owner")] } });
    return store;
  }

  it("opens what waits on you first, with its rounds, the question and the plan", async () => {
    const store = storeWith([waitingTask, runningTask]);
    renderPage(<TasksPage />, store);

    const row = screen.getByTestId("waiting-task-7001");
    expect(row).toHaveAttribute("aria-current", "true");
    expect(row).toHaveTextContent("Pick a round");
    expect(screen.getByTestId("running-task-7002")).toHaveTextContent("Assistant working");
    expect(screen.getByTestId("running-task-7002")).toHaveTextContent("Step 2 of 4");

    const detail = screen.getByTestId("tasks-detail");
    expect(detail).toHaveAttribute("data-task", "7001");
    expect(within(detail).getByTestId("tasks-detail-status")).toHaveTextContent("Waiting on you");
    expect(within(detail).getByTestId("tasks-detail-message")).toHaveTextContent("Round 2 has the shorter form.");
    expect(within(detail).getByRole("tab", { name: "Round 2 · Latest" })).toHaveAttribute("aria-selected", "true");
    expect(within(detail).getByTestId("tasks-rounds-older")).toHaveTextContent("Round 1");
    expect(within(detail).getByTestId("tasks-detail-plan")).toHaveTextContent("1 of 3");
    expect(within(detail).getByTestId("tasks-detail-yes")).toHaveTextContent("Yes, keep Round 2");

    // Keeping the round closes the task, so the running one opens next.
    fireEvent.click(within(detail).getByTestId("tasks-detail-yes"));
    await waitFor(() => expect(screen.queryByTestId("waiting-task-7001")).not.toBeInTheDocument());
    expect(screen.getByTestId("tasks-detail")).toHaveAttribute("data-task", "7002");
    expect(await screen.findByText("Kept the latest round")).toBeInTheDocument();
  });

  it("opens a running task when picked, and its own page from the title", () => {
    const store = storeWith([waitingTask, runningTask]);
    renderPage(<TasksPage />, store);

    fireEvent.click(screen.getByTestId("running-task-7002"));
    expect(screen.getByTestId("running-task-7002")).toHaveAttribute("aria-current", "true");
    const detail = screen.getByTestId("tasks-detail");
    expect(within(detail).getByTestId("tasks-detail-status")).toHaveTextContent("Working");
    expect(within(detail).queryByTestId("tasks-detail-ask")).not.toBeInTheDocument();

    fireEvent.click(within(detail).getByTestId("tasks-detail-title"));
    expect(roomSidebarStore.getState().open).toBe(true);
    expect(roomSidebarStore.getState().rooms[store.getState().activeRoom]?.activeThreadId).toBe("task:7002");
  });

  it("says where tasks will open when no teammate is on one", () => {
    // Only the person's own tasks: nothing a teammate runs or waits on.
    const store = storeWith([]);
    renderPage(<TasksPage />, store);
    expect(screen.getByTestId("tasks-detail-empty")).toBeInTheDocument();
    expect(screen.queryByTestId("tasks-detail")).not.toBeInTheDocument();
  });
});

describe("Tasks W4.1 live model", () => {
  it("names times the way the list reads them", () => {
    expect(whenLabel("2026-12-21T08:40:00", NOW)).toBe("8:40 AM");
    expect(whenLabel("2026-12-20T08:40:00", NOW)).toBe("yesterday");
    expect(whenLabel("2026-12-17T08:40:00", NOW)).toBe("Dec 17");
    expect(whenLabel(null, NOW)).toBe("");
  });

  it("finds the teammate, or the Lead when none is named", () => {
    expect(taskTeammate({ agent: null }, [])).toEqual({ name: "OpenSecond", role: "lead" });
    expect(taskTeammate({ agent: "coder" }, []).role).toBe("coder");
  });

  it("groups results into rounds and the plan from its summary", () => {
    const rounds = liveRounds(waitingTask, NOW);
    expect(rounds.map((r) => [r.n, r.latest, r.screens.length])).toEqual([
      [1, false, 1],
      [2, true, 2],
    ]);
    expect(rounds[1]!.meta).toContain("9:00 AM");
    expect(livePlan(waitingTask, null)).toEqual({
      done: 1,
      total: 3,
      steps: [{ key: "current", title: "You pick one", done: false }],
    });
  });

  it("asks the task's own question when it waits without rounds", () => {
    let opened = 0;
    const model = liveDetailModel(
      { ...waitingTask, artifacts: [] },
      {
        page: null,
        now: NOW,
        channelName: "launch",
        spaceName: "Northstar",
        onOpenTask: () => opened++,
        onOpenChat: null,
        onKeep: () => undefined,
      },
    );
    expect(model.where).toBe("Northstar · #launch");
    expect(model.published).toBeNull();
    expect(model.ask?.question).toBe("Pick a round");
    model.ask?.onYes();
    expect(opened).toBe(1);
  });
});
