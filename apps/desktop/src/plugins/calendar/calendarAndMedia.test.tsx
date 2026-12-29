import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it } from "vitest";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { DesktopBrowserPage as BrowserPage } from "@/plugins/browser/DesktopBrowserPage.tsx";
import { DesktopDiaryPage as DiaryPage } from "@/plugins/diary/DesktopDiaryPage.tsx";
import { DesktopQuickNoteModal as QuickNoteModal } from "@/plugins/diary/DesktopQuickNote.tsx";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { DesktopCalendarPage as CalendarPage } from "./DesktopCalendarPage.tsx";

beforeAll(() => {
  if (typeof Element !== "undefined" && typeof Element.prototype.scrollIntoView !== "function") {
    Element.prototype.scrollIntoView = () => undefined;
  }
});

afterEach(() => {
  cleanup();
});

function renderWithWorkspace(node: React.ReactNode, customize?: (store: ReturnType<typeof createWorkspaceStore>) => void) {
  const store = createWorkspaceStore({ demoMode: "preview" });
  customize?.(store);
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

describe("Calendar, Diary, QuickNote & Browser views", () => {
  it("renders CalendarPage with conflict badge and opens Add Event dialog", () => {
    renderWithWorkspace(<CalendarPage />);
    expect(screen.getByTestId("calendar-page")).toBeInTheDocument();
    expect(screen.getByText(/Desktop Parity Freeze Window/i)).toBeInTheDocument();
    fireEvent.click(screen.getAllByRole("button", { name: /^Add$/i })[0]!);
    expect(screen.getByText("Add Calendar Event")).toBeInTheDocument();
  });

  it("renders DiaryPage daily notes stream and QuickNoteModal capture dialog", () => {
    renderWithWorkspace(<DiaryPage />);
    expect(screen.getByTestId("diary-page")).toBeInTheDocument();
    cleanup();

    const { store } = renderWithWorkspace(<QuickNoteModal />, (st) => {
      st.getState().setQuickNoteOpen(true);
    });
    expect(screen.getByText("Quick note")).toBeInTheDocument();
    fireEvent.click(screen.getAllByRole("button", { name: /^Close$/i })[0]!);
    expect(store.getState().quickNoteOpen).toBe(false);
  });

  it("renders BrowserPage URL bar and agent takeover/handback transition", () => {
    renderWithWorkspace(<BrowserPage />);
    expect(screen.getByTestId("browser-page")).toBeInTheDocument();
    const takeOver = screen.getByTestId("browser-takeover-btn");
    fireEvent.click(takeOver);
    expect(screen.getByTestId("browser-handback-btn")).toBeInTheDocument();
  });

  it("collapses idle live browser chrome", () => {
    renderWithWorkspace(<BrowserPage />, (store) => {
      const base = store.getState().state!;
      store.setState({
        connectionMode: "live",
        state: { ...base, browser: undefined },
      });
    });
    expect(screen.getByTestId("browser-idle-state")).toBeInTheDocument();
    expect(screen.getByTestId("browser-start-session-btn")).toBeInTheDocument();
    expect(screen.queryByRole("textbox", { name: "Browser address bar" })).not.toBeInTheDocument();
  });
});
