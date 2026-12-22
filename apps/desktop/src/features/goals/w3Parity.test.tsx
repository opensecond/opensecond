import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import type { ReactNode } from "react";
import { resetRoomSidebar, roomSidebarStore } from "@/features/chat/sidebar/roomSidebarStore.ts";
import { afterEach, describe, expect, it } from "vitest";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { MemoryPage, trialDays } from "@/features/memory/MemoryPage.tsx";
import { PeoplePage } from "@/features/people/PeoplePage.tsx";
import { WeeklyReportPage } from "@/features/weekly/WeeklyReportPage.tsx";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { GoalsPage } from "./GoalsPage.tsx";
import { W3_DEMO_DRIFT, W3_DEMO_GOALS, W3_DEMO_MEMORY, W3_DEMO_PEOPLE_COUNT, W3_DEMO_REVIEW } from "./w3Demo.ts";

function renderPage(node: ReactNode, { demo = false } = {}) {
  window.history.replaceState({}, "", demo ? "/?demo=1" : "/");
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

afterEach(() => {
  cleanup();
  resetRoomSidebar();
  window.history.replaceState({}, "", "/");
});

describe("Work pages in the approved-frame preview (?demo=1)", () => {
  it("draws the Goals frame: greeting, drift card and four ranked goals", () => {
    renderPage(<GoalsPage />, { demo: true });
    expect(screen.getByTestId("work-greeting")).toBeInTheDocument();
    expect(screen.getByText(W3_DEMO_DRIFT.title)).toBeInTheDocument();
    for (const g of W3_DEMO_GOALS) expect(screen.getByText(g.title)).toBeInTheDocument();
    expect(screen.getByTestId("work-tab-goals")).toHaveAttribute("aria-selected", "true");
  });

  it("draws the People frame with Maya open", () => {
    renderPage(<PeoplePage />, { demo: true });
    expect(screen.getByPlaceholderText(`Search ${W3_DEMO_PEOPLE_COUNT} people`)).toBeInTheDocument();
    expect(screen.getAllByText("Maya Patel").length).toBeGreaterThan(0);
  });

  it("draws the Review frame: the day in a few lines, notes, the week and what got done", () => {
    renderPage(<WeeklyReportPage />, { demo: true });
    expect(screen.getByText("Today, from OpenSecond")).toBeInTheDocument();
    expect(screen.getByText(W3_DEMO_REVIEW.date)).toBeInTheDocument();
    for (const n of W3_DEMO_REVIEW.notes) expect(screen.getByText(n.text)).toBeInTheDocument();
    for (const st of W3_DEMO_REVIEW.stats) expect(screen.getByText(st.value)).toBeInTheDocument();
    expect(screen.getByText(W3_DEMO_REVIEW.nudge.yes)).toBeInTheDocument();
    expect(screen.getByText("Done today")).toBeInTheDocument();
  });

  it("draws the Memory frame: things to confirm, always in mind, learned habits and teammates' notes", () => {
    renderPage(<MemoryPage />, { demo: true });
    expect(screen.getByTestId("memory-waiting")).toHaveTextContent(`${W3_DEMO_MEMORY.confirm.length} waiting`);
    for (const c of W3_DEMO_MEMORY.confirm) expect(screen.getByText(c.text)).toBeInTheDocument();
    for (const a of W3_DEMO_MEMORY.always) expect(screen.getByText(a.text)).toBeInTheDocument();
    expect(screen.getByText("Day 9 of 14")).toBeInTheDocument();
    expect(screen.getByText("Each teammate’s notes")).toBeInTheDocument();
  });
});

describe("Work pages on real workspace data", () => {
  it("switches between Work tabs from the shared header", () => {
    const { store } = renderPage(<WeeklyReportPage />);
    expect(screen.getByTestId("work-tab-review")).toHaveAttribute("aria-selected", "true");
    fireEvent.click(screen.getByTestId("work-tab-memory"));
    expect(store.getState().route).toEqual({ kind: "memory" });
    fireEvent.click(screen.getByTestId("work-tab-people"));
    expect(store.getState().route).toEqual({ kind: "people" });
  });

  it("Review shows no frame copy, opens a quick note, searches notes and opens finished work", () => {
    const { store } = renderPage(<WeeklyReportPage />);
    expect(screen.queryByText("Today, from OpenSecond")).toBeNull();
    expect(screen.queryByText(W3_DEMO_REVIEW.stats[1].value)).toBeNull();
    fireEvent.click(screen.getByTestId("review-note-input"));
    expect(store.getState().quickNoteOpen).toBe(true);
    fireEvent.click(screen.getByTestId("review-search-notes"));
    expect(store.getState().route).toEqual({ kind: "diary" });

    const done = store.getState().state?.report?.done ?? [];
    expect(done.length).toBeGreaterThan(0);
    fireEvent.click(screen.getByText(done[0]!.title));
    expect(roomSidebarStore.getState().open).toBe(true);
    expect(roomSidebarStore.getState().rooms[store.getState().activeRoom]?.activeThreadId).toBe(`task:${done[0]!.id}`);
  });

  it("Review's This week tab keeps the 8-week trend", () => {
    const { container } = renderPage(<WeeklyReportPage />);
    expect(screen.queryByTestId("review-week")).toBeNull();
    fireEvent.click(screen.getByTestId("review-tab-week"));
    expect(screen.getByTestId("review-week")).toBeInTheDocument();
    expect(container.querySelector("svg[aria-label]")).not.toBeNull();
  });

  it("Memory maps real facts and trials and acts on them", () => {
    const { store } = renderPage(<MemoryPage />);
    const always = screen.getByTestId("memory-always");
    expect(within(always).getByText(/Concise status/)).toBeInTheDocument();
    expect(within(always).queryByText(/Alex Rivera/)).toBeNull();
    expect(within(always).getAllByText("Pinned").length).toBe(1);
    expect(screen.queryByText("Each teammate’s notes")).toBeNull();
    expect(screen.queryByTestId("memory-waiting")).toBeNull();

    const trial = screen.getByTestId("memory-trial-71");
    expect(within(trial).getByText("Wait for checks before PRs.")).toBeInTheDocument();
    fireEvent.click(within(trial).getByText("Drop"));
    expect(screen.queryByTestId("memory-trial-71")).toBeNull();

    fireEvent.click(screen.getByTestId("memory-edit"));
    expect(store.getState().route).toEqual({ kind: "settings", pane: "aboutYou" });
  });

  it("counts a habit trial's days from its start and end", () => {
    const at = "2026-12-10T10:00:00.000Z";
    const ends = "2026-12-24T10:00:00.000Z";
    expect(trialDays({ at, ends }, Date.parse("2026-12-18T12:00:00.000Z"))).toEqual({ day: 9, total: 14 });
    expect(trialDays({ at, ends }, Date.parse("2027-01-30T00:00:00.000Z"))).toEqual({ day: 14, total: 14 });
  });
});
