import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AgentRow, ChatMsg, Issue, OpenSecondState, RoomRow } from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { MessageBubble } from "@/features/chat/MessageBubble.tsx";
import { RoomRightSidebarSplit } from "@/features/chat/sidebar/RoomRightSidebar.tsx";
import { CollapsedSidebarRail } from "@/features/shell/CollapsedSidebarRail.tsx";
import { UnifiedSidebar } from "@/features/shell/UnifiedSidebar.tsx";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { IssueCardBlockView, IssueDuplicateBlockView, IssueListBlockView } from "./IssueBlocks.tsx";
import { IssueQuickChips } from "./IssueQuickChips.tsx";
import { TrackIssueDialog } from "./TrackIssueDialog.tsx";

beforeEach(() => {
  vi.useFakeTimers({ toFake: ["Date"], now: new Date("2026-12-25T12:00:00Z") });
});

afterEach(() => {
  cleanup();
  localStorage.clear();
  vi.useRealTimers();
});

const AGENTS: AgentRow[] = [
  { id: "main", name: "Maya", principal: "Alex", room: 1, enabled: true, pendingApprovals: 0 },
  { id: "theo", name: "Theo", principal: "Alex", room: 11, enabled: true, pendingApprovals: 0 },
  { id: "elena", name: "Elena", principal: "Alex", room: 12, enabled: true, pendingApprovals: 0 },
  { id: "sam", name: "Sam", principal: "Alex", room: 13, enabled: true, pendingApprovals: 0 },
];

const ROOMS: RoomRow[] = [
  { id: 1, name: "Maya", unread: 0, needs: 0, busy: false, active: true, space: 1, lastAt: "2026-12-24T20:00:00Z" },
  { id: 11, name: "Theo", unread: 0, needs: 0, busy: false, active: true, space: 1, kind: "direct", lastAt: "2026-12-24T19:50:00Z" },
  { id: 12, name: "Elena", unread: 0, needs: 0, busy: false, active: true, space: 1, kind: "direct", lastAt: "2026-12-24T19:40:00Z" },
  { id: 13, name: "Sam", unread: 0, needs: 0, busy: false, active: true, space: 1, kind: "direct", lastAt: "2026-12-24T19:30:00Z" },
  {
    id: 20,
    name: "product-launch",
    unread: 0,
    needs: 0,
    busy: false,
    active: true,
    space: 1,
    project: 20,
    kind: "ongoing",
    canReport: true,
    lastAt: "2026-12-24T19:55:00Z",
    agents: [{ agent: "theo", name: "Theo", mode: "active", lanePolicy: "per_channel", role: "member" }],
  },
  {
    id: 21,
    name: "issues",
    unread: 0,
    needs: 0,
    busy: false,
    active: true,
    space: 1,
    project: 21,
    kind: "ongoing",
    lastAt: "2026-12-24T19:52:00Z",
  },
];

const ISSUES: Issue[] = [
  {
    id: 19,
    key: "T-19",
    title: "Push tokens expire overnight on iOS",
    body: "Fixed, and the tests are green. Send it to TestFlight?",
    status: "waiting",
    owner: "assistant",
    assigneeAgentId: "theo",
    channelId: 20,
    spaceId: 1,
    threadRoom: 1419,
    priority: 1,
    today: false,
    updated: "2026-12-24T19:50:00Z",
    decision: { question: "Send the push fix to TestFlight?", options: ["Send it", "Not yet"], recommend: 0 },
  },
  {
    id: 22,
    key: "T-22",
    title: "Which search vendor?",
    body: "Typesense is $90 a month, Algolia is $240.",
    status: "waiting",
    owner: "assistant",
    assigneeAgentId: "main",
    channelId: 1,
    spaceId: 1,
    threadRoom: 1422,
    priority: 1,
    today: false,
    updated: "2026-12-24T19:59:00Z",
    decision: { question: "Which search vendor?", options: ["Typesense", "Algolia"], recommend: 0 },
  },
  {
    id: 21,
    key: "T-21",
    title: "Faster start on Android",
    body: "Down to 1.4 seconds.",
    status: "working",
    owner: "assistant",
    assigneeAgentId: "theo",
    spaceId: 1,
    priority: 0,
    today: false,
    updated: "2026-12-24T19:20:00Z",
    live: {
      state: "running",
      alarm: false,
      doing: "Profiling startup",
      run: { machine: "pc", thread: "r-21", worker: true },
    },
  },
  {
    id: 25,
    key: "T-25",
    title: "Stale task with no live run",
    status: "working",
    owner: "assistant",
    assigneeAgentId: "sam",
    spaceId: 1,
    priority: 0,
    today: false,
    updated: "2026-12-20T18:00:00Z",
    live: {
      state: "stalled",
      alarm: false,
    },
  },
  {
    id: 24,
    key: "T-24",
    title: "Empty screens for new Spaces",
    status: "todo",
    owner: "assistant",
    assigneeAgentId: "elena",
    spaceId: 1,
    priority: 0,
    today: false,
    updated: "2026-12-24T18:00:00Z",
  },
  {
    id: 9,
    key: "T-9",
    title: "Crash on sign-in",
    status: "done",
    owner: "assistant",
    assigneeAgentId: "theo",
    spaceId: 1,
    priority: 0,
    today: false,
    updated: "2026-12-23T18:00:00Z",
  },
];

function makeStore(patch: Partial<OpenSecondState> = {}) {
  const store = createWorkspaceStore({ demoMode: "preview" });
  store.setState((s) => ({
    activeRoom: 1,
    state: {
      ...s.state!,
      emberName: { name: "Maya", custom: true, at: null },
      agents: AGENTS,
      rooms: ROOMS,
      issues: ISSUES,
      approvals: [],
      ...patch,
    },
  }));
  return store;
}

function renderWithApp(node: React.ReactNode, store = makeStore()) {
  const res = render(
    <ThemeProvider>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>{node}</WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
  return { store, ...res };
}

describe("Desktop Rings on faces & sidebar", () => {
  it("renders rings on teammates inside UnifiedSidebar with zero nested buttons, round teammates, square channels and # issues", async () => {
    const { store } = renderWithApp(<UnifiedSidebar isMac={false} />);

    // Rings live inside the normal sidebar rows — zero separate ring bar above the list.
    const theoRing = screen.getByTestId("sidebar-row-ring-11");
    const theoRow = screen.getByTestId("sidebar-row-11");
    expect(theoRow).toContainElement(theoRing);
    expect(theoRing).toHaveAttribute("aria-label", "Theo's issues: 1 needs you, 1 working");
    expect(theoRing).toHaveAttribute("aria-haspopup", "dialog");

    // Zero nested interactive buttons inside any sidebar row.
    for (const row of screen.getAllByTestId(/^sidebar-row-\d+$/)) {
      expect(row.getAttribute("role")).toBeNull();
      const buttons = row.querySelectorAll("button");
      for (const b of buttons) {
        expect(b.parentElement?.closest("button")).toBeNull();
      }
    }

    // # issues tile is square and displays live counts.
    expect(screen.getByTestId("sidebar-issues-tile")).toBeInTheDocument();
    expect(screen.getByTestId("sidebar-row-21")).toHaveTextContent("2 need you, 5 open");

    // Sam has only a stale status=working task with no active run: NO green working arc.
    const samRing = screen.getByTestId("sidebar-row-ring-13");
    expect(samRing).toHaveAttribute("aria-label", "Sam's issues: 1 paused");
    expect(samRing.querySelector(".eh-ring-arc-moving")).toBeNull();
    expect(samRing.querySelector(".eh-ring-arc-paused")).not.toBeNull();

    // Clicking the rest of Theo's row opens Theo's chat without opening the popover.
    fireEvent.click(screen.getByTestId("sidebar-row-chat-11"));
    expect(store.getState().activeRoom).toBe(11);
    expect(screen.queryByTestId("teammate-issues-popover")).not.toBeInTheDocument();

    // Clicking an empty teammate ring opens their chat directly (use an empty state override).
    cleanup();
    const emptyStore = makeStore({ issues: ISSUES.filter((i) => i.id !== 25) });
    renderWithApp(<UnifiedSidebar isMac={false} />, emptyStore);
    fireEvent.click(screen.getByTestId("sidebar-row-ring-13"));
    expect(emptyStore.getState().activeRoom).toBe(13);
    expect(screen.queryByTestId("teammate-issues-popover")).not.toBeInTheDocument();
    cleanup();
    renderWithApp(<UnifiedSidebar isMac={false} />);
    const theoRingAgain = screen.getByTestId("sidebar-row-ring-11");

    // Clicking Theo's ring opens the popover and supports keyboard Arrow/Escape restoration.
    fireEvent.click(theoRingAgain);
    const pop = await screen.findByTestId("teammate-issues-popover");
    expect(pop).toHaveAttribute("aria-label", "Theo's issues");
    expect(within(pop).getByText("Push tokens expire overnight on iOS")).toBeInTheDocument();
    expect(within(pop).getByRole("button", { name: "Send it" })).toBeInTheDocument();

    fireEvent.keyDown(pop, { key: "Escape" });
    await waitFor(() => expect(screen.queryByTestId("teammate-issues-popover")).not.toBeInTheDocument());
    expect(theoRingAgain).toHaveFocus();
  });

  it("answers an issue inside the popover, shows confirmation, and navigates Next without looping", async () => {
    vi.useFakeTimers({ toFake: ["Date"] });
    vi.setSystemTime(new Date("2026-12-24T20:00:00Z"));
    renderWithApp(<UnifiedSidebar isMac={false} />);

    fireEvent.click(screen.getByTestId("sidebar-row-ring-11"));
    const pop = await screen.findByTestId("teammate-issues-popover");

    // Advance past the 250ms accidental-click guard.
    act(() => {
      vi.setSystemTime(new Date("2026-12-24T20:00:01Z"));
    });
    fireEvent.click(within(pop).getByTestId("ring-issue-opt-19-0"));
    await waitFor(() => expect(screen.getByTestId("teammate-issues-confirmation")).toHaveTextContent("Got it — Send it."));

    // Next advances to Maya (who still has T-22 waiting).
    fireEvent.click(screen.getByTestId("teammate-issues-next"));
    await waitFor(() => expect(screen.getByTestId("teammate-issues-popover")).toHaveAttribute("aria-label", "Maya's issues"));
  });

  it("supports keyboard ArrowUp/ArrowDown and ArrowLeft/ArrowRight across sidebar rows and rings", () => {
    renderWithApp(<UnifiedSidebar isMac={false} />);
    const mayaRing = screen.getByTestId("sidebar-row-ring-1");
    const theoRing = screen.getByTestId("sidebar-row-ring-11");
    const theoChat = screen.getByTestId("sidebar-row-chat-11");

    mayaRing.focus();
    fireEvent.keyDown(mayaRing, { key: "ArrowDown" });
    expect(theoRing).toHaveFocus();

    fireEvent.keyDown(theoRing, { key: "ArrowRight" });
    expect(theoChat).toHaveFocus();

    fireEvent.keyDown(theoChat, { key: "ArrowLeft" });
    expect(theoRing).toHaveFocus();
  });

  it("shows round teammate rings in collapsed rail Peek and opens the issues popover", async () => {
    renderWithApp(<CollapsedSidebarRail isMac={false} />);
    fireEvent.click(screen.getByTestId("rail-peek-trigger"));
    const peek = await screen.findByTestId("rail-peek");
    const ringBtn = within(peek).getByTestId("peek-row-ring-1");
    expect(ringBtn).toHaveAttribute("aria-label", "Maya's issues: 1 needs you");
    fireEvent.click(ringBtn);
    expect(await screen.findByTestId("teammate-issues-popover")).toHaveAttribute("aria-label", "Maya's issues");
  });
});

describe("Desktop # issues channel, message menu & Threads All issues", () => {
  it("renders quick chips, live-hydrated issue cards/list, and inline duplicate resolution", () => {
    const onSelect = vi.fn();
    renderWithApp(
      <>
        <IssueQuickChips agents={AGENTS} onSelect={onSelect} />
        <IssueCardBlockView
          roomId={21}
          block={{
            taskId: 19,
            key: "T-19",
            title: "Push tokens expire overnight on iOS",
            status: "waiting",
            assigneeAgentId: "theo",
            agentName: "Theo",
            decision: { question: "Send to TestFlight?", options: ["Send it", "Not yet"], recommend: 0 },
          }}
        />
        <IssueListBlockView
          roomId={21}
          block={{
            items: [
              { taskId: 19, key: "T-19", title: "Push tokens expire overnight on iOS", status: "waiting", agentName: "Theo" },
              { taskId: 24, key: "T-24", title: "Empty screens for new Spaces", status: "todo", agentName: "Elena" },
            ],
          }}
        />
        <IssueDuplicateBlockView
          messageId={99}
          roomId={21}
          block={{
            candidateText: "Push tokens stopped again",
            existingTaskId: 19,
            existingKey: "T-19",
            existingTitle: "Push tokens expire overnight on iOS",
            existingStatus: "waiting",
            existingAgentName: "Theo",
          }}
        />
      </>,
    );

    fireEvent.click(screen.getByTestId("issues-quick-chip-0"));
    expect(onSelect).toHaveBeenCalledWith("What is open?");
    expect(screen.getByTestId("issue-card-19")).toHaveTextContent("Send it");
    expect(screen.getByTestId("issue-list-block")).toHaveTextContent("Empty screens for new Spaces");
    fireEvent.click(screen.getByTestId("issue-dup-same-99"));
    expect(screen.getByTestId("issue-duplicate-99")).toHaveTextContent("Added to T-19.");
  });

  it("exposes BOTH Track as issue and Report to Ops in the message context menu and supports Shift+F10", async () => {
    const onTrackAsIssue = vi.fn();
    const onReportToOps = vi.fn();
    const msg: ChatMsg = {
      id: 77,
      mine: true,
      text: "The launch screen icon looks blurry on Android",
      time: "9:31 PM",
      at: "2026-12-24T21:31:00Z",
    };

    renderWithApp(
      <MessageBubble
        message={msg}
        authorLabel="Alex"
        isPinned={false}
        isHighlighted={false}
        roomId={20}
        onReply={vi.fn()}
        onJumpToMessage={vi.fn()}
        onPinToggle={vi.fn().mockResolvedValue(undefined)}
        onOpenReport={vi.fn()}
        onOpenTrace={vi.fn()}
        onBranchAsTask={vi.fn()}
        onNavigate={vi.fn()}
        onOpenExternal={vi.fn()}
        canReport
        onReportToOps={onReportToOps}
        onTrackAsIssue={onTrackAsIssue}
      />,
    );

    const bubble = screen.getByTestId("chat-message-77");
    fireEvent.keyDown(bubble, { key: "F10", shiftKey: true });

    const trackItem = await screen.findByRole("menuitem", { name: /Track as issue/ });
    const opsItem = screen.getByRole("menuitem", { name: /Report to Ops/ });
    expect(trackItem).toBeInTheDocument();
    expect(within(trackItem).getByText("Something for your team to do")).toBeInTheDocument();
    expect(opsItem).toBeInTheDocument();
    expect(within(opsItem).getByText("Something in OpenSecond broke")).toBeInTheDocument();
    fireEvent.click(trackItem);
    expect(onTrackAsIssue).toHaveBeenCalledWith(msg);

    // More menu button exposes BOTH Track as issue and Report to Ops side by side.
    fireEvent.click(screen.getByTestId("message-more-btn-77"));
    expect(await screen.findByRole("menuitem", { name: /Track as issue/ })).toBeInTheDocument();
    expect(screen.getByRole("menuitem", { name: /Report to Ops/ })).toBeInTheDocument();
    fireEvent.keyDown(screen.getByRole("menu"), { key: "Escape" });

    // Already-linked message shows "Open T-19".
    cleanup();
    const linked: ChatMsg = {
      ...msg,
      id: 78,
      threads: [{ room: 1419, task: 19, key: "T-19", title: "Push", status: "waiting", replies: 0 }],
    };
    renderWithApp(
      <MessageBubble
        message={linked}
        authorLabel="Alex"
        isPinned={false}
        isHighlighted={false}
        roomId={20}
        onReply={vi.fn()}
        onJumpToMessage={vi.fn()}
        onPinToggle={vi.fn().mockResolvedValue(undefined)}
        onOpenReport={vi.fn()}
        onOpenTrace={vi.fn()}
        onNavigate={vi.fn()}
        onOpenExternal={vi.fn()}
        onTrackAsIssue={onTrackAsIssue}
      />,
    );
    fireEvent.contextMenu(screen.getByTestId("chat-message-78"));
    expect(await screen.findByRole("menuitem", { name: /Open T-19/ })).toBeInTheDocument();
  });

  it("renders TrackIssueDialog duplicate choices", () => {
    const onSameThing = vi.fn();
    const onIsNew = vi.fn();
    const msg: ChatMsg = { id: 80, mine: true, text: "Push stopped", time: "9:26 PM", at: "2026-12-24T21:26:00Z" };
    renderWithApp(
      <TrackIssueDialog
        message={msg}
        duplicate={{ id: 19, key: "T-19", title: "Push tokens expire overnight on iOS", status: "waiting", agentName: "Theo" }}
        onSameThing={onSameThing}
        onIsNew={onIsNew}
        onClose={vi.fn()}
      />,
    );
    expect(screen.getByTestId("track-issue-duplicate-dialog")).toHaveTextContent("Same as this one?");
    fireEvent.click(screen.getByTestId("track-dup-same"));
    expect(onSameThing).toHaveBeenCalledTimes(1);
    fireEvent.click(screen.getByTestId("track-dup-new"));
    expect(onIsNew).toHaveBeenCalledTimes(1);
  });

  it("defaults # issues Threads pane to All issues with Working vs Paused truth, Up next, and Search issues", () => {
    const store = makeStore();
    renderWithApp(
      <RoomRightSidebarSplit roomId={21} isMac={false} onOpenExternal={vi.fn()}>
        <div>Issues chat</div>
      </RoomRightSidebarSplit>,
      store,
    );

    const list = screen.getByTestId("threads-list-view");
    expect(list).toHaveAttribute("data-issues-mode", "true");
    expect(screen.getByPlaceholderText("Search issues")).toBeInTheDocument();
    expect(screen.getByTestId("threads-section-toggle-idle")).toHaveTextContent("Up next");
    expect(screen.getByTestId("threads-section-toggle-resolved")).toHaveAttribute("aria-expanded", "false");
    const workingSection = screen.getByTestId("threads-section-working");
    expect(workingSection).toHaveTextContent("T-21");
    expect(workingSection).not.toHaveTextContent("T-25");
    expect(within(workingSection).getByTestId("thread-status-pill")).toHaveTextContent("Running");

    const pausedSection = screen.getByTestId("threads-section-paused");
    expect(pausedSection).toHaveTextContent("T-25");
    expect(pausedSection).toHaveTextContent("Paused · no active run");
    expect(within(pausedSection).getByTestId("thread-glyph-paused")).toBeInTheDocument();
    expect(within(pausedSection).queryByTestId("thread-status-pill")).not.toBeInTheDocument();
    expect(list).toHaveTextContent("T-19");
    expect(list).toHaveTextContent("T-24");
  });

  it("renders paused vs working status honestly on issue cards and list blocks when live state is absent", () => {
    renderWithApp(
      <IssueListBlockView
        roomId={21}
        block={{
          items: [
            { taskId: 51, key: "T-51", title: "Active run item", status: "working", isRunning: true, agentName: "Theo" },
            { taskId: 52, key: "T-52", title: "Stale item", status: "working", isRunning: false, agentName: "Sam" },
          ],
        }}
      />,
    );
    expect(screen.getByTestId("issue-list-item-51")).toHaveTextContent("working");
    expect(screen.getByTestId("issue-list-item-52")).toHaveTextContent("paused");
  });

  it("clamps expanded issue titles to 2 lines and body text to 3 lines without printing raw briefs", async () => {
    const store = makeStore({
      issues: [
        {
          id: 50,
          key: "T-50",
          title: "Shared calendar for both offices (two teams, one calendar, each in their own time zone)",
          body: "Internal worker brief.\n- Do not print **raw markdown** bullets.",
          status: "todo",
          owner: "assistant",
          assigneeAgentId: "elena",
          spaceId: 1,
          priority: 0,
          today: false,
          updated: "2026-12-24T18:00:00Z",
          live: {
            state: "idle",
            statusSummary: "Waiting for **Theo's** list of meetings.",
          },
        },
      ],
    });
    renderWithApp(<UnifiedSidebar isMac={false} />, store);
    fireEvent.click(screen.getByTestId("sidebar-row-ring-12"));
    const pop = await screen.findByTestId("teammate-issues-popover");
    const toggle = within(pop).getByTestId("ring-issue-toggle-50");
    expect(toggle).toHaveTextContent("Shared calendar for both offices");
    expect(toggle.querySelector(".line-clamp-2")).toBeTruthy();
    expect(within(pop).queryByText(/Internal worker brief/)).not.toBeInTheDocument();
    const body = within(pop).getByText("Waiting for Theo's list of meetings.");
    expect(body).toHaveClass("line-clamp-3");
  });
});
