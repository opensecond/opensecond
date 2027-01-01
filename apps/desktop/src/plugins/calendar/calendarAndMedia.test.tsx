import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it } from "vitest";
import { parseDeepLink } from "@/app/routes.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { PluginRouteView } from "@/plugins/PluginRouteView.tsx";
import { DesktopBrowserPage as BrowserPage } from "@/plugins/browser/DesktopBrowserPage.tsx";
import { BROWSER_PAGE_ROUTE_ID, BROWSER_PLUGIN_ID, isBrowserPluginEnabled } from "@/plugins/browser/index.ts";
import { CALENDAR_PAGE_ROUTE_ID, CALENDAR_PLUGIN_ID, isCalendarPluginEnabled } from "@/plugins/calendar/index.ts";
import { DesktopDiaryPage as DiaryPage } from "@/plugins/diary/DesktopDiaryPage.tsx";
import { DesktopQuickNoteModal as QuickNoteModal } from "@/plugins/diary/DesktopQuickNote.tsx";
import { DIARY_PAGE_ROUTE_ID, DIARY_PLUGIN_ID, DIARY_QUICK_NOTE_ROUTE_ID, isDiaryPluginEnabled } from "@/plugins/diary/index.ts";
import { resetDesktopKernelForTests } from "@/plugins/kernel.ts";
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
  resetDesktopKernelForTests();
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

  it("lazily activates browser.page, calendar.page, diary.page, and diary.quick_note via PluginRouteView and falls back cleanly when disabled", async () => {
    const kernel = resetDesktopKernelForTests();
    expect(kernel.isPluginActivated(BROWSER_PLUGIN_ID)).toBe(false);
    expect(kernel.isPluginActivated(CALENDAR_PLUGIN_ID)).toBe(false);
    expect(kernel.isPluginActivated(DIARY_PLUGIN_ID)).toBe(false);
    expect(isBrowserPluginEnabled()).toBe(true);
    expect(isCalendarPluginEnabled()).toBe(true);
    expect(isDiaryPluginEnabled()).toBe(true);

    renderWithWorkspace(<PluginRouteView routeId={BROWSER_PAGE_ROUTE_ID} />);
    expect(await screen.findByTestId("browser-page")).toBeInTheDocument();
    expect(kernel.isPluginActivated(BROWSER_PLUGIN_ID)).toBe(true);
    cleanup();

    renderWithWorkspace(<PluginRouteView routeId={CALENDAR_PAGE_ROUTE_ID} />);
    expect(await screen.findByTestId("calendar-page")).toBeInTheDocument();
    expect(kernel.isPluginActivated(CALENDAR_PLUGIN_ID)).toBe(true);
    cleanup();

    renderWithWorkspace(<PluginRouteView routeId={DIARY_PAGE_ROUTE_ID} />);
    expect(await screen.findByTestId("diary-page")).toBeInTheDocument();
    expect(kernel.isPluginActivated(DIARY_PLUGIN_ID)).toBe(true);
    cleanup();

    renderWithWorkspace(<PluginRouteView routeId={DIARY_QUICK_NOTE_ROUTE_ID} />);
    expect(await screen.findByTestId(`plugin-route-${DIARY_QUICK_NOTE_ROUTE_ID}`)).toBeInTheDocument();
    cleanup();

    expect(kernel.disablePlugin(BROWSER_PLUGIN_ID)).toBe(true);
    expect(kernel.disablePlugin(CALENDAR_PLUGIN_ID)).toBe(true);
    expect(kernel.disablePlugin(DIARY_PLUGIN_ID)).toBe(true);
    expect(isBrowserPluginEnabled()).toBe(false);
    expect(isCalendarPluginEnabled()).toBe(false);
    expect(isDiaryPluginEnabled()).toBe(false);
    expect(parseDeepLink("opensecond://browser")).toBeNull();
    expect(parseDeepLink("opensecond://calendar")).toBeNull();
    expect(parseDeepLink("opensecond://diary")).toBeNull();
    expect(parseDeepLink("opensecond://note")).toBeNull();

    renderWithWorkspace(<PluginRouteView routeId={BROWSER_PAGE_ROUTE_ID} />);
    await waitFor(() => {
      expect(screen.getByTestId("plugin-route-unavailable")).toBeInTheDocument();
    });
    cleanup();

    renderWithWorkspace(<PluginRouteView routeId={CALENDAR_PAGE_ROUTE_ID} />);
    await waitFor(() => {
      expect(screen.getByTestId("plugin-route-unavailable")).toBeInTheDocument();
    });
    cleanup();

    renderWithWorkspace(<PluginRouteView routeId={DIARY_PAGE_ROUTE_ID} />);
    await waitFor(() => {
      expect(screen.getByTestId("plugin-route-unavailable")).toBeInTheDocument();
    });
  });
});
