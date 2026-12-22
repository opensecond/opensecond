import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, describe, expect, it } from "vitest";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { RoomIsland } from "@/features/chat/RoomIsland.tsx";
import { islandVisible, resetIslands } from "@/features/chat/roomIslandStore.ts";
import { resetRoomSidebar, roomSidebarStore } from "@/features/chat/sidebar/roomSidebarStore.ts";
import { TaskDetailPage } from "@/features/tasks/TaskDetailPage.tsx";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { LiveAgentPill, formatRunningFor } from "./LiveAgentPill.tsx";
import { WorkspaceHeader } from "./WorkspaceHeader.tsx";
import { WorkspaceRail } from "./WorkspaceRail.tsx";
import { WorkspaceSidebar } from "./WorkspaceSidebar.tsx";

afterEach(() => {
  cleanup();
  localStorage.clear();
  resetIslands();
  resetRoomSidebar();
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

describe("Ambient live agent pill", () => {
  it("shows what runs across rooms, jumps into a thread, and links to all activity", () => {
    const store = renderWith(<LiveAgentPill />);

    // Preview Mode runs one assistant task, and a device run that works on another task: that run shows once, as its task.
    const pill = screen.getByTestId("live-agent-pill");
    expect(pill).toHaveTextContent("2 working");
    fireEvent.click(pill);
    const popover = screen.getByTestId("live-work-popover");
    expect(within(popover).getByTestId("live-work-task:301")).toHaveTextContent("Design System");
    expect(within(popover).getByTestId("live-work-task:301")).toHaveTextContent("3/7");
    expect(within(popover).getByTestId("live-work-task:301")).toHaveTextContent("Write component tests");
    expect(within(popover).getByTestId("live-work-task:204")).toHaveTextContent("Verify SSE v3 authoritative turn handoff");
    expect(within(popover).getByTestId("live-work-task:204")).toHaveTextContent("Testing quoting & message queue");
    expect(within(popover).queryByTestId("live-work-session:r-demo01")).not.toBeInTheDocument();

    fireEvent.click(within(popover).getByTestId("live-work-task:301"));
    expect(roomSidebarStore.getState().open).toBe(true);
    expect(roomSidebarStore.getState().rooms[3]?.activeThreadId).toBe("task:301");
    expect(store.getState().route).toEqual({ kind: "room", roomId: 3 });

    fireEvent.click(screen.getByTestId("live-agent-pill"));
    fireEvent.click(screen.getByTestId("live-work-all-activity"));
    expect(store.getState().route).toEqual({ kind: "settings", pane: "activity" });
  });

  it("is not rendered in WorkspaceSidebar even while work is running", () => {
    renderWith(<WorkspaceSidebar isMac={false} />);
    expect(screen.queryByTestId("live-agent-pill")).not.toBeInTheDocument();
  });

  it("is gone entirely, in the sidebar and the rail, when nothing runs", () => {
    const idle = createWorkspaceStore({ demoMode: "idle" });
    renderWith(
      <>
        <LiveAgentPill />
        <WorkspaceRail isMac={false} />
      </>,
      idle,
    );
    expect(screen.queryByTestId("live-agent-pill")).not.toBeInTheDocument();
    expect(screen.queryByTestId("rail-live-agent")).not.toBeInTheDocument();
  });

  it("puts a breathing dot with its count on the collapsed rail", () => {
    renderWith(<WorkspaceRail isMac={false} />);
    expect(screen.getByTestId("rail-live-agent")).toHaveAccessibleName("Agent work: 2 working");
  });

  it("says how long work has run in a few calm words", () => {
    const now = Date.parse("2026-12-09T12:00:00Z");
    expect(formatRunningFor("2026-12-09T11:59:40Z", now)).toBe("now");
    expect(formatRunningFor("2026-12-09T11:46:00Z", now)).toBe("14m");
    expect(formatRunningFor("2026-12-09T10:56:00Z", now)).toBe("1h 4m");
    expect(formatRunningFor(null, now)).toBe("");
  });
});

describe("Tasks badge", () => {
  it("counts only the person's open tasks", () => {
    const store = createWorkspaceStore({ demoMode: null });
    const base = store.getState().state!;
    const issue = { ...base.issues![0]!, status: "todo" as const, section: null };
    store.setState({
      state: {
        ...base,
        issues: [
          { ...issue, id: 1, owner: "owner" },
          { ...issue, id: 2, owner: "owner" },
          { ...issue, id: 3, owner: "owner", status: "done" as const },
          { ...issue, id: 4, owner: "assistant" },
          { ...issue, id: 5, owner: "assistant" },
        ],
      },
    });
    renderWith(<WorkspaceRail isMac={false} />, store);
    expect(screen.getByTestId("rail-nav-tasks")).toHaveAccessibleName("Tasks · 2");
  });
});

describe("Sidebar focus", () => {
  it("highlights an assistant thread's room, not Tasks; a personal task keeps rail Tasks active while hidden in sidebar", () => {
    const store = createWorkspaceStore({ demoMode: null });
    store.getState().navigate({ kind: "task", taskId: 301 });
    renderWith(
      <>
        <WorkspaceSidebar isMac={false} />
        <WorkspaceRail isMac={false} />
      </>,
      store,
    );
    expect(screen.getByTestId("sidebar-room-3")).toHaveAttribute("aria-current", "page");
    expect(screen.queryByTestId("sidebar-nav-tasks")).not.toBeInTheDocument();
    expect(screen.getByTestId("rail-room-3")).toHaveAttribute("aria-current", "page");
    expect(screen.getByTestId("rail-nav-tasks")).not.toHaveAttribute("aria-current");

    act(() => store.getState().navigate({ kind: "task", taskId: 311 }));
    expect(screen.getByTestId("rail-nav-tasks")).toHaveAttribute("aria-current", "page");
    expect(screen.getByTestId("sidebar-room-3")).not.toHaveAttribute("aria-current");
  });
});

describe("Room-scoped agent work", () => {
  it("floats a compact island of live work only, opening into rows with their own Stop and Review", () => {
    const store = renderWith(<RoomIsland roomId={3} roomName="Design System" />);
    const pill = screen.getByTestId("room-island-pill");
    expect(pill).toHaveTextContent("Ship the onboarding checklist redesign");
    expect(pill).toHaveTextContent("3/7");
    // The lead's ring runs at 3/7; another thread waits on you, so the +N carries an amber dot.
    expect(pill.querySelector("[data-ring-state]")).toHaveAttribute("data-ring-state", "running");
    expect(pill.querySelector("[data-ring-state]")).toHaveAttribute("data-ring-fraction", "0.43");
    expect(screen.getByTestId("room-island-more")).toHaveTextContent("+2");
    expect(screen.getByTestId("room-island-more").querySelector("[data-tone]")).toHaveAttribute("data-tone", "waiting");

    fireEvent.click(pill);
    const island = screen.getByTestId("room-island");
    expect(island).toHaveAttribute("data-open", "true");
    expect(island).toHaveTextContent("Live in Design System");
    expect(within(island).getByTestId("room-thread-301")).toHaveTextContent("3/7 · Write component tests");
    expect(within(island).getByTestId("room-thread-302")).toHaveTextContent("2/4 · Waiting on you");
    // A finished run reads ready for review with a closed ring; the unstarted backlog never floats here.
    expect(within(island).getByTestId("room-thread-304")).toHaveTextContent("5/5 · Ready for review");
    expect(within(island).getByTestId("room-thread-304").querySelector("[data-ring-state]")).toHaveAttribute("data-ring-state", "done");
    expect(within(island).queryByTestId("room-thread-303")).not.toBeInTheDocument();
    expect(island).not.toHaveTextContent("Not started");

    // Inline controls: Stop asks once more; Review opens the thread.
    fireEvent.click(screen.getByTestId("room-thread-stop-301"));
    expect(screen.getByTestId("room-thread-stop-301")).toHaveTextContent("Stop?");
    expect(within(island).queryByTestId("room-thread-stop-302")).not.toBeInTheDocument();

    // Escape and a click outside fold it back.
    fireEvent.keyDown(document, { key: "Escape" });
    expect(screen.getByTestId("room-island")).toHaveAttribute("data-open", "false");
    fireEvent.click(screen.getByTestId("room-island-pill"));
    fireEvent.mouseDown(document.body);
    expect(screen.getByTestId("room-island")).toHaveAttribute("data-open", "false");

    fireEvent.click(screen.getByTestId("room-island-pill"));
    fireEvent.click(screen.getByTestId("room-thread-review-302"));
    expect(roomSidebarStore.getState().open).toBe(true);
    expect(roomSidebarStore.getState().rooms[3]?.activeThreadId).toBe("task:302");
    expect(store.getState().route).toEqual({ kind: "room", roomId: 3 });
  });

  it("hugs the pill and the card, so the Focus toggle beside it takes clicks and a click there folds the card", () => {
    let focusClicks = 0;
    renderWith(
      <>
        <button type="button" data-testid="beside" onClick={() => (focusClicks += 1)}>
          Focus
        </button>
        <RoomIsland roomId={3} roomName="Design System" />
      </>,
    );
    const island = screen.getByTestId("room-island");
    // Collapsed: no full-width hit layer, only the pill takes clicks, kept clear of the top-right corner.
    expect(island.parentElement).toHaveClass("pointer-events-none");
    expect(island).toHaveClass("pointer-events-auto");
    expect(island).not.toHaveClass("w-full");
    expect(island.style.maxWidth).toBe("min(440px, calc(100% - 200px))");

    // Open: the card's width, so a click beside it is outside and folds it back.
    fireEvent.click(screen.getByTestId("room-island-pill"));
    expect(island).toHaveAttribute("data-open", "true");
    expect(island.style.maxWidth).toBe("468px");
    const beside = screen.getByTestId("beside");
    fireEvent.mouseDown(beside);
    fireEvent.click(beside);
    expect(screen.getByTestId("room-island")).toHaveAttribute("data-open", "false");
    expect(focusClicks).toBe(1);
  });

  it("hides into the room header on Hide, comes back from there, and resurfaces when something new waits on you", () => {
    const store = createWorkspaceStore({ demoMode: null });
    store.getState().selectRoom(3);
    renderWith(
      <>
        <WorkspaceHeader isMac={false} />
        <RoomIsland roomId={3} roomName="Design System" />
      </>,
      store,
    );
    expect(screen.queryByTestId("room-island-restore")).not.toBeInTheDocument();
    fireEvent.click(screen.getByTestId("room-island-pill"));
    fireEvent.click(screen.getByTestId("room-island-hide"));
    expect(screen.queryByTestId("room-island")).not.toBeInTheDocument();
    // Live work is still there, tucked into one ring in the header.
    expect(screen.getByTestId("room-island-restore")).toHaveAccessibleName("Show live work (2)");
    fireEvent.click(screen.getByTestId("room-island-restore"));
    expect(screen.getByTestId("room-island-pill")).toBeInTheDocument();
    // The finished thread was cleared with it and stays cleared.
    fireEvent.click(screen.getByTestId("room-island-pill"));
    expect(screen.queryByTestId("room-thread-304")).not.toBeInTheDocument();

    fireEvent.click(screen.getByTestId("room-island-hide"));
    expect(screen.queryByTestId("room-island")).not.toBeInTheDocument();
    // A thread that starts waiting on you brings the island back by itself.
    const base = store.getState().state!;
    act(() => {
      store.setState({
        state: { ...base, issues: (base.issues ?? []).map((i) => (i.id === 303 ? { ...i, status: "waiting" as const } : i)) },
      });
    });
    expect(screen.getByTestId("room-island-pill")).toBeInTheDocument();
  });

  it("decides when an island shows again from what was live when it was hidden", () => {
    expect(islandVisible(["r:1"], undefined)).toBe(true);
    expect(islandVisible(["r:1", "w:2"], new Set(["r:1", "w:2"]))).toBe(false);
    expect(islandVisible(["r:1", "w:3"], new Set(["r:1", "w:2"]))).toBe(true);
    expect(islandVisible([], new Set())).toBe(false);
  });

  it("shows a worker, a coding session on a task and your own session alike, each once, on the island and the pill", () => {
    const store = createWorkspaceStore({ demoMode: "sessions" });
    renderWith(
      <>
        <WorkspaceSidebar isMac={false} />
        <LiveAgentPill />
        <RoomIsland roomId={3} roomName="Design System" />
      </>,
      store,
    );
    expect(within(screen.getByTestId("workspace-sidebar")).queryByTestId("live-agent-pill")).not.toBeInTheDocument();
    fireEvent.click(screen.getByTestId("room-island-pill"));
    const island = screen.getByTestId("room-island");
    // The worker's task, the task a coding session on the workstation runs (once, as its task), your own session.
    expect(within(island).getByTestId("room-thread-301")).toHaveTextContent("3/7 · Write component tests");
    expect(within(island).getByTestId("room-thread-306")).toHaveTextContent("2/5 · Check text on raised surfaces · Workstation");
    expect(within(island).getByTestId("room-thread-r-demo02")).toHaveTextContent("Try a softer focus ring");
    expect(within(island).getByTestId("room-thread-r-demo02")).toHaveTextContent("Editing tokens.css · MacBook Pro");
    expect(within(island).queryByTestId("room-thread-r-demo03")).not.toBeInTheDocument();
    expect(within(island).getByTestId("room-thread-stop-r-demo02")).toBeInTheDocument();

    // The sidebar's pill counts the same work: 301, 306 and your session here, and E-204's run elsewhere.
    expect(screen.getByTestId("live-agent-pill")).toHaveTextContent("4 working");
    fireEvent.click(screen.getByTestId("live-agent-pill"));
    const popover = screen.getByTestId("live-work-popover");
    expect(within(popover).getByTestId("live-work-task:306")).toHaveTextContent("Design System");
    expect(within(popover).getByTestId("live-work-session:r-demo02")).toHaveTextContent("Design System");
    expect(within(popover).queryByTestId("live-work-session:r-demo03")).not.toBeInTheDocument();
    fireEvent.click(within(popover).getByTestId("live-work-session:r-demo02"));
    expect(roomSidebarStore.getState().open).toBe(true);
    expect(roomSidebarStore.getState().rooms[3]?.activeThreadId).toBe("session:r-demo02");
    expect(store.getState().route).toEqual({ kind: "room", roomId: 3 });
  });

  it("draws nothing in a room with no agent threads", () => {
    renderWith(<RoomIsland roomId={7} roomName="Launch Checklist" />);
    expect(screen.queryByTestId("room-island")).not.toBeInTheDocument();
  });

  it("launches Run on device from the room's menu", () => {
    const store = createWorkspaceStore({ demoMode: null });
    store.getState().selectRoom(3);
    renderWith(<WorkspaceHeader isMac={false} />, store);
    fireEvent.click(screen.getByTestId("room-actions-trigger"));
    fireEvent.click(screen.getByRole("menuitem", { name: /Run on device/ }));
    expect(store.getState().taskLauncher).toEqual({ mode: "run" });
  });
});

describe("Task Thread back link", () => {
  it("goes back to Tasks from a personal task, its project as the crumb, and it can be handed off", () => {
    const store = renderWith(<TaskDetailPage taskId={311} isMac={false} onOpenExternal={() => undefined} />);
    expect(screen.getByTestId("task-back-home")).toHaveTextContent("Design System");
    expect(screen.getByTestId("task-handoff")).toHaveTextContent("Hand off to Your assistant");
    expect(screen.queryByTestId("task-run-on-device")).not.toBeInTheDocument();
    fireEvent.click(screen.getByTestId("task-back-home"));
    expect(store.getState().route).toEqual({ kind: "tasks" });
  });

  it("goes back to its Room for an agent thread", () => {
    const store = renderWith(<TaskDetailPage taskId={301} isMac={false} onOpenExternal={() => undefined} />);
    expect(screen.getByTestId("task-back-home")).toHaveTextContent("Design System");
    fireEvent.click(screen.getByTestId("task-back-home"));
    expect(store.getState().route).toEqual({ kind: "room", roomId: 3 });
  });
});
