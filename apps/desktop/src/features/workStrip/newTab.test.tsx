import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import type { Issue } from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { resetIslands } from "@/features/chat/roomIslandStore.ts";
import { resetRoomSidebar, roomSidebarStore } from "@/features/chat/sidebar/roomSidebarStore.ts";
import { resetRoomFocusStates } from "@/plugins/focus/roomFocusState.ts";
import { WorkspaceStoreProvider, useWorkspace } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { NewTabPage } from "./NewTabPage.tsx";
import { matchScore, searchTasks, shortcutGroups } from "./newTabSearch.ts";
import { WorkStrip, requestCloseTab } from "./WorkStrip.tsx";
import { openSplit, resetWorkStrip, workStripStore } from "./workStripStore.ts";

beforeEach(() => {
  localStorage.clear();
  resetWorkStrip();
  resetRoomFocusStates();
  resetIslands();
  resetRoomSidebar();
});

afterEach(() => {
  cleanup();
  localStorage.clear();
});

/** The page under the strip, as the shell's route outlet draws it for a New tab. */
function Page({ isMac }: { isMac: boolean }) {
  const route = useWorkspace((s) => s.route);
  return route.kind === "newTab" ? <NewTabPage roomId={route.roomId} isMac={isMac} /> : null;
}

/** The preview workspace's Design System channel: task 301 runs, 302 waits on you, 304 is ready for review. */
function channelThree(isMac = false) {
  const store = createWorkspaceStore({ demoMode: null });
  act(() => store.getState().selectRoom(3));
  render(
    <ThemeProvider>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>
          <WorkStrip isMac={isMac} />
          <Page isMac={isMac} />
        </WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
  return store;
}

const statusOf = (store: ReturnType<typeof createWorkspaceStore>, id: number) =>
  store.getState().state?.issues?.find((i) => i.id === id)?.status;

/** A real middle click: the press (whose default would start autoscroll) and the auxclick that closes. */
function middleClick(el: Element): { pressPrevented: boolean } {
  const press = new MouseEvent("mousedown", { bubbles: true, cancelable: true, button: 1 });
  act(() => {
    el.dispatchEvent(press);
    el.dispatchEvent(new MouseEvent("auxclick", { bubbles: true, cancelable: true, button: 1 }));
  });
  return { pressPrevented: press.defaultPrevented };
}

async function openNewTabWithPlus() {
  fireEvent.click(screen.getByTestId("work-strip-add"));
  return screen.findByTestId("new-tab-search");
}

describe("Middle click on the strip", () => {
  it("closes a task tab like its ×, swallowing the press so no autoscroll starts, and never finishes the task", async () => {
    const store = channelThree();
    await screen.findByTestId("work-strip-tab-chat");
    act(() => store.getState().navigate({ kind: "task", taskId: 301 }));

    const { pressPrevented } = middleClick(within(screen.getByTestId("work-strip-tab-task-301")).getByRole("tab"));
    expect(pressPrevented).toBe(true);
    expect(screen.queryByTestId("work-strip-tab-task-301")).not.toBeInTheDocument();
    expect(store.getState().route).toEqual({ kind: "room", roomId: 3 });
    expect(statusOf(store, 301)).toBe("working");
    expect(workStripStore.getState().finished).toEqual([]);

    // An idle tab closes too, and stays on its own page meanwhile.
    middleClick(screen.getByTestId("work-strip-tab-task-302"));
    expect(screen.queryByTestId("work-strip-tab-task-302")).not.toBeInTheDocument();
    expect(statusOf(store, 302)).toBe("waiting");
  });

  it("leaves the pinned Chat alone, and a left or right click never closes anything", async () => {
    channelThree();
    const chat = await screen.findByTestId("work-strip-tab-chat");
    const { pressPrevented } = middleClick(chat);
    expect(pressPrevented).toBe(true);
    expect(screen.getByTestId("work-strip-tab-chat")).toBeInTheDocument();

    const tab = screen.getByTestId("work-strip-tab-task-304");
    act(() => {
      tab.dispatchEvent(new MouseEvent("auxclick", { bubbles: true, cancelable: true, button: 2 }));
    });
    expect(screen.getByTestId("work-strip-tab-task-304")).toBeInTheDocument();
  });

  it("closes a docked task's tab and its split from the Chat ◫ Task tab, keeping Chat", async () => {
    const store = channelThree();
    await screen.findByTestId("work-strip-tab-chat");
    act(() => openSplit(3, 301));
    const pair = screen.getByTestId("work-strip-pair");
    middleClick(within(pair).getByTestId("work-strip-tab-chat"));
    expect(workStripStore.getState().rooms[3]?.split).toBe(301);

    middleClick(within(pair).getByTestId("work-strip-tab-task-301"));
    expect(workStripStore.getState().rooms[3]?.split).toBeNull();
    expect(screen.queryByTestId("work-strip-pair")).not.toBeInTheDocument();
    expect(screen.queryByTestId("work-strip-tab-task-301")).not.toBeInTheDocument();
    expect(screen.getByTestId("work-strip-tab-chat")).toBeInTheDocument();
    expect(statusOf(store, 301)).toBe("working");
  });
});

describe("New tab", () => {
  it("+ opens a real New tab with the cursor in its search field; + again focuses it instead of stacking another", async () => {
    const store = channelThree();
    await screen.findByTestId("work-strip-tab-chat");
    const input = await openNewTabWithPlus();
    expect(store.getState().route).toEqual({ kind: "newTab", roomId: 3 });
    expect(input).toHaveFocus();
    expect(input).toHaveAttribute("placeholder", "Search tasks by T-n or title, or type a new task…");
    const tab = screen.getByTestId("work-strip-tab-new-tab");
    expect(tab).toHaveAttribute("data-active", "true");
    expect(within(tab).getByRole("tab")).toHaveAccessibleName("New tab");
    expect(screen.getByTestId("work-strip-tab-chat")).toHaveAttribute("aria-selected", "false");

    act(() => input.blur());
    fireEvent.click(screen.getByTestId("work-strip-add"));
    expect(screen.getAllByTestId("work-strip-tab-new-tab")).toHaveLength(1);
    expect(screen.getByTestId("new-tab-search")).toHaveFocus();
  });

  it("Ctrl+T opens it off the Mac and ⌘T on the Mac, even from a channel with nothing at work; Calendar keeps its ⌘T", async () => {
    const store = channelThree();
    await screen.findByTestId("work-strip-tab-chat");
    fireEvent.keyDown(window, { key: "t", ctrlKey: true });
    expect(store.getState().route).toEqual({ kind: "newTab", roomId: 3 });
    expect(await screen.findByTestId("new-tab-search")).toHaveFocus();
    cleanup();

    const mac = channelThree(true);
    act(() => mac.getState().selectRoom(7));
    expect(screen.getByTestId("work-strip")).toHaveAttribute("data-state", "idle");
    fireEvent.keyDown(window, { key: "t", ctrlKey: true });
    expect(mac.getState().route).toEqual({ kind: "room", roomId: 7 });
    fireEvent.keyDown(window, { key: "t", metaKey: true });
    expect(mac.getState().route).toEqual({ kind: "newTab", roomId: 7 });
    expect(await screen.findByTestId("work-strip-tab-new-tab")).toHaveAttribute("data-active", "true");

    act(() => mac.getState().navigate({ kind: "calendar" }));
    fireEvent.keyDown(window, { key: "t", metaKey: true });
    expect(mac.getState().route).toEqual({ kind: "calendar" });
  });

  it("closes with ×, a middle click or Ctrl+W (⌘W's close event on the Mac), landing back on Chat", async () => {
    const store = channelThree();
    await screen.findByTestId("work-strip-tab-chat");
    await openNewTabWithPlus();
    fireEvent.click(screen.getByTestId("work-strip-close-new-tab"));
    expect(screen.queryByTestId("work-strip-tab-new-tab")).not.toBeInTheDocument();
    expect(store.getState().route).toEqual({ kind: "room", roomId: 3 });

    await openNewTabWithPlus();
    middleClick(screen.getByTestId("work-strip-tab-new-tab"));
    expect(screen.queryByTestId("work-strip-tab-new-tab")).not.toBeInTheDocument();

    await openNewTabWithPlus();
    fireEvent.keyDown(window, { key: "w", ctrlKey: true });
    expect(screen.queryByTestId("work-strip-tab-new-tab")).not.toBeInTheDocument();
    expect(store.getState().route).toEqual({ kind: "room", roomId: 3 });

    await openNewTabWithPlus();
    let handled = false;
    act(() => {
      handled = requestCloseTab();
    });
    expect(handled).toBe(true);
    expect(workStripStore.getState().rooms[3]?.newTab).toBe(false);
  });

  it("stays on the strip while you visit Chat, and its tab brings it back", async () => {
    const store = channelThree();
    await screen.findByTestId("work-strip-tab-chat");
    await openNewTabWithPlus();
    fireEvent.click(screen.getByTestId("work-strip-tab-chat"));
    expect(store.getState().route).toEqual({ kind: "room", roomId: 3 });
    const tab = screen.getByTestId("work-strip-tab-new-tab");
    expect(tab).not.toHaveAttribute("data-active");
    fireEvent.click(within(tab).getByRole("tab"));
    expect(store.getState().route).toEqual({ kind: "newTab", roomId: 3 });
    expect(await screen.findByTestId("new-tab-search")).toHaveFocus();
  });

  it("with nothing typed, lists what needs you, what is working and what you opened lately", async () => {
    const store = channelThree();
    await screen.findByTestId("work-strip-tab-chat");
    act(() => store.getState().navigate({ kind: "task", taskId: 303 }));
    act(() => store.getState().selectRoom(3));
    await openNewTabWithPlus();
    expect(screen.getAllByTestId(/^new-tab-group-/).map((g) => g.textContent)).toEqual(["Needs you", "Working", "Recent"]);
    const needs = screen.getByRole("group", { name: "Needs you" });
    expect(within(needs).getByTestId("new-tab-row-302")).toBeInTheDocument();
    const working = screen.getByRole("group", { name: "Working" });
    expect(within(working).getByTestId("new-tab-row-301")).toBeInTheDocument();
    // The task opened a moment ago leads Recent.
    const recent = screen.getByRole("group", { name: "Recent" });
    expect(within(recent).getAllByRole("option")[0]).toHaveAttribute("data-testid", "new-tab-row-303");

    // One click opens a shortcut right here.
    fireEvent.click(within(working).getByTestId("new-tab-row-301"));
    expect(roomSidebarStore.getState().open).toBe(true);
    expect(roomSidebarStore.getState().rooms[3]?.activeThreadId).toBe("task:301");
  });

  it("filters live by key or title, and Enter opens the highlighted task in place of New tab", async () => {
    const store = channelThree();
    await screen.findByTestId("work-strip-tab-chat");
    const input = await openNewTabWithPlus();

    fireEvent.change(input, { target: { value: "E-302" } });
    expect(screen.getAllByRole("option").map((o) => o.getAttribute("data-testid"))).toEqual(["new-tab-row-302", "new-tab-create"]);
    expect(screen.getByTestId("new-tab-row-302")).toHaveAttribute("aria-selected", "true");

    fireEvent.change(input, { target: { value: "onboarding" } });
    const options = screen.getAllByRole("option");
    expect(options[0]).toHaveAttribute("data-testid", "new-tab-row-301");
    expect(options.at(-1)).toHaveAttribute("data-testid", "new-tab-create");
    expect(screen.getByTestId("new-tab-create")).toHaveTextContent("Create task “onboarding”");

    // ↓ moves the highlight; ↑ comes back; Enter opens it here.
    fireEvent.keyDown(input, { key: "ArrowDown" });
    expect(options[0]).toHaveAttribute("aria-selected", "false");
    fireEvent.keyDown(input, { key: "ArrowUp" });
    expect(screen.getByTestId("new-tab-row-301")).toHaveAttribute("aria-selected", "true");
    fireEvent.keyDown(input, { key: "Enter" });

    expect(roomSidebarStore.getState().open).toBe(true);
    expect(roomSidebarStore.getState().rooms[3]?.activeThreadId).toBe("task:301");
    expect(screen.queryByTestId("work-strip-tab-new-tab")).not.toBeInTheDocument();
    expect(screen.getByTestId("work-strip-tab-task-301")).toHaveAttribute("data-active", "true");
    expect(workStripStore.getState().rooms[3]?.newTab).toBe(false);
    // Back never returns to an empty New tab.
    expect(store.getState().history.some((r) => r.kind === "newTab")).toBe(false);
  });

  it("opens a task from another channel as a tab of this strip, and ⌥Enter docks one beside Chat", async () => {
    const store = channelThree();
    await screen.findByTestId("work-strip-tab-chat");
    const outside = store.getState().state!.issues!.find((i) => i.owner === "owner" && i.status !== "done")!;
    const input = await openNewTabWithPlus();
    fireEvent.change(input, { target: { value: outside.key } });
    fireEvent.keyDown(input, { key: "Enter" });
    expect(roomSidebarStore.getState().open).toBe(true);
    expect(roomSidebarStore.getState().rooms[3]?.activeThreadId).toBe(`task:${outside.id}`);
    expect(screen.getByTestId(`work-strip-tab-task-${outside.id}`)).toHaveAttribute("data-active", "true");

    act(() => store.getState().selectRoom(3));
    const again = await openNewTabWithPlus();
    fireEvent.change(again, { target: { value: "E-304" } });
    fireEvent.keyDown(again, { key: "Enter", altKey: true });
    expect(workStripStore.getState().rooms[3]?.split).toBe(304);
    expect(store.getState().route).toEqual({ kind: "room", roomId: 3 });
    expect(screen.getByTestId("work-strip-pair")).toHaveTextContent("Draft the beta invite email");
  });

  it("turns a query with no clean match into a new task, opened in this tab", async () => {
    const store = channelThree();
    await screen.findByTestId("work-strip-tab-chat");
    const input = await openNewTabWithPlus();
    const before = store.getState().state!.issues!.length;
    fireEvent.change(input, { target: { value: "Plan the spring offsite" } });
    expect(screen.getByTestId("new-tab-create")).toHaveAttribute("aria-selected", "true");
    fireEvent.keyDown(input, { key: "Enter" });

    await waitFor(() => expect(roomSidebarStore.getState().open).toBe(true));
    const issues = store.getState().state!.issues!;
    expect(issues).toHaveLength(before + 1);
    const made = issues.find((i) => i.title === "Plan the spring offsite")!;
    expect(roomSidebarStore.getState().rooms[3]?.activeThreadId).toBe(`task:${made.id}`);
    expect(screen.getByTestId(`work-strip-tab-task-${made.id}`)).toHaveAttribute("data-active", "true");
    expect(screen.queryByTestId("work-strip-tab-new-tab")).not.toBeInTheDocument();
  });

  it("clicking Create task makes it even when matches exist", async () => {
    const store = channelThree();
    await screen.findByTestId("work-strip-tab-chat");
    const input = await openNewTabWithPlus();
    fireEvent.change(input, { target: { value: "onboarding" } });
    fireEvent.click(screen.getByTestId("new-tab-create"));
    await waitFor(() => expect(roomSidebarStore.getState().open).toBe(true));
    expect(store.getState().state!.issues!.some((i) => i.title === "onboarding")).toBe(true);
  });
});

function task(id: number, title: string, extra: Partial<Issue> = {}): Issue {
  return {
    id,
    key: `E-${id}`,
    title,
    owner: "assistant",
    status: "todo",
    priority: 2,
    today: false,
    updated: "2026-12-01T00:00:00Z",
    ...extra,
  };
}

describe("New tab search", () => {
  it("ranks key matches first, then title from the start, at a word, anywhere, then project", () => {
    const t = task(4217, "Chrome-style new tab", { project: "Desktop Shell" });
    expect(matchScore(t, "E-4217")).toBe(100);
    expect(matchScore(t, "e4217")).toBe(100);
    expect(matchScore(t, "4217")).toBe(100);
    expect(matchScore(t, "42")).toBe(80);
    expect(matchScore(t, "chrome")).toBe(70);
    expect(matchScore(t, "new")).toBe(60);
    expect(matchScore(t, "ew ta")).toBe(45);
    expect(matchScore(t, "desktop")).toBe(30);
    expect(matchScore(t, "tab shell")).toBe(35);
    expect(matchScore(t, "zebra")).toBe(0);
  });

  it("puts open work and this channel's tasks ahead, and never lists archived ones", () => {
    const list = [
      { issue: task(1, "Tab order", { status: "done" }), here: true },
      { issue: task(2, "Tab polish"), here: false },
      { issue: task(3, "Tab sizes"), here: true },
      { issue: task(4, "Tab archive", { section: "archived" }), here: true },
    ];
    expect(searchTasks(list, "tab").map((r) => r.issue.id)).toEqual([3, 2, 1]);
    expect(searchTasks(list, "  ")).toEqual([]);
  });

  it("groups shortcuts once each: needs you, working, then lately opened before recently touched", () => {
    const list = [
      { issue: task(1, "Waits", { status: "waiting" }), here: false },
      { issue: task(2, "Runs", { status: "working" }), here: true },
      { issue: task(3, "Old", { updated: "2026-11-01T00:00:00Z" }), here: false },
      { issue: task(4, "New", { updated: "2026-12-10T00:00:00Z" }), here: false },
      { issue: task(5, "Shipped", { status: "done" }), here: true },
    ];
    const groups = shortcutGroups(list, [3]);
    expect(groups.map((g) => [g.id, g.tasks.map((t) => t.id)])).toEqual([
      ["needs", [1]],
      ["working", [2]],
      ["recent", [3, 4]],
    ]);
  });
});
