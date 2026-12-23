import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { GoalsPage } from "@/features/goals/GoalsPage.tsx";
import { PeoplePage } from "@/features/people/PeoplePage.tsx";
import { WeeklyReportPage } from "@/features/weekly/WeeklyReportPage.tsx";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { ProjectDetailPage } from "./ProjectDetailPage.tsx";
import { ProjectsPage } from "./ProjectsPage.tsx";

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

function renderWithWorkspace(node: React.ReactNode) {
  const store = createWorkspaceStore({ demoMode: "preview" });
  return {
    store,
    ...render(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>{node}</WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    ),
  };
}

describe("Projects, Goals, People & Weekly Report views", () => {
  it("renders ProjectsPage cards with health badges and opens Create Project dialog", () => {
    renderWithWorkspace(<ProjectsPage />);
    expect(screen.getByTestId("projects-page")).toBeInTheDocument();
    expect(screen.getByText("Desktop Shell")).toBeInTheDocument();
    fireEvent.click(screen.getAllByText("New Project")[0]!);
    expect(screen.getByText("New Project & Area")).toBeInTheDocument();
  });

  it("renders ProjectDetailPage with deadline control and area tree", () => {
    renderWithWorkspace(<ProjectDetailPage projectId={10} />);
    expect(screen.getByTestId("project-detail-page")).toBeInTheDocument();
    expect(screen.getByText("Desktop Shell")).toBeInTheDocument();
  });

  it("renders GoalsPage with ranked goals and SVG ProgressRing", () => {
    const { container } = renderWithWorkspace(<GoalsPage />);
    expect(screen.getByTestId("goals-page")).toBeInTheDocument();
    expect(container.querySelectorAll("svg circle").length).toBeGreaterThanOrEqual(2);
  });

  it("renders PeoplePage directory, filters entries, and selects a person card", () => {
    renderWithWorkspace(<PeoplePage />);
    expect(screen.getByTestId("people-page")).toBeInTheDocument();
    const search = screen.getByPlaceholderText(/search .*people/i);
    fireEvent.change(search, { target: { value: "alex" } });
    const listButtons = screen.getAllByRole("button");
    expect(listButtons.length).toBeGreaterThan(0);
  });

  it("loads related threads in live PeoplePage via canonical /api/threads and falls back to /api/tasks on 404", async () => {
    const calls: string[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn((input: RequestInfo | URL) => {
        const u = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
        calls.push(`${u.pathname}${u.search}`);
        if (u.pathname === "/api/state") {
          return Promise.resolve(
            new Response(JSON.stringify({ room: 1, on: true, busy: false, unread: false, pending: 0, chat: [], earlier: false }), {
              status: 200,
              headers: { "content-type": "application/json" },
            }),
          );
        }
        if (u.pathname === "/api/facts") {
          return Promise.resolve(
            new Response(
              JSON.stringify({
                facts: [{ id: "p-1", category: "people", title: "Jordan Lee", text: "Designs APIs", updated: "2026-12-20T10:00:00Z" }],
              }),
              { status: 200, headers: { "content-type": "application/json" } },
            ),
          );
        }
        if (u.pathname === "/api/threads") {
          return Promise.resolve(
            new Response(
              JSON.stringify({
                threads: [
                  {
                    id: 55,
                    handle: "thread-55",
                    title: "API spec with Jordan",
                    spaceId: 1,
                    channelId: 2,
                    status: "active",
                    activity: "idle",
                    threadGroup: "idle",
                    threadState: "ready",
                    surface: "home_direct",
                    statusLabel: "Ready",
                    statusSummary: "Ready",
                    createdAt: "2026-12-20T10:00:00Z",
                    updatedAt: "2026-12-20T10:00:00Z",
                    work: { taskId: 12, key: "E-12", owner: "assistant", taskStatus: "todo" },
                  },
                ],
                total: 1,
              }),
              { status: 200, headers: { "content-type": "application/json" } },
            ),
          );
        }
        return Promise.resolve(new Response(JSON.stringify({}), { status: 200, headers: { "content-type": "application/json" } }));
      }),
    );

    const store = createWorkspaceStore({ demoMode: null });
    await store.getState().connect({ primaryUrl: "http://127.0.0.1:18990" });
    store.setState({ connectionMode: "live" });
    render(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <PeoplePage />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );
    expect(await screen.findByRole("button", { name: "API spec with Jordan" })).toBeInTheDocument();
    expect(calls).toContain("/api/threads?q=Jordan&limit=20");
    expect(calls.some((c) => c.startsWith("/api/tasks"))).toBe(false);
    store.getState().dispose();

    cleanup();
    const fallbackCalls: string[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn((input: RequestInfo | URL) => {
        const u = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
        fallbackCalls.push(`${u.pathname}${u.search}`);
        if (u.pathname === "/api/state") {
          return Promise.resolve(
            new Response(JSON.stringify({ room: 1, on: true, busy: false, unread: false, pending: 0, chat: [], earlier: false }), {
              status: 200,
              headers: { "content-type": "application/json" },
            }),
          );
        }
        if (u.pathname === "/api/facts") {
          return Promise.resolve(
            new Response(
              JSON.stringify({
                facts: [{ id: "p-1", category: "people", title: "Jordan Lee", text: "Designs APIs", updated: "2026-12-20T10:00:00Z" }],
              }),
              { status: 200, headers: { "content-type": "application/json" } },
            ),
          );
        }
        if (u.pathname === "/api/threads") {
          return Promise.resolve(
            new Response(JSON.stringify({ error: "missing" }), { status: 404, headers: { "content-type": "application/json" } }),
          );
        }
        if (u.pathname === "/api/tasks") {
          return Promise.resolve(
            new Response(
              JSON.stringify({
                tasks: [
                  {
                    id: 12,
                    key: "E-12",
                    title: "Legacy Jordan task",
                    owner: "assistant",
                    status: "todo",
                    priority: 0,
                    today: false,
                    updated: "",
                  },
                ],
              }),
              { status: 200, headers: { "content-type": "application/json" } },
            ),
          );
        }
        return Promise.resolve(new Response(JSON.stringify({}), { status: 200, headers: { "content-type": "application/json" } }));
      }),
    );

    const olderStore = createWorkspaceStore({ demoMode: null });
    await olderStore.getState().connect({ primaryUrl: "http://127.0.0.1:18990" });
    olderStore.setState({ connectionMode: "live" });
    render(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={olderStore}>
            <PeoplePage />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );
    await waitFor(() => expect(fallbackCalls.some((c) => c.startsWith("/api/tasks?"))).toBe(true));
    expect(await screen.findByRole("button", { name: "Legacy Jordan task" })).toBeInTheDocument();
    olderStore.getState().dispose();
  });

  it("renders WeeklyReportPage with 8-week SVG trend visualization", () => {
    const { container } = renderWithWorkspace(<WeeklyReportPage />);
    expect(screen.getByTestId("weekly-report-page")).toBeInTheDocument();
    fireEvent.click(screen.getByTestId("review-tab-week"));
    const chartSvg = container.querySelector("svg[aria-label]");
    expect(chartSvg).not.toBeNull();
  });

  it("keeps Goals one click away from the Weekly Report and Projects", () => {
    const { store } = renderWithWorkspace(<WeeklyReportPage />);
    const goals = store.getState().state?.goals ?? [];
    const fromReport = screen.getByTestId("weekly-report-goals");
    expect(goals.length).toBeGreaterThan(0);
    expect(fromReport).toHaveTextContent("Against your goals");
    fireEvent.click(fromReport);
    expect(store.getState().route).toEqual({ kind: "goals" });
    cleanup();

    const projects = renderWithWorkspace(<ProjectsPage />);
    fireEvent.click(screen.getByTestId("projects-goals"));
    expect(projects.store.getState().route).toEqual({ kind: "goals" });
  });
});
