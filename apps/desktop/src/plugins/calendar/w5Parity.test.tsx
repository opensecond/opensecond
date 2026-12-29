import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, beforeAll, describe, expect, it } from "vitest";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { readNote, setTodo } from "@opensecond/ext-diary/model";
import { createDiaryBookStorage } from "@opensecond/ext-diary/store";
import { DesktopBrowserPage as BrowserPage } from "@/plugins/browser/DesktopBrowserPage.tsx";
import { DesktopDiaryPage as DiaryPage } from "@/plugins/diary/DesktopDiaryPage.tsx";
import { desktopRawHostStorage } from "@/plugins/rawHostStorage.ts";

const diaryBookStorage = createDiaryBookStorage(desktopRawHostStorage);
const loadDiaryBook = (isPreview: boolean) => diaryBookStorage.load(isPreview);
const saveDiaryBook = (book: Parameters<typeof diaryBookStorage.save>[0], isPreview = false) => diaryBookStorage.save(book, isPreview);
import { CollapsedSidebarRail } from "@/features/shell/CollapsedSidebarRail.tsx";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { parseQuickAdd, quickAddWhen } from "@opensecond/ext-calendar/model";
import { DesktopCalendarPage as CalendarPage } from "./DesktopCalendarPage.tsx";

beforeAll(() => {
  if (typeof Element !== "undefined" && typeof Element.prototype.scrollIntoView !== "function") {
    Element.prototype.scrollIntoView = () => undefined;
  }
});

afterEach(() => {
  cleanup();
  window.history.replaceState({}, "", "/");
  window.localStorage.clear();
});

function renderPage(node: ReactNode, { demo = false } = {}) {
  window.history.replaceState({}, "", demo ? "/?demo=1" : "/");
  const store = createWorkspaceStore({ demoMode: "preview" });
  render(
    <ThemeProvider>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>{node}</WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
  return store;
}

describe("Calendar (W5.1)", () => {
  it("reads a quick-add line into a day, a time and a place", () => {
    const parse = parseQuickAdd("Lunch with Sam Thursday 12:30 at Tilikum Place", new Date(2026, 11, 21));
    expect(parse).toMatchObject({ day: "2026-12-24", start: "12:30", end: "13:30", place: "Tilikum Place" });
    expect(quickAddWhen(parse)).toBe("Thu Dec 24 · 12:30–1:30 PM");
    expect(parseQuickAdd("Call Dana tomorrow 3pm", new Date(2026, 11, 21))).toMatchObject({
      title: "Call Dana",
      day: "2026-12-22",
      start: "15:00",
    });
  });

  it("groups calendars by account, hides one on its square, and opens its rules", () => {
    renderPage(<CalendarPage />, { demo: true });
    const sources = screen.getByTestId("calendar-sources");
    expect(within(sources).getByText("alex@northstar.example.com")).toBeInTheDocument();
    expect(screen.getByText("Run · 5 miles")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("checkbox", { name: "Show Personal" }));
    expect(screen.getByRole("checkbox", { name: "Show Personal" })).toHaveAttribute("aria-checked", "false");
    expect(screen.queryByText("Run · 5 miles")).not.toBeInTheDocument();

    // The frame opens with Northstar's rules showing; its name closes and reopens them.
    expect(screen.getByTestId("calendar-rules")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Northstar rules" }));
    expect(screen.queryByTestId("calendar-rules")).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Northstar rules" }));
    const rules = screen.getByTestId("calendar-rules");
    expect(within(rules).getByText("Keep Friday afternoons free")).toBeInTheDocument();
    fireEvent.keyDown(document, { key: "Escape" });
    expect(screen.queryByTestId("calendar-rules")).not.toBeInTheDocument();
  });
});

describe("Notes (W5.2)", () => {
  it("reads the first line as the title and ticks a to-do in place", () => {
    const text = "Studio\nTiles are **$1,400**.\nTo do\n- [x] Pick color\n- [ ] Confirm order";
    const doc = readNote(text);
    expect(doc.title).toBe("Studio");
    expect(doc.body).toEqual(["Tiles are **$1,400**."]);
    expect(doc.todos.map((t) => [t.text, t.done])).toEqual([
      ["Pick color", true],
      ["Confirm order", false],
    ]);
    expect(doc.preview).toBe("Tiles are $1,400.");
    expect(setTodo(text, doc.todos[1]!.line, true)).toContain("- [x] Confirm order");
  });

  it("shows the frame's folders, list and open note, and Yes ticks the suggested to-do", () => {
    const store = renderPage(<DiaryPage />, { demo: true });
    expect(store.getState().sidebarOpen).toBe(false);
    expect(screen.getByTestId("notes-folder-private")).toHaveTextContent("Your teammates can’t read this folder");
    expect(screen.getByRole("heading", { name: "Toronto studio: tiles and dates" })).toBeInTheDocument();

    const todo = screen.getByRole("checkbox", { name: "Ask if the tiles arrive before Jan 4" });
    expect(todo).toHaveAttribute("aria-checked", "false");
    fireEvent.click(screen.getByRole("button", { name: "Yes, tick it off" }));
    expect(screen.getByRole("checkbox", { name: "Ask if the tiles arrive before Jan 4" })).toHaveAttribute("aria-checked", "true");
    expect(screen.queryByTestId("note-suggestion")).not.toBeInTheDocument();

    fireEvent.click(screen.getByTestId("note-item-demo-launch"));
    expect(screen.getByRole("heading", { name: "Launch email" })).toBeInTheDocument();
  });

  it("live: saves a ticked to-do back into the note, and shows OpenSecond's notes under their own view", () => {
    const book = loadDiaryBook(true);
    const today = new Date();
    const day = `${today.getFullYear()}-${String(today.getMonth() + 1).padStart(2, "0")}-${String(today.getDate()).padStart(2, "0")}`;
    const at = today.toISOString();
    saveDiaryBook(
      {
        ...book,
        notes: [
          { uid: "n1", who: "owner", day, at, text: "Errands\n- [ ] Post office", created: at, updated: at },
          {
            uid: "n2",
            who: "assistant",
            day,
            at: new Date(today.getTime() - 60_000).toISOString(),
            text: "Closed 4 steps",
            created: at,
            updated: at,
          },
        ],
      },
      true,
    );
    renderPage(<DiaryPage />);
    expect(screen.getByTestId("notes-folder-assistant")).toHaveTextContent("From OpenSecond");
    fireEvent.click(screen.getByTestId("note-item-n1"));
    fireEvent.click(screen.getByRole("checkbox", { name: "Post office" }));
    expect(loadDiaryBook(true).notes.find((n) => n.uid === "n1")?.text).toBe("Errands\n- [x] Post office");

    fireEvent.click(screen.getByTestId("notes-folder-assistant"));
    const list = screen.getByTestId("notes-list");
    expect(within(list).getByText("Closed 4 steps")).toBeInTheDocument();
    expect(within(list).queryByText("Errands")).not.toBeInTheDocument();
  });
});

describe("Folded sidebar rail and Peek (W5.2)", () => {
  it("opens the sidebar from the rail and peeks at the first chats", () => {
    const store = renderPage(<CollapsedSidebarRail isMac />);
    act(() => store.getState().setSidebarOpen(false));
    fireEvent.click(screen.getByTestId("rail-peek-trigger"));
    const peek = screen.getByRole("dialog", { name: "Peek" });
    expect(within(peek).getByText(/pins the sidebar back/)).toBeInTheDocument();
    // Peek lists at most 4 rows; teammate rows expose both the ring button and chat button.
    expect(within(peek).getAllByTestId(/^peek-row-chat-/).length).toBeGreaterThan(0);
    expect(within(peek).getAllByTestId(/^peek-row-chat-/).length).toBeLessThanOrEqual(4);

    fireEvent.click(screen.getByRole("button", { name: "Open sidebar" }));
    expect(store.getState().sidebarOpen).toBe(true);
  });
});

describe("Live browser (W5.3)", () => {
  it("shows the thread and the Live card, and Take over hands the page to you and back", () => {
    renderPage(<BrowserPage />, { demo: true });
    expect(screen.getByText("Book me Seattle → Toronto on Jan 8, aisle seat, under $300.")).toBeInTheDocument();
    expect(screen.getByTestId("browser-live")).toHaveTextContent("airline.example.com");
    expect(screen.getByTestId("browser-status")).toHaveTextContent("Scout is driving");

    fireEvent.click(within(screen.getByTestId("browser-your-turn")).getByRole("button", { name: "Take over" }));
    expect(screen.getByTestId("browser-status")).toHaveTextContent("You're driving");
    expect(screen.queryByTestId("browser-your-turn")).not.toBeInTheDocument();

    fireEvent.click(screen.getByTestId("browser-handback-btn"));
    expect(screen.getByTestId("browser-takeover-btn")).toBeInTheDocument();
    expect(screen.getByTestId("browser-status")).toHaveTextContent("Scout is driving");
  });

  it("keeps the tabs and stream options under Context", () => {
    renderPage(<BrowserPage />);
    fireEvent.click(screen.getByRole("tab", { name: "Context" }));
    expect(screen.getByTestId("browser-context")).toBeInTheDocument();
    expect(screen.getByRole("switch", { name: "Show Chrome controls" })).toBeInTheDocument();
  });
});
