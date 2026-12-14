import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { OpenSecondApiClient } from "@/api/client.ts";
import type { FocusRoomStateResponse, Issue, PluginDescriptor } from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { ChatRoomView } from "@/features/chat/ChatRoomView.tsx";
import { TaskDetailPage } from "@/features/tasks/TaskDetailPage.tsx";
import { resetIslands } from "@/features/chat/roomIslandStore.ts";
import type { RoomAgentThread } from "@/features/shell/liveAgentWork.ts";
import { resetRoomFocusStates } from "@/plugins/focus/roomFocusState.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { FocusToggle } from "./FocusToggle.tsx";
import { WorkStrip, requestCloseTab } from "./WorkStrip.tsx";
import { buildStripItems } from "./workStripItems.ts";
import { closeSplit, finishStripTask, openSplit, resetWorkStrip, setFocusOpen, workStripStore } from "./workStripStore.ts";

const FOCUS_PLUGIN = {
  id: "focus",
  name: "Focus",
  enabled: true,
  uiSlots: [{ slot: "chat.rightRail", slotId: "focus-stack-rail", title: "Focus", priority: 80 }],
} as unknown as PluginDescriptor;

beforeEach(() => {
  localStorage.clear();
  resetWorkStrip();
  resetRoomFocusStates();
  resetIslands();
});

afterEach(() => {
  cleanup();
  localStorage.clear();
});

function renderWith(ui: ReactNode, store = createWorkspaceStore({ demoMode: null })) {
  render(
    <ThemeProvider>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>{ui}</WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
  return store;
}

/** The preview hut's Design System room: task 301 runs 3/7, task 302 waits on you, task 304 is ready for review. */
function roomThree(ui: ReactNode = <WorkStrip isMac={false} />) {
  const store = createWorkspaceStore({ demoMode: null });
  act(() => store.getState().selectRoom(3));
  return renderWith(ui, store);
}

const statusOf = (store: ReturnType<typeof createWorkspaceStore>, id: number) =>
  store.getState().state?.issues?.find((i) => i.id === id)?.status;

function thread(taskId: number, state: "running" | "waiting" | "finished", planDone = 1, planTotal = 4): RoomAgentThread {
  return {
    id: `task:${taskId}`,
    taskId,
    sessionId: null,
    roomId: 9,
    roomName: "Room",
    title: `Task ${taskId}`,
    policy: "guarded",
    state,
    running: state === "running",
    waiting: state === "waiting",
    finished: state === "finished",
    planDone,
    planTotal,
    step: null,
    place: null,
    since: null,
    updated: "2026-12-10T09:00:00Z",
  };
}

const issue = (id: number, status: Issue["status"] = "working") =>
  ({ id, key: `T-${id}`, title: `Task ${id}`, status, owner: "assistant" }) as Issue;

function focusWith(frames: { id: string; taskId?: number; status: string }[], activeFrameId: string | null, stack: string[] = []) {
  return {
    roomId: 9,
    activeFrameId,
    returnStack: stack.map((frameId) => ({ frameId })),
    frames: frames.map((f) => ({ ...f, title: `Frame ${f.id}`, progress: 0.5 })),
    steps: [],
  } as unknown as FocusRoomStateResponse;
}

describe("The strip's items", () => {
  it("leads with Focus's active frame, then paused frames in stack order, then other live work, then pins, each task once", () => {
    const items = buildStripItems({
      focus: focusWith(
        [
          { id: "b", taskId: 2, status: "suspended" },
          { id: "a", taskId: 1, status: "active" },
          { id: "c", status: "suspended" },
        ],
        "a",
        ["c", "b"],
      ),
      threads: [thread(1, "running", 4, 6), thread(3, "waiting")],
      pins: [
        { id: "task-5", kind: "task", taskId: 5, title: "Pinned five" },
        { id: "task-1", kind: "task", taskId: 1, title: "Again" },
      ],
      dismissed: {},
      finished: [],
      issues: [issue(1), issue(2), issue(3), issue(5)],
    });
    expect(items.map((i) => i.id)).toEqual(["task-1", "frame-c", "task-2", "task-3", "task-5"]);
    // The active frame and its live run are one tab, with the run's live step count.
    expect(items[0]).toMatchObject({ focusActive: true, done: 4, total: 6, ring: "running", pinned: true });
    expect(items[3]).toMatchObject({ waiting: true, ring: "waiting" });
  });

  it("drops done, archived and popped work, and keeps closed items off until they start waiting on you", () => {
    const base = {
      focus: focusWith(
        [
          { id: "a", taskId: 1, status: "completed" },
          { id: "b", taskId: 2, status: "active" },
        ],
        "b",
      ),
      threads: [thread(1, "running"), thread(3, "running"), thread(4, "finished"), thread(6, "running")],
      pins: [],
      finished: [6],
      issues: [issue(1), issue(2), issue(3), issue(4, "done"), issue(6)],
    };
    expect(buildStripItems({ ...base, dismissed: {} }).map((i) => i.id)).toEqual(["task-2", "task-3"]);
    // Closed while running: it stays off; once it waits on you, it is back.
    expect(buildStripItems({ ...base, dismissed: { "task-3": false } }).map((i) => i.id)).toEqual(["task-2"]);
    const waiting = { ...base, threads: [thread(3, "waiting")] };
    expect(buildStripItems({ ...waiting, dismissed: { "task-3": false } }).map((i) => i.id)).toEqual(["task-2", "task-3"]);
    // Closed while it already waited: it stays off.
    expect(buildStripItems({ ...waiting, dismissed: { "task-3": true } }).map((i) => i.id)).toEqual(["task-2"]);
  });
});

describe("Work strip", () => {
  it("opens above a room with live work and leaves the bare 36px window strip when the room is idle or off its pages", async () => {
    const store = roomThree();
    const chat = await screen.findByTestId("work-strip-tab-chat");
    expect(chat).toHaveAttribute("aria-selected", "true");
    expect(screen.getByTestId("work-strip")).toHaveAttribute("data-state", "open");
    expect(screen.getByTestId("work-strip-tab-task-301")).toHaveTextContent("3/7");
    expect(screen.getByTestId("work-strip-tab-task-302")).toHaveTextContent("you");
    // Empty ground drags the window; tabs and buttons don't.
    expect(screen.getByTestId("work-strip")).toHaveClass("eh-drag-region");
    expect(screen.getByTestId("work-strip-tab-task-301")).toHaveClass("eh-no-drag");
    expect(workStripStore.getState().openRoom).toBe(3);

    act(() => store.getState().navigate({ kind: "tasks" }));
    expect(screen.getByTestId("work-strip")).toHaveAttribute("data-state", "idle");
    expect(screen.getByTestId("work-strip").style.height).toBe("36px");
    expect(screen.getByTestId("work-strip")).toHaveClass("eh-drag-region");
    expect(workStripStore.getState().openRoom).toBeNull();

    act(() => store.getState().selectRoom(7));
    expect(screen.getByTestId("work-strip")).toHaveAttribute("data-state", "idle");
  });

  it("keeps the room's task open as the active tab, and melts the active tab into the card", async () => {
    const store = roomThree();
    await screen.findByTestId("work-strip-tab-chat");
    fireEvent.click(within(screen.getByTestId("work-strip-tab-task-301")).getByRole("tab"));
    expect(store.getState().route).toEqual({ kind: "task", taskId: 301 });
    const tab = screen.getByTestId("work-strip-tab-task-301");
    expect(tab).toHaveAttribute("data-active", "true");
    expect(tab.style.background).toBe("var(--eh-surface)");
    expect(tab.style.marginBottom).toBe("-1px");
    expect(screen.getByTestId("work-strip-tab-chat")).toHaveAttribute("aria-selected", "false");
  });

  it("sits Chat or the Chat ◫ Task tab flush on the card's left edge while active, but not on the Mac's folded sidebar", async () => {
    const store = roomThree();
    await screen.findByTestId("work-strip-tab-chat");
    const strip = () => screen.getByTestId("work-strip");
    expect(strip()).toHaveAttribute("data-flush-left", "true");
    act(() => openSplit(3, 301));
    expect(strip()).toHaveAttribute("data-flush-left", "true");
    expect(screen.getByTestId("work-strip-pair").style.marginLeft).toBe("0px");
    act(() => closeSplit(3, (open) => store.getState().setSidebarOpen(open)));
    fireEvent.click(within(screen.getByTestId("work-strip-tab-task-301")).getByRole("tab"));
    expect(strip()).not.toHaveAttribute("data-flush-left");
  });

  it("keeps the strip clear of the Mac's window buttons with the sidebar folded", async () => {
    const store = roomThree(<WorkStrip isMac />);
    await screen.findByTestId("work-strip-tab-chat");
    act(() => store.getState().setSidebarOpen(false));
    expect(screen.getByTestId("work-strip")).not.toHaveAttribute("data-flush-left");
    expect(screen.getByTestId("work-strip").style.paddingLeft).toBe("66px");
  });

  it("closes a tab with × from the strip only: the task is never marked done, and an open one returns to Chat", async () => {
    const store = roomThree();
    const applySettings = vi.fn();
    const client = { applySettings } as unknown as OpenSecondApiClient;
    store.setState({ getClient: () => client });
    await screen.findByTestId("work-strip-tab-chat");
    act(() => store.getState().navigate({ kind: "task", taskId: 301 }));

    fireEvent.click(screen.getByTestId("work-strip-close-task-301"));
    expect(screen.queryByTestId("work-strip-tab-task-301")).not.toBeInTheDocument();
    expect(store.getState().route).toEqual({ kind: "room", roomId: 3 });
    expect(statusOf(store, 301)).toBe("working");
    expect(applySettings).not.toHaveBeenCalled();
    expect(workStripStore.getState().finished).toEqual([]);
  });

  it("closes the active tab with Ctrl+W (⌘W on the Mac) without finishing it, and leaves Chat to the window", async () => {
    const store = roomThree();
    await screen.findByTestId("work-strip-tab-chat");
    // On Chat there is no tab to close: the Mac's ⌘W falls through to closing the window.
    expect(requestCloseTab()).toBe(false);

    act(() => store.getState().navigate({ kind: "task", taskId: 302 }));
    fireEvent.keyDown(window, { key: "w", ctrlKey: true });
    expect(store.getState().route).toEqual({ kind: "room", roomId: 3 });
    expect(screen.queryByTestId("work-strip-tab-task-302")).not.toBeInTheDocument();
    expect(statusOf(store, 302)).toBe("waiting");

    act(() => store.getState().navigate({ kind: "task", taskId: 301 }));
    let handled = false;
    act(() => {
      handled = requestCloseTab();
    });
    expect(handled).toBe(true);
    expect(statusOf(store, 301)).toBe("working");
    expect(screen.queryByTestId("work-strip-tab-task-301")).not.toBeInTheDocument();
  });

  it("⌥-click docks a task beside Chat as one Chat ◫ Task tab, tucks Focus into the header and brings it back on unsplit", async () => {
    const store = roomThree(
      <>
        <WorkStrip isMac={false} />
        <FocusToggle roomId={3} />
      </>,
    );
    act(() => {
      store.setState({ plugins: [FOCUS_PLUGIN] });
      setFocusOpen(true);
    });
    await screen.findByTestId("work-strip-tab-chat");
    expect(screen.getByTestId("chat-inspector-toggle")).toHaveAttribute("aria-expanded", "true");

    fireEvent.click(within(screen.getByTestId("work-strip-tab-task-301")).getByRole("tab"), { altKey: true });
    expect(workStripStore.getState().rooms[3]?.split).toBe(301);
    expect(store.getState().route).toEqual({ kind: "room", roomId: 3 });
    const pair = screen.getByTestId("work-strip-pair");
    expect(pair).toHaveTextContent("Chat");
    expect(pair).toHaveTextContent("Ship the onboarding checklist redesign");
    const toggle = screen.getByTestId("chat-inspector-toggle");
    expect(toggle).toHaveAttribute("data-tucked", "true");
    expect(toggle).toHaveAttribute("aria-expanded", "false");
    // Tucked, the chip peeks Focus instead of reopening the rail beside the chat.
    fireEvent.click(toggle);
    expect(workStripStore.getState()).toMatchObject({ focusPeek: true, focusOpen: false });

    fireEvent.click(screen.getByTestId("work-strip-unsplit"));
    expect(workStripStore.getState().rooms[3]?.split).toBeNull();
    expect(workStripStore.getState()).toMatchObject({ focusOpen: true, focusPeek: false });
    expect(screen.queryByTestId("work-strip-pair")).not.toBeInTheDocument();
    expect(statusOf(store, 301)).toBe("working");
  });

  it("splits from the tab's right-click menu, folding the sidebar to its rail below 1000px and reopening it after", async () => {
    const width = window.innerWidth;
    Object.defineProperty(window, "innerWidth", { configurable: true, value: 960 });
    try {
      const store = roomThree();
      act(() => store.getState().setSidebarOpen(true));
      await screen.findByTestId("work-strip-tab-chat");
      fireEvent.contextMenu(screen.getByTestId("work-strip-tab-task-302"));
      fireEvent.click(screen.getByRole("menuitem", { name: /Split beside Chat/ }));
      expect(workStripStore.getState().rooms[3]?.split).toBe(302);
      expect(store.getState().sidebarOpen).toBe(false);
      act(() => closeSplit(3, (open) => store.getState().setSidebarOpen(open)));
      expect(store.getState().sidebarOpen).toBe(true);
    } finally {
      Object.defineProperty(window, "innerWidth", { configurable: true, value: width });
    }
  });

  it("puts the docked task beside the chat; its × closes only the split and the island stays off the chat", async () => {
    const store = roomThree(
      <>
        <WorkStrip isMac={false} />
        <div className="flex h-[600px]">
          <ChatRoomView roomId={3} isMac={false} onOpenExternal={() => undefined} />
        </div>
      </>,
    );
    await screen.findByTestId("work-strip-tab-chat");
    // Live work is on the strip, so nothing floats over the messages.
    expect(screen.queryByTestId("room-island")).not.toBeInTheDocument();

    act(() => openSplit(3, 301));
    expect(await screen.findByTestId("task-split-pane")).toBeInTheDocument();
    const close = await screen.findByTestId("task-split-close", undefined, { timeout: 4000 });
    expect(screen.getByTestId("task-split-title")).toHaveTextContent("Ship the onboarding checklist redesign");
    expect(screen.queryByTestId("task-split-with-chat")).not.toBeInTheDocument();
    fireEvent.click(close);
    await waitFor(() => expect(screen.queryByTestId("task-split-pane")).not.toBeInTheDocument());
    expect(workStripStore.getState().rooms[3]?.split).toBeNull();
    expect(statusOf(store, 301)).toBe("working");
    expect(screen.getByTestId("work-strip-tab-task-301")).toBeInTheDocument();
  });

  it("finishing a task (Mark done, ⌘D or Complete & Pop) takes its tab off the strip and closes its split", async () => {
    roomThree();
    await screen.findByTestId("work-strip-tab-chat");
    act(() => openSplit(3, 302));
    expect(screen.getByTestId("work-strip-pair")).toBeInTheDocument();
    act(() => finishStripTask(302));
    expect(workStripStore.getState().rooms[3]?.split).toBeNull();
    expect(screen.queryByTestId("work-strip-pair")).not.toBeInTheDocument();
    expect(screen.queryByTestId("work-strip-tab-task-302")).not.toBeInTheDocument();
    expect(screen.getByTestId("work-strip-tab-task-301")).toBeInTheDocument();
  });

  it("leaves the bare window strip once the last tab is closed", async () => {
    const store = roomThree();
    await screen.findByTestId("work-strip-tab-chat");
    for (const id of [301, 302, 304]) fireEvent.click(screen.getByTestId(`work-strip-close-task-${id}`));
    expect(screen.getByTestId("work-strip")).toHaveAttribute("data-state", "idle");
    expect(workStripStore.getState().openRoom).toBeNull();
    expect([301, 302, 304].map((id) => statusOf(store, id))).toEqual(["working", "waiting", "working"]);
  });

  it("Task Details docks itself beside Chat in one click, and its Mark done takes its tab off the strip", async () => {
    const store = roomThree(
      <>
        <WorkStrip isMac={false} />
        <TaskDetailPage taskId={304} isMac={false} onOpenExternal={() => undefined} />
      </>,
    );
    act(() => store.getState().navigate({ kind: "task", taskId: 304 }));
    await screen.findByTestId("work-strip-tab-task-304");
    fireEvent.click(screen.getByTestId("task-split-with-chat"));
    expect(workStripStore.getState().rooms[3]?.split).toBe(304);
    expect(store.getState().route).toEqual({ kind: "room", roomId: 3 });

    const markDone = screen.getByTestId("task-primary-action");
    expect(markDone).toHaveTextContent("Mark done");
    fireEvent.click(markDone);
    expect(workStripStore.getState().finished).toEqual([304]);
    expect(workStripStore.getState().rooms[3]?.split).toBeNull();
    expect(screen.queryByTestId("work-strip-tab-task-304")).not.toBeInTheDocument();
  });

  it("hover shows only × on a tab; split lives in the right-click menu, whose Close tab never finishes the task", async () => {
    const store = roomThree();
    await screen.findByTestId("work-strip-tab-chat");
    const tab = screen.getByTestId("work-strip-tab-task-301");
    // One hover control: the tab's ×. No inline split button on any tab.
    expect(within(tab).getByRole("tab")).toHaveAccessibleName("E-301 Ship the onboarding checklist redesign");
    expect(
      within(tab)
        .getAllByRole("button")
        .map((b) => b.getAttribute("aria-label")),
    ).toEqual(["Close Ship the onboarding checklist redesign tab"]);
    expect(document.querySelector('[data-testid^="work-strip-split-"]')).toBeNull();

    fireEvent.contextMenu(tab);
    expect(screen.getAllByRole("menuitem").map((m) => m.textContent)).toEqual(["Split beside ChatAlt-click", "Close tab"]);
    fireEvent.click(screen.getByRole("menuitem", { name: /Close tab/ }));
    expect(screen.queryByTestId("work-strip-tab-task-301")).not.toBeInTheDocument();
    expect(statusOf(store, 301)).toBe("working");
    expect(workStripStore.getState().finished).toEqual([]);
  });

  it("right-click on the paired Chat ◫ Task tab offers Close split, Open full view and Close tab; Chat alone has no menu", async () => {
    const store = roomThree();
    await screen.findByTestId("work-strip-tab-chat");
    // Chat on its own: no × and no menu of its own.
    expect(within(screen.getByTestId("work-strip-tab-chat").parentElement!).queryAllByRole("button")).toHaveLength(0);
    fireEvent.contextMenu(screen.getByTestId("work-strip-tab-chat"));
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();

    fireEvent.contextMenu(screen.getByTestId("work-strip-tab-task-301"));
    fireEvent.click(screen.getByRole("menuitem", { name: /Split beside Chat/ }));
    expect(workStripStore.getState().rooms[3]?.split).toBe(301);

    fireEvent.contextMenu(screen.getByTestId("work-strip-pair"));
    expect(screen.getAllByRole("menuitem").map((m) => m.textContent)).toEqual(["Close split", "Open full view", "Close tab"]);
    fireEvent.click(screen.getByRole("menuitem", { name: "Open full view" }));
    expect(workStripStore.getState().rooms[3]?.split).toBeNull();
    expect(store.getState().route).toEqual({ kind: "task", taskId: 301 });

    // Docked again: Close split from the pair's menu only closes the split.
    act(() => openSplit(3, 301));
    act(() => store.getState().selectRoom(3));
    fireEvent.contextMenu(screen.getByTestId("work-strip-pair"));
    fireEvent.click(screen.getByRole("menuitem", { name: "Close split" }));
    expect(workStripStore.getState().rooms[3]?.split).toBeNull();
    expect(screen.getByTestId("work-strip-tab-task-301")).toBeInTheDocument();

    // Close tab on the pair takes the docked task off the strip (and closes the split), never finishing it.
    act(() => openSplit(3, 301));
    fireEvent.contextMenu(screen.getByTestId("work-strip-pair"));
    fireEvent.click(screen.getByRole("menuitem", { name: "Close tab" }));
    expect(workStripStore.getState().rooms[3]?.split).toBeNull();
    expect(screen.queryByTestId("work-strip-tab-task-301")).not.toBeInTheDocument();
    expect(statusOf(store, 301)).toBe("working");
  });
});
