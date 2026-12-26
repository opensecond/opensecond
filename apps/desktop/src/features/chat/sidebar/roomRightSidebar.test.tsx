import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { OpenSecondApiClient } from "@/api/client.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { ChatRoomView } from "@/features/chat/ChatRoomView.tsx";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { RoomRightSidebarSplit } from "./RoomRightSidebar.tsx";
import {
  closeRoomSidebarThread,
  resetRoomSidebar,
  roomSidebarStore,
  setRoomSidebarOpen,
  SIDEBAR_LIST_DEFAULT_PX,
  SIDEBAR_MIN_CHAT_PX,
  SIDEBAR_THREAD_DEFAULT_PX,
} from "./roomSidebarStore.ts";
import { collectChannelThreads } from "./threadModel.ts";

beforeEach(() => {
  localStorage.clear();
  resetRoomSidebar();
});

afterEach(() => {
  cleanup();
  localStorage.clear();
  resetRoomSidebar();
  vi.unstubAllGlobals();
});

function renderWithProviders(ui: ReactNode, store = createWorkspaceStore({ demoMode: null })) {
  const result = render(
    <ThemeProvider initialReducedMotion={true}>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>{ui}</WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
  return { ...result, store };
}

describe("Right Sidebar Threads tab (RC1) and resizing", () => {
  it("groups threads into Waiting, Working, Idle, and collapsed Resolved, supports search/filter/create, and stays clean of internal IDs", async () => {
    const store = createWorkspaceStore({ demoMode: "rc1" });
    const onOpenExternal = vi.fn();

    renderWithProviders(
      <RoomRightSidebarSplit roomId={1} isMac={false} onOpenExternal={onOpenExternal}>
        <div>Center chat</div>
      </RoomRightSidebarSplit>,
      store,
    );

    const sidebar = screen.getByTestId("room-right-sidebar");
    expect(sidebar).toHaveAttribute("data-mode", "threads");
    expect(sidebar).toHaveAttribute("data-width-px", String(SIDEBAR_LIST_DEFAULT_PX));

    // Zero internal IDs in rendered sidebar text; clean US/Canada demo content present
    expect(sidebar.textContent).not.toMatch(/T-\d{4}/);
    expect(sidebar.textContent).toContain("Toronto");
    expect(sidebar.textContent).toContain("Northstar Build");
    expect(sidebar.textContent).toContain("USD");

    // Waiting, Working, Idle expanded by default; Resolved collapsed by default
    expect(screen.getByTestId("threads-section-toggle-waiting")).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByTestId("threads-section-toggle-working")).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByTestId("threads-section-toggle-idle")).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByTestId("threads-section-toggle-resolved")).toHaveAttribute("aria-expanded", "false");
    expect(screen.queryByTestId("sidebar-thread-row-task:395")).not.toBeInTheDocument();

    // Working thread shows progress hairline and borderless PR branch connector
    expect(screen.getAllByTestId("thread-progress-hairline").length).toBeGreaterThanOrEqual(1);
    expect(screen.getByTestId("thread-pr-branch-task:401")).toHaveTextContent("#419");

    // Expanding Resolved reveals resolved items
    fireEvent.click(screen.getByTestId("threads-section-toggle-resolved"));
    expect(screen.getByTestId("threads-section-toggle-resolved")).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByTestId("sidebar-thread-row-task:395")).toBeInTheDocument();

    // Search filters rows across groups
    fireEvent.change(screen.getByTestId("threads-search-input"), { target: { value: "payroll" } });
    expect(screen.getByTestId("sidebar-thread-row-task:403")).toBeInTheDocument();
    expect(screen.queryByTestId("sidebar-thread-row-task:401")).not.toBeInTheDocument();
    fireEvent.change(screen.getByTestId("threads-search-input"), { target: { value: "" } });

    // Filter bar toggles cleanly
    fireEvent.click(screen.getByTestId("threads-filter-toggle"));
    expect(screen.getByTestId("threads-filter-bar")).toBeInTheDocument();
    fireEvent.click(screen.getByTestId("threads-filter-waiting"));
    expect(screen.getByTestId("sidebar-thread-row-task:400")).toBeInTheDocument();
    expect(screen.queryByTestId("sidebar-thread-row-task:401")).not.toBeInTheDocument();
    fireEvent.click(screen.getByTestId("threads-filter-all"));

    // Creating a new thread drills straight into it at thread width
    fireEvent.click(screen.getByTestId("sidebar-new-thread-btn"));
    fireEvent.change(screen.getByTestId("threads-create-title"), { target: { value: "Staging DNS check" } });
    fireEvent.click(screen.getByRole("button", { name: "Create" }));
    await waitFor(() => {
      expect(screen.getByTestId("thread-detail-view")).toBeInTheDocument();
      expect(screen.getByTestId("room-right-sidebar")).toHaveAttribute("data-width-px", String(SIDEBAR_THREAD_DEFAULT_PX));
    });
  });

  it("widens from 440px to 600px on drill-in, returns on Back, resizes via keyboard, expands, and collapses", () => {
    const store = createWorkspaceStore({ demoMode: "rc1" });

    renderWithProviders(
      <RoomRightSidebarSplit roomId={1} isMac={false} onOpenExternal={vi.fn()}>
        <div>Center chat</div>
      </RoomRightSidebarSplit>,
      store,
    );

    const sidebar = screen.getByTestId("room-right-sidebar");
    expect(sidebar).toHaveAttribute("data-width-px", "440");

    // Keyboard resize widens pane on ArrowLeft
    const resizer = screen.getByTestId("room-right-sidebar-resizer");
    fireEvent.keyDown(resizer, { key: "ArrowLeft" });
    expect(Number(resizer.getAttribute("aria-valuenow"))).toBeGreaterThan(440);

    // Double-click resets list width back to 440
    fireEvent.doubleClick(resizer);
    expect(sidebar).toHaveAttribute("data-width-px", "440");

    // Drill into working thread widens to 600
    fireEvent.click(screen.getByTestId("sidebar-thread-row-task:401"));
    expect(sidebar).toHaveAttribute("data-mode", "thread");
    expect(sidebar).toHaveAttribute("data-width-px", "600");

    // Expand toggle widens to full width and hides resizer; calm header replaces pill bar and overflow menu
    fireEvent.click(screen.getByTestId("sidebar-expand-toggle"));
    expect(Number(sidebar.getAttribute("data-width-px"))).toBeGreaterThanOrEqual(1000);
    expect(screen.queryByTestId("room-right-sidebar-resizer")).not.toBeInTheDocument();
    expect(screen.queryByTestId("thread-pill-bar")).not.toBeInTheDocument();
    expect(screen.queryByTestId("thread-menu-trigger")).not.toBeInTheDocument();
    fireEvent.click(screen.getByTestId("thread-info-trigger"));
    expect(screen.getByTestId("thread-info-popover")).toBeInTheDocument();
    expect(screen.getByTestId("thread-info-row-files")).toBeInTheDocument();
    expect(screen.getByTestId("thread-info-row-instructions")).toBeInTheDocument();
    expect(screen.getByTestId("thread-info-row-settings")).toBeInTheDocument();
    fireEvent.keyDown(document, { key: "Escape" });

    // Back returns to Threads list at 440px
    fireEvent.click(screen.getByTestId("thread-back-btn"));
    expect(sidebar).toHaveAttribute("data-mode", "threads");

    // Collapse closes the sidebar store flag
    fireEvent.click(screen.getByTestId("sidebar-collapse-btn"));
    expect(roomSidebarStore.getState().open).toBe(false);
  });

  it("keeps ResizeObserver tracking the W1 container across threads list and active thread transitions", () => {
    const activeObservers = new Map<ResizeObserver, { targets: Set<Element>; cb: ResizeObserverCallback }>();
    class TrackingResizeObserver {
      private readonly entry: { targets: Set<Element>; cb: ResizeObserverCallback };
      constructor(cb: ResizeObserverCallback) {
        this.entry = { targets: new Set<Element>(), cb };
        activeObservers.set(this, this.entry);
      }
      observe(target: Element) {
        this.entry.targets.add(target);
      }
      unobserve(target: Element) {
        this.entry.targets.delete(target);
      }
      disconnect() {
        this.entry.targets.clear();
        activeObservers.delete(this);
      }
    }
    vi.stubGlobal("ResizeObserver", TrackingResizeObserver);

    let viewportWidth = 1200;
    const clientWidthSpy = vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockImplementation(function (this: HTMLElement) {
      if (this.getAttribute("role") === "separator" || this.getAttribute("data-testid") === "room-right-sidebar-resizer") {
        return 12;
      }
      return viewportWidth;
    });

    const getObservedTargets = () => [...activeObservers.values()].flatMap((o) => [...o.targets]);
    const triggerResize = () => {
      act(() => {
        for (const [observer, entry] of activeObservers) {
          if (entry.targets.size > 0) {
            entry.cb([], observer);
          }
        }
      });
    };

    try {
      const store = createWorkspaceStore({ demoMode: "rc1" });
      renderWithProviders(
        <RoomRightSidebarSplit roomId={1} isMac={true} header={<header>Room header</header>} onOpenExternal={vi.fn()}>
          <div>Center chat</div>
        </RoomRightSidebarSplit>,
        store,
      );

      let sidebar = screen.getByTestId("room-right-sidebar");
      expect(sidebar).toHaveAttribute("data-mode", "threads");
      expect(sidebar).toHaveAttribute("data-width-px", String(SIDEBAR_LIST_DEFAULT_PX));

      const initialTargets = getObservedTargets();
      expect(initialTargets.some((el) => el.getAttribute("data-layout") === "w1")).toBe(true);
      expect(initialTargets.every((el) => el.getAttribute("role") !== "separator")).toBe(true);

      // Open a thread from the W1 threads list.
      fireEvent.click(screen.getByTestId("sidebar-thread-row-task:401"));
      triggerResize();

      sidebar = screen.getByTestId("room-right-sidebar");
      const threadTargets = getObservedTargets();
      expect(threadTargets.some((el) => el.getAttribute("data-layout") === "w1")).toBe(true);
      expect(threadTargets.every((el) => el.getAttribute("role") !== "separator")).toBe(true);
      expect(sidebar).toHaveAttribute("data-mode", "thread");
      expect(sidebar).toHaveAttribute("data-width-px", String(SIDEBAR_THREAD_DEFAULT_PX));
      expect(sidebar.style.width).toBe(`${SIDEBAR_THREAD_DEFAULT_PX}px`);

      // Shrinking and growing the viewport still updates width via ResizeObserver.
      viewportWidth = 820;
      triggerResize();
      const shrunkThreadWidth = viewportWidth - SIDEBAR_MIN_CHAT_PX;
      expect(sidebar).toHaveAttribute("data-width-px", String(shrunkThreadWidth));
      expect(sidebar.style.width).toBe(`${shrunkThreadWidth}px`);

      viewportWidth = 1400;
      triggerResize();
      expect(sidebar).toHaveAttribute("data-width-px", String(SIDEBAR_THREAD_DEFAULT_PX));
      expect(sidebar.style.width).toBe(`${SIDEBAR_THREAD_DEFAULT_PX}px`);

      // Returning to the W1 threads list keeps observing the outer container and clamps on resize.
      act(() => {
        closeRoomSidebarThread(1);
      });
      viewportWidth = 760;
      triggerResize();
      sidebar = screen.getByTestId("room-right-sidebar");
      const shrunkListWidth = viewportWidth - SIDEBAR_MIN_CHAT_PX;
      expect(sidebar).toHaveAttribute("data-mode", "threads");
      expect(sidebar).toHaveAttribute("data-width-px", String(shrunkListWidth));
      expect(sidebar.style.width).toBe(`${shrunkListWidth}px`);

      viewportWidth = 1200;
      triggerResize();
      expect(sidebar).toHaveAttribute("data-width-px", String(SIDEBAR_LIST_DEFAULT_PX));
      expect(sidebar.style.width).toBe(`${SIDEBAR_LIST_DEFAULT_PX}px`);

      // Reopening a thread preserves the expected default thread width after resize notifications.
      fireEvent.click(screen.getByTestId("sidebar-thread-row-task:401"));
      triggerResize();
      sidebar = screen.getByTestId("room-right-sidebar");
      expect(sidebar).toHaveAttribute("data-mode", "thread");
      expect(sidebar).toHaveAttribute("data-width-px", String(SIDEBAR_THREAD_DEFAULT_PX));
      expect(sidebar.style.width).toBe(`${SIDEBAR_THREAD_DEFAULT_PX}px`);
    } finally {
      clientWidthSpy.mockRestore();
    }
  });
});

/** A live working thread whose nine-step plan arrives with the task page, after the first paint. */
function liveWorkingThreadStore(steerThread = vi.fn()) {
  const store = createWorkspaceStore({ demoMode: "rc2" });
  store.setState({
    connectionMode: "live",
    state: {
      ...store.getState().state!,
      issues: [
        {
          id: 401,
          key: "O-401",
          title: "Multi-account Apps & By-Space",
          owner: "assistant",
          status: "working",
          priority: 1,
          today: true,
          updated: "2026-12-20T10:19:00Z",
          threadRoom: 401,
          channelId: 1,
          plan: { done: 5, total: 9, current: { id: 5, title: "Persist multi-account routing rules", state: "doing" } },
          live: {
            state: "running",
            alarm: false,
            doing: "Writing routing integration tests",
            run: { machine: "linux-pc", place: "Linux PC", thread: "t1", worker: true },
          },
        },
      ],
    },
    getClient: () =>
      ({
        listTasks: vi.fn().mockResolvedValue([]),
        listSessions: vi.fn().mockResolvedValue([]),
        getTask: vi.fn().mockResolvedValue({
          id: 401,
          key: "O-401",
          title: "Multi-account Apps & By-Space",
          owner: "assistant",
          status: "working",
          priority: 1,
          today: true,
          updated: "2026-12-20T10:19:00Z",
          threadRoom: 401,
          fullPlan: {
            summary: { done: 4, total: 9 },
            steps: [
              { id: 1, title: "Audit existing connections table", state: "done", updated: "2026-12-20T10:00:00Z" },
              {
                id: 2,
                title: "Add per-space account schema",
                state: "done",
                link: "https://github.com/opensecond/opensecond/pull/419/files",
                updated: "2026-12-20T10:02:00Z",
              },
              {
                id: 3,
                title: "Wire space switcher fallback",
                state: "done",
                link: "https://github.com/opensecond/opensecond/pull/419",
                updated: "2026-12-20T10:04:00Z",
              },
              { id: 4, title: "Migrate existing Personal apps", state: "done", updated: "2026-12-20T10:06:00Z" },
              { id: 5, title: "Persist multi-account routing rules", state: "doing", updated: "2026-12-20T10:08:00Z" },
              { id: 6, title: "Wire API handlers", state: "todo", updated: "2026-12-20T10:08:00Z" },
              { id: 7, title: "Add isolation tests", state: "todo", updated: "2026-12-20T10:08:00Z" },
              { id: 8, title: "Update snapshots", state: "todo", updated: "2026-12-20T10:08:00Z" },
              { id: 9, title: "Verify staging", state: "todo", updated: "2026-12-20T10:08:00Z" },
            ],
          },
        }),
        history: vi.fn().mockResolvedValue({
          chat: [{ id: 1, mine: true, time: "10:14", text: "Wire routing rules and tests." }],
        }),
        steerThread,
      }) as unknown as OpenSecondApiClient,
  });
  return store;
}

describe("Open Thread views (RC2 working, RC3 waiting, RC4 discussion)", () => {
  it("renders RC2 working thread with inline plan expanded by default, collapsible milestones, and steers via /api/rooms/{id}/steer", async () => {
    const steerThread = vi.fn().mockResolvedValue({
      ok: true,
      room: 401,
      task: 401,
      message: 99,
      to: "worker",
      queued: true,
    });
    const store = liveWorkingThreadStore(steerThread);

    renderWithProviders(
      <RoomRightSidebarSplit roomId={1} isMac={false} onOpenExternal={vi.fn()}>
        <div>Center chat</div>
      </RoomRightSidebarSplit>,
      store,
    );

    fireEvent.click(screen.getByTestId("thread-info-trigger"));
    const plan = await screen.findByTestId("inline-plan-expanded");
    expect(plan).toHaveTextContent("4 of 9 steps");
    expect(plan).toHaveTextContent("1 earlier step done");
    expect(plan).toHaveTextContent("4 upcoming steps");

    // Expand folded earlier & upcoming steps
    fireEvent.click(screen.getByTestId("inline-plan-earlier-toggle"));
    expect(plan).toHaveTextContent("Audit existing connections table");
    fireEvent.click(screen.getByTestId("inline-plan-upcoming-toggle"));
    expect(plan).toHaveTextContent("Verify staging");
    fireEvent.keyDown(document, { key: "Escape" });

    // Send steer message to /api/rooms/401/steer and keep Stop visible beside Send once typing
    expect(screen.getByTestId("thread-stop-btn")).toBeInTheDocument();
    const input = screen.getByTestId("thread-composer-input");
    fireEvent.change(input, { target: { value: "Also test empty space fallback." } });
    expect(screen.getByTestId("thread-stop-btn")).toBeInTheDocument();
    fireEvent.click(screen.getByTestId("thread-composer-send"));
    await waitFor(() => {
      expect(steerThread).toHaveBeenCalledWith(401, { text: "Also test empty space fallback.", files: [] });
    });
  });

  it("keeps earlier steps open when they are clicked the moment the plan appears", async () => {
    const store = liveWorkingThreadStore();
    let clicked = false;
    // Click straight from the DOM change that adds the toggle, before React runs the new plan's effects.
    const observer = new MutationObserver(() => {
      const toggle = screen.queryByTestId("inline-plan-earlier-toggle");
      if (clicked || !toggle) return;
      clicked = true;
      toggle.click();
    });
    observer.observe(document.body, { childList: true, subtree: true });

    try {
      renderWithProviders(
        <RoomRightSidebarSplit roomId={1} isMac={false} onOpenExternal={vi.fn()}>
          <div>Center chat</div>
        </RoomRightSidebarSplit>,
        store,
      );
      fireEvent.click(screen.getByTestId("thread-info-trigger"));
      const plan = await screen.findByTestId("inline-plan-expanded");
      await waitFor(() => expect(clicked).toBe(true));
      await act(async () => {});
      expect(plan).toHaveTextContent("Audit existing connections table");
    } finally {
      observer.disconnect();
    }
  });

  it("renders calm live line with Stop in composer and shows inline plan inside header info popover", () => {
    const store = createWorkspaceStore({ demoMode: "rc2" });

    renderWithProviders(
      <RoomRightSidebarSplit roomId={1} isMac={false} onOpenExternal={vi.fn()}>
        <div>Center chat</div>
      </RoomRightSidebarSplit>,
      store,
    );

    expect(screen.getByTestId("thread-live-line")).toBeInTheDocument();
    expect(screen.getByTestId("thread-stop-btn")).toBeInTheDocument();
    expect(screen.queryByTestId("inline-plan-expanded")).not.toBeInTheDocument();

    fireEvent.click(screen.getByTestId("thread-info-trigger"));
    expect(screen.getByTestId("inline-plan-expanded")).toHaveTextContent("4 of 9 steps");
  });

  it("renders RC3 waiting thread with plan behind info popover, single Waiting on you callout, and posts summary to channel", async () => {
    const store = createWorkspaceStore({ demoMode: "rc3" });

    renderWithProviders(
      <RoomRightSidebarSplit roomId={1} isMac={false} onOpenExternal={vi.fn()}>
        <div>Center chat</div>
      </RoomRightSidebarSplit>,
      store,
    );

    // Plan lives cleanly inside header info popover
    fireEvent.click(screen.getByTestId("thread-info-trigger"));
    const plan = screen.getByTestId("inline-plan-expanded");
    expect(plan).toHaveTextContent("7 of 9 steps");
    fireEvent.keyDown(document, { key: "Escape" });

    // Waiting on you callout + post summary checkbox
    const callout = screen.getByTestId("thread-waiting-callout");
    expect(within(callout).getByText("Ready to merge PR #419 into main?")).toBeInTheDocument();
    const checkbox = screen.getByTestId("thread-post-summary-checkbox");
    expect(checkbox).toHaveAttribute("aria-checked", "true");

    const beforeLen = store.getState().roomMessages[1]?.length ?? 0;
    fireEvent.click(screen.getByTestId("thread-decision-opt-0"));
    await waitFor(() => {
      expect(screen.queryByTestId("thread-waiting-callout")).not.toBeInTheDocument();
      expect(store.getState().roomMessages[1]?.length).toBe(beforeLen + 1);
    });
  });

  it("renders RC4 discussion thread with NO plan block and wires Post to channel + Keep talking", async () => {
    const store = createWorkspaceStore({ demoMode: "rc4" });

    renderWithProviders(
      <RoomRightSidebarSplit roomId={1} isMac={false} onOpenExternal={vi.fn()}>
        <div>Center chat</div>
      </RoomRightSidebarSplit>,
      store,
    );

    // Zero plan UI in discussion threads
    expect(screen.queryByTestId("inline-plan-expanded")).not.toBeInTheDocument();
    expect(screen.queryByTestId("inline-plan-collapsed")).not.toBeInTheDocument();
    expect(screen.getByTestId("thread-detail-view")).toHaveTextContent("Northstar Build");

    // Resolution bar posts summary back to channel and saves decision to memory
    const bar = screen.getByTestId("thread-resolution-bar");
    expect(bar).toHaveTextContent("All agree: Northstar Build, $14k");
    const beforeMsgs = store.getState().roomMessages[1]?.length ?? 0;
    fireEvent.click(screen.getByTestId("thread-post-channel-btn"));
    await waitFor(() => {
      expect(screen.queryByTestId("thread-resolution-bar")).not.toBeInTheDocument();
      expect(store.getState().roomMessages[1]?.length).toBe(beforeMsgs + 1);
    });

    // Switching to Context shows the saved memory fact
    fireEvent.click(screen.getByTestId("thread-back-btn"));
    fireEvent.click(screen.getByTestId("sidebar-tab-context"));
    expect(screen.getByTestId("context-memory")).toHaveTextContent("All agree: Northstar Build, $14k");
  });
});

describe("Context tab (RC5) wired actions", () => {
  it("loads and updates Instructions, target, memory facts, notes, pins, files, agents, and links via API client", async () => {
    const setRoomCard = vi.fn().mockResolvedValue({
      room: 1,
      summary: "Keep replies monochrome and concise.",
      updatedAt: "2026-12-20T10:30:00Z",
    });
    const setRoomTarget = vi.fn().mockResolvedValue({
      room: 1,
      target: { machine: "workstation-1", cwd: "opensecond" },
      current: { label: "Workstation", machine: "workstation-1", folder: "opensecond", online: true, own: false },
      pinnable: true,
      huts: [{ machine: "workstation-1", label: "Workstation", online: true }],
    });
    const getFactForgetPreview = vi.fn().mockResolvedValue({
      fact: {
        id: "f1",
        category: "preferences",
        title: "Currency",
        text: "Default to USD",
        source: "You said it",
        updated: "2026-12-20T09:00:00Z",
      },
      pieces: [{ id: 12, source: "chat", title: "msg", text: "USD", place: "#OpenSecond" }],
    });
    const applySettings = vi.fn().mockResolvedValue({ ok: true });
    const saveNote = vi.fn().mockResolvedValue({ ok: true, note: null });
    const uploadFile = vi.fn().mockResolvedValue({ name: "brief.pdf", url: "/uploads/brief.pdf", kind: "file" });
    const setRoomRoster = vi.fn().mockResolvedValue({
      room: 1,
      name: "OpenSecond",
      space: 1,
      visibility: "private",
      kind: "ongoing",
      starred: false,
      agents: [{ agent: "main", mode: "active", lanePolicy: "per_channel", role: "member" }],
      externalConnections: [],
    });

    const store = createWorkspaceStore({ demoMode: "rc5" });
    store.setState({
      connectionMode: "live",
      setRoomTarget,
      getClient: () =>
        ({
          listTasks: vi.fn().mockResolvedValue([]),
          listSessions: vi.fn().mockResolvedValue([]),
          roomCard: vi.fn().mockResolvedValue({
            room: 1,
            card: { room: 1, summary: "Prefer Rust for services.", updatedAt: "2026-12-20T09:00:00Z" },
          }),
          setRoomCard,
          roomLinks: vi.fn().mockResolvedValue({
            room: 1,
            links: [
              {
                id: 77,
                from: 1,
                to: 3,
                peer: 3,
                peerName: "Design",
                kind: "informs",
                direction: "incoming",
                note: "Reads from #Design",
                createdAt: "2026-12-18T10:00:00Z",
                updatedAt: "2026-12-18T10:00:00Z",
              },
            ],
          }),
          getRoomTarget: vi.fn().mockResolvedValue({
            room: 1,
            target: { machine: "workstation-1", cwd: "opensecond" },
            current: { label: "Workstation", machine: "workstation-1", folder: "opensecond", online: true, own: false },
            pinnable: true,
            huts: [{ machine: "workstation-1", label: "Workstation", online: true }],
          }),
          setRoomTarget,
          roomScope: vi.fn().mockResolvedValue({
            room: 1,
            name: "OpenSecond",
            space: 1,
            visibility: "private",
            kind: "ongoing",
            starred: false,
            agents: [{ agent: "main", name: "Orchestrator", mode: "active", lanePolicy: "per_channel", role: "member" }],
            externalConnections: [],
          }),
          setRoomRoster,
          getFacts: vi.fn().mockResolvedValue({
            facts: [
              {
                id: "f1",
                category: "preferences",
                title: "Currency",
                text: "Default to USD",
                source: "You said it · today",
                updated: "2026-12-20T09:00:00Z",
              },
            ],
          }),
          getFactForgetPreview,
          applySettings,
          listNotes: vi.fn().mockResolvedValue({
            notes: [
              {
                uid: "n1",
                who: "assistant",
                day: "2026-12-20",
                at: "2026-12-20T09:00:00Z",
                text: "Staging takes 3m",
                created: "2026-12-20T09:00:00Z",
                updated: "2026-12-20T09:00:00Z",
              },
            ],
          }),
          saveNote,
          listSpaces: vi.fn().mockResolvedValue({
            spaces: [{ id: 1, name: "Personal space", kind: "personal", personal: true, createdAt: "2026-12-01T00:00:00Z" }],
          }),
          listConnections: vi.fn().mockResolvedValue({
            connections: [
              {
                id: "c1",
                kind: "app",
                connector: "github",
                label: "GitHub",
                spaces: [1],
                state: "connected",
                auth: "oauth",
                groups: [],
                actionsThisWeek: 4,
              },
            ],
          }),
          uploadFile,
          postTalk: vi.fn().mockResolvedValue({ ok: true, started: false }),
          pinMessage: vi.fn().mockResolvedValue({ ok: true, room: 1, pinned: [] }),
        }) as unknown as OpenSecondApiClient,
    });

    renderWithProviders(
      <RoomRightSidebarSplit roomId={1} isMac={false} onOpenExternal={vi.fn()}>
        <div>Center chat</div>
      </RoomRightSidebarSplit>,
      store,
    );

    // Instructions edit & save
    await waitFor(() => expect(screen.getByTestId("context-instructions")).toHaveTextContent("Prefer Rust for services."));
    fireEvent.click(screen.getByTestId("context-instructions-edit"));
    fireEvent.change(screen.getByTestId("context-instructions-input"), { target: { value: "Keep replies monochrome and concise." } });
    fireEvent.click(screen.getByTestId("context-instructions-save"));
    await waitFor(() => expect(setRoomCard).toHaveBeenCalledWith(1, { summary: "Keep replies monochrome and concise." }));

    // Pinned dropzone upload
    const file = new File(["pdf bytes"], "brief.pdf", { type: "application/pdf" });
    fireEvent.drop(screen.getByTestId("context-pin-dropzone"), { dataTransfer: { files: [file] } });
    await waitFor(() => expect(uploadFile).toHaveBeenCalled());

    // Workspace target edit
    expect(screen.getByTestId("context-workspace")).toHaveTextContent("opensecond");
    expect(screen.getByTestId("context-workspace")).toHaveTextContent("GitHub");
    fireEvent.click(screen.getByTestId("context-workspace-toggle"));
    fireEvent.change(screen.getByTestId("context-workspace-folder-input"), { target: { value: "apps/desktop" } });
    fireEvent.click(screen.getByTestId("context-workspace-save"));
    await waitFor(() => expect(setRoomTarget).toHaveBeenCalledWith(1, { target: { machine: "workstation-1", cwd: "apps/desktop" } }));

    // Memory + Remember & Forget
    fireEvent.click(screen.getByTestId("context-remember-toggle"));
    fireEvent.change(screen.getByTestId("context-remember-input"), { target: { value: "Use US/Canada examples" } });
    fireEvent.click(screen.getByTestId("context-remember-save"));
    await waitFor(() =>
      expect(applySettings).toHaveBeenCalledWith({
        factSet: {
          category: "preferences",
          title: "Use US/Canada examples",
          text: "Use US/Canada examples",
          project: "OpenSecond",
        },
      }),
    );

    fireEvent.click(screen.getByTestId("context-forget-f1"));
    await waitFor(() => {
      expect(getFactForgetPreview).toHaveBeenCalledWith("f1");
      expect(applySettings).toHaveBeenCalledWith({ factForget: { id: "f1", pieces: [12] } });
    });

    // Collapsible Agent notes
    const notesToggle = screen.getByTestId("context-agent-notes-toggle");
    expect(notesToggle).toHaveAttribute("aria-expanded", "false");
    fireEvent.click(notesToggle);
    expect(screen.getByTestId("context-agent-notes-list")).toHaveTextContent("Staging takes 3m");
    fireEvent.change(screen.getByTestId("context-add-note-input"), { target: { value: "Deploy window is 4pm ET" } });
    fireEvent.click(screen.getByRole("button", { name: "Add" }));
    await waitFor(() => expect(saveNote).toHaveBeenCalled());

    // Quiet bottom strip: Agents & Linked
    expect(screen.getByTestId("context-agents-row")).toHaveTextContent("Orchestrator");
    expect(screen.getByTestId("context-linked-row")).toHaveTextContent("Reads from #Design");
  });
});

describe("Center channel inline thread anchor", () => {
  it("opens the right sidebar straight into the anchored thread at 600px when clicked", async () => {
    const store = createWorkspaceStore({ demoMode: "rc1" });
    act(() => {
      setRoomSidebarOpen(false);
    });

    renderWithProviders(<ChatRoomView roomId={1} isMac={false} onOpenExternal={vi.fn()} />, store);

    const anchor = await screen.findByTestId("anchor-thread-401");
    expect(anchor).toHaveTextContent("Multi-account Apps");
    // The W1 chip: "Multi-account Apps · 5/9 · Open →".
    expect(anchor).toHaveTextContent("5/9");
    expect(anchor).toHaveTextContent("Open →");

    fireEvent.click(anchor);
    await waitFor(() => {
      expect(roomSidebarStore.getState().open).toBe(true);
      expect(screen.getByTestId("room-right-sidebar")).toHaveAttribute("data-mode", "thread");
      expect(screen.getByTestId("room-right-sidebar")).toHaveAttribute("data-width-px", "600");
    });
  });

  it("keeps active runs at 6/6 and active watch or unit runners in working with their live status line", () => {
    const items = collectChannelThreads({
      roomId: 14,
      rooms: [{ id: 14, name: "Runtime", unread: 0, needs: 0, busy: false, active: true }],
      sessions: [],
      issues: [
        {
          id: 501,
          key: "E-501",
          title: "Complete plan still running",
          owner: "assistant",
          status: "working",
          priority: 1,
          today: false,
          updated: "2026-12-09T12:00:00Z",
          channelId: 14,
          plan: { done: 6, total: 6 },
          live: {
            state: "running",
            alarm: false,
            doing: "Verifying final checks",
            run: { machine: "runner", thread: "r-501", worker: false },
          },
        },
        {
          id: 502,
          key: "E-502",
          title: "Waiting on CI",
          owner: "assistant",
          status: "working",
          priority: 1,
          today: false,
          updated: "2026-12-09T12:00:00Z",
          channelId: 14,
          live: {
            state: "scheduled",
            alarm: false,
            runner: "watch:12",
            doing: "Watching: CI checks · running",
            watch: { id: 12, title: "CI checks", nextAt: "2026-12-09T12:05:00Z", every: 5, note: "running" },
          },
        },
        {
          id: 503,
          key: "E-503",
          title: "Detached deploy unit",
          owner: "assistant",
          status: "working",
          priority: 1,
          today: false,
          updated: "2026-12-09T12:00:00Z",
          channelId: 14,
          live: {
            state: "running",
            alarm: false,
            runner: "unit:deploy-job",
            doing: "Unit: deploy-job",
          },
        },
      ],
      executions: [
        {
          id: "task:501",
          policy: "coding",
          state: "running",
          task: 501,
          room: 14,
          title: "Complete plan still running",
          step: "Verifying final checks",
          planDone: 6,
          planTotal: 6,
          updated: "2026-12-09T12:00:00Z",
        },
        {
          id: "task:502",
          policy: "guarded",
          state: "running",
          task: 502,
          room: 14,
          title: "Waiting on CI",
          step: "Watching: CI checks · running",
          updated: "2026-12-09T12:00:00Z",
        },
        {
          id: "task:503",
          policy: "guarded",
          state: "running",
          task: 503,
          room: 14,
          title: "Detached deploy unit",
          step: "Unit: deploy-job",
          updated: "2026-12-09T12:00:00Z",
        },
      ],
    });
    const byId = Object.fromEntries(items.map((item) => [item.id, item]));
    expect(byId["task:501"]).toMatchObject({ group: "working", subtitle: "Verifying final checks · 6/6" });
    expect(byId["task:502"]).toMatchObject({ group: "working", subtitle: "Watching: CI checks · running" });
    expect(byId["task:503"]).toMatchObject({ group: "working", subtitle: "Unit: deploy-job" });
  });

  it("trusts canonical server threadGroup, statusSummary, surface, and drawerLead without heuristic drift", () => {
    const items = collectChannelThreads({
      roomId: 14,
      rooms: [{ id: 14, name: "Runtime", unread: 0, needs: 0, busy: false, active: true }],
      sessions: [],
      issues: [
        {
          id: 601,
          key: "E-601",
          title: "Canonical override",
          owner: "assistant",
          status: "done",
          priority: 1,
          today: false,
          updated: "2026-12-09T12:00:00Z",
          channelId: 14,
          live: {
            state: "done",
            alarm: false,
            threadGroup: "working",
            surface: "team_drawer",
            drawerLead: "eng-lead",
            statusSummary: "Server status summary",
          },
        },
      ],
      taskThreads: [
        {
          room: 91,
          task: 602,
          key: "E-602",
          title: "Canonical anchor",
          status: "todo",
          replies: 3,
          threadGroup: "waiting",
          surface: "needs_you",
          statusSummary: "Approve anchor",
        },
      ],
      executions: [
        {
          id: "task:601",
          policy: "coding",
          state: "finished",
          task: 601,
          room: 14,
          title: "Canonical override",
          updated: "2026-12-09T12:00:00Z",
          threadGroup: "working",
          surface: "team_drawer",
          drawerLead: "eng-lead",
          statusSummary: "Server status summary",
        },
      ],
    });
    const byId = Object.fromEntries(items.map((item) => [item.id, item]));
    expect(byId["task:601"]).toMatchObject({
      group: "working",
      surface: "team_drawer",
      drawerLead: "eng-lead",
      subtitle: "Server status summary",
    });
    expect(byId["task:602"]).toMatchObject({
      group: "waiting",
      surface: "needs_you",
      subtitle: "Approve anchor",
    });
  });
});
