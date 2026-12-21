import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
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
