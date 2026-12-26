import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { OpenSecondApiClient } from "@/api/client.ts";
import type { ChatMsg, SessionLiveEvent } from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { tokensToCssVars } from "@/design-system/theme/cssTokens.ts";
import { ApprovalDetailPage } from "@/features/approvals/ApprovalDetailPage.tsx";
import { ApprovalsPage } from "@/features/approvals/ApprovalsPage.tsx";
import { MessageBubble } from "@/features/chat/MessageBubble.tsx";
import { NeedsYouPage } from "@/features/needsYou/NeedsYouPage.tsx";
import { TaskSplitPane } from "@/features/workStrip/TaskSplitPane.tsx";
import { resetWorkStrip } from "@/features/workStrip/workStripStore.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { resetRoomSidebar, roomSidebarStore } from "./roomSidebarStore.ts";
import { RoomRightSidebarSplit } from "./RoomRightSidebar.tsx";
import { ThreadPane } from "./ThreadPane.tsx";
import type { ChannelThreadItem } from "./threadModel.ts";

const sseMock = vi.hoisted(() => ({
  onEvent: null as ((evt: SessionLiveEvent) => void) | null,
}));

vi.mock("@/features/sessions/sessionStream.ts", async () => {
  const actual = await vi.importActual<typeof import("@/features/sessions/sessionStream.ts")>("@/features/sessions/sessionStream.ts");
  return {
    ...actual,
    followSessionLive: vi.fn((opts: { onConnection?: (ok: boolean) => void; onEvent: (evt: SessionLiveEvent) => void }) => {
      opts.onConnection?.(true);
      sseMock.onEvent = opts.onEvent;
      return Promise.resolve();
    }),
  };
});

beforeEach(() => {
  localStorage.clear();
  resetRoomSidebar();
  resetWorkStrip();
  sseMock.onEvent = null;
});

afterEach(() => {
  cleanup();
  localStorage.clear();
  resetRoomSidebar();
  resetWorkStrip();
});

function renderWithStore(ui: ReactNode, store = createWorkspaceStore({ demoMode: null })) {
  render(
    <ThemeProvider initialReducedMotion={true}>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>{ui}</WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
  return store;
}

describe("ThreadPane pills, lazy panels, and live SSE streaming", () => {
  it("opens lazy Outputs and Details panels, shows Live Screen pill for active Cloud VM, and renders inline SSE delta and question", async () => {
    const store = createWorkspaceStore({ demoMode: null });
    const steerThread = vi.fn().mockResolvedValue({ ok: true });
    const getTask = vi.fn().mockResolvedValue({
      id: 42,
      key: "E-42",
      title: "Build header polish",
      body: "Ship clean header spacing.",
      status: "working",
      owner: "assistant",
      priority: 1,
      today: true,
      updated: "2026-12-22T10:00:00Z",
      threadRoom: 140,
      artifacts: [{ id: 7, kind: "file", name: "notes.md", url: "/api/artifacts/7", at: "2026-12-22T10:00:00Z" }],
      links: [{ kind: "pr", ref: "https://github.com/opensecond/opensecond/pull/55", title: "PR #55" }],
      fullPlan: {
        summary: { done: 1, total: 2 },
        steps: [
          { id: 1, title: "Draft layout", state: "done", updated: "2026-12-22T09:00:00Z" },
          { id: 2, title: "Verify checks", state: "doing", updated: "2026-12-22T09:30:00Z" },
        ],
      },
    });
    const history = vi.fn().mockResolvedValue({
      chat: [
        { id: 1, mine: true, text: "Start header polish", time: "10:00" },
        { id: 2, mine: false, text: "Working on it", time: "10:01" },
      ],
    });
    const sessionTranscript = vi.fn().mockResolvedValue({
      session: { id: "r-42", title: "Header polish", status: "running", running: true },
      events: [{ seq: 1, turn: "r-42:1", at: "2026-12-22T10:01:00Z", kind: "tool", name: "bash", summary: "Ran unit tests" }],
    });

    store.setState({
      connectionMode: "live",
      activeUrl: "http://127.0.0.1:18990",
      state: {
        ...store.getState().state!,
        cloudVms: {
          total: 1,
          running: 1,
          displayAsleep: 0,
          hibernated: 0,
          waking: 0,
          zeroOpenPorts: true,
          vms: [
            { id: "vm-1", hostname: "dev-vm", state: "running", hasDisplay: true, activeViewers: 0, zeroOpenPorts: true, updatedAt: "" },
          ],
        },
      },
      getClient: () =>
        ({
          getTask,
          history,
          sessionTranscript,
          steerThread,
          postTalk: vi.fn().mockResolvedValue({ ok: true }),
          messageTask: vi.fn().mockResolvedValue({ ok: true }),
          sendToSession: vi.fn().mockResolvedValue({ ok: true }),
          listCloudVms: vi.fn().mockResolvedValue({ vms: [] }),
        }) as unknown as OpenSecondApiClient,
    });

    const thread: ChannelThreadItem = {
      id: "task:42",
      kind: "task",
      group: "working",
      title: "Build header polish",
      subtitle: "Running",
      taskId: 42,
      roomId: 140,
      sessionId: "r-42",
      parentRoomId: 3,
      timeLabel: "now",
      repliesCount: 2,
      workerName: "Coder",
      planSteps: [],
    };

    renderWithStore(
      <ThreadPane
        roomId={3}
        parentRoomName="Design"
        thread={thread}
        expanded={false}
        onToggleExpand={vi.fn()}
        onBack={vi.fn()}
        onCloseSidebar={vi.fn()}
        onOpenExternal={vi.fn()}
      />,
      store,
    );

    expect(screen.getByTestId("thread-info-trigger")).toHaveTextContent("Coder");
    expect(screen.getByTestId("thread-info-trigger")).toHaveTextContent("Build header polish");
    expect(screen.queryByTestId("thread-pill-bar")).not.toBeInTheDocument();
    expect(screen.getByTestId("thread-live-line")).toBeInTheDocument();
    expect(screen.getByTestId("thread-stop-btn")).toBeInTheDocument();

    // Tapping header opens unified info popover containing Files, Full instructions, and Model, computer, alerts.
    fireEvent.click(screen.getByTestId("thread-info-trigger"));
    const infoPopover = await screen.findByTestId("thread-info-popover");
    expect(infoPopover).toBeInTheDocument();
    expect(infoPopover.className).toContain("bg-[var(--eh-surface-popover)]");
    expect(infoPopover.className).not.toMatch(/\bbg-\[var\(--eh-surface\)\]/);
    const bgTokenMatch = infoPopover.className.match(/bg-\[var\((--eh-[a-z0-9-]+)\)\]/);
    const bgToken = bgTokenMatch?.[1] as `--eh-${string}` | undefined;
    expect(bgToken).toBe("--eh-surface-popover");
    const lightPopoverBg = tokensToCssVars("light")[bgToken!];
    const darkPopoverBg = tokensToCssVars("dark")[bgToken!];
    expect(lightPopoverBg).toBeTruthy();
    expect(lightPopoverBg).not.toBe("transparent");
    expect(darkPopoverBg).toBeTruthy();
    expect(darkPopoverBg).not.toBe("transparent");
    expect(document.documentElement.style.getPropertyValue(bgToken!).trim()).toBeTruthy();
    await waitFor(() => expect(screen.getByTestId("thread-info-row-files")).toHaveTextContent("2"));

    fireEvent.click(screen.getByTestId("thread-info-row-files"));
    expect(await screen.findByTestId("thread-outputs-panel")).toHaveTextContent("PR #55");

    fireEvent.click(screen.getByTestId("thread-info-back"));
    fireEvent.click(screen.getByTestId("thread-info-row-instructions"));
    expect(screen.getByTestId("thread-info-popover")).toHaveTextContent("Ship clean header spacing.");

    fireEvent.click(screen.getByTestId("thread-info-back"));
    fireEvent.click(screen.getByTestId("thread-info-row-settings"));
    expect(await screen.findByTestId("thread-details-panel")).toHaveTextContent("Run on device");
    expect(screen.getByTestId("thread-info-popover")).toHaveTextContent("Live screen");
    fireEvent.keyDown(document, { key: "Escape" });

    // Live SSE runner question appears inline inside ThreadPane and answering steers the thread.
    await waitFor(() => expect(sseMock.onEvent).not.toBeNull());
    act(() => {
      sseMock.onEvent?.({ type: "delta", turn: "r-42:1", text: "Streaming token output" });
      sseMock.onEvent?.({
        type: "step",
        step: {
          seq: 2,
          turn: "r-42:1",
          at: "2026-12-22T10:02:00Z",
          kind: "question",
          questions: [{ question: "Keep compact padding?", options: [{ label: "Keep" }, { label: "Revert" }] }],
        },
      });
    });

    expect(screen.getByTestId("thread-waiting-callout")).toHaveTextContent("Keep compact padding?");
    fireEvent.click(screen.getByTestId("thread-decision-opt-0"));
    await waitFor(() => expect(steerThread).toHaveBeenCalledWith(140, { text: "Keep", files: [] }));
  });

  it("opens w1 thread beside main chat with expand-wide, chronological stream, origin anchor, legacy brief filter, queued Send now, and refresh on send", async () => {
    const store = createWorkspaceStore({ demoMode: "rc2" });
    const sendNowThread = vi.fn().mockResolvedValue({ ok: true, interrupted: true, delivered: true });
    const sendThreadMessage = vi.fn().mockResolvedValue({
      ok: true,
      threadId: 140,
      messageId: 205,
      delivery: "runner_session",
      queued: true,
      started: false,
      status: "active",
      activity: "running_tools",
    });
    const getThread = vi.fn().mockResolvedValue({
      id: 140,
      handle: "thread-140",
      title: "Pick a search vendor",
      spaceId: 1,
      channelId: 3,
      status: "active",
      activity: "running_tools",
      threadGroup: "working",
      threadState: "running",
      surface: "home_direct",
      statusLabel: "Working",
      statusSummary: "",
      createdAt: "2026-12-26T10:00:00Z",
      updatedAt: "2026-12-26T10:05:00Z",
      anchorMessage: {
        id: 88,
        room: 3,
        roomName: "Product",
        mine: true,
        text: "Search is broken on winter boots.",
        at: "2026-12-26T10:00:00Z",
        files: [],
      },
      messages: [
        {
          id: 1,
          mine: false,
          text: "# T-12: Pick a search vendor\n\nUpdate this task's state and plan only through the MCP task/plan tools.",
          time: "10:00",
          at: "2026-12-26T10:00:05Z",
        },
        { id: 2, mine: false, text: "Checking vendor pricing first.", time: "10:01", at: "2026-12-26T10:01:00Z" },
        { id: 3, mine: true, text: "Keep it under $250.", time: "10:02", at: "2026-12-26T10:02:00Z", queued: true },
        { id: 4, mine: false, text: "Will keep budget in mind.", time: "10:03", at: "2026-12-26T10:03:00Z" },
      ],
      earlier: false,
    });
    let onStreamEvent: ((evt: { kind: string; payload: unknown }) => void) | null = null;
    const followRoomLive = vi.fn((opts: { onStreamEvent?: (evt: { kind: string; payload: unknown }) => void }) => {
      onStreamEvent = opts.onStreamEvent ?? null;
      return Promise.resolve();
    });
    store.setState({
      connectionMode: "live",
      getClient: () =>
        ({
          getThread,
          sendThreadMessage,
          sendNowThread,
          listThreadDelegations: vi.fn().mockResolvedValue({ threadId: 140, groups: [] }),
          followRoomLive,
          resolveUrl: (path: string) => path,
        }) as unknown as OpenSecondApiClient,
    });
    roomSidebarStore.setState({
      open: true,
      expanded: false,
      rooms: { 1: { tab: "threads", activeThreadId: "room:140", searchQuery: "", filterMode: "all", inspectAgentId: null } },
    });

    renderWithStore(
      <RoomRightSidebarSplit roomId={1} header={<div>Room Header</div>} isMac={false} onOpenExternal={vi.fn()}>
        <div data-testid="main-chat-column">Main chat</div>
      </RoomRightSidebarSplit>,
      store,
    );

    // Side-by-side: main chat and thread pane coexist in w1 with resizer.
    expect(screen.getByTestId("main-chat-column")).toBeVisible();
    expect(screen.getByTestId("room-right-sidebar")).toHaveAttribute("data-mode", "thread");
    expect(screen.getByTestId("room-right-sidebar-resizer")).toBeInTheDocument();

    await waitFor(() => expect(screen.getByTestId("thread-origin-link")).toHaveTextContent("Product"));
    expect(screen.getByTestId("thread-origin-message")).toHaveTextContent("Search is broken on winter boots.");
    expect(screen.queryByText(/MCP task\/plan tools/)).not.toBeInTheDocument();

    // Chronological order preserved: reply 2 appears before user msg 3 which appears before reply 4.
    const stream = screen.getByTestId("thread-detail-view").textContent ?? "";
    expect(stream.indexOf("Checking vendor pricing first.")).toBeLessThan(stream.indexOf("Keep it under $250."));
    expect(stream.indexOf("Keep it under $250.")).toBeLessThan(stream.indexOf("Will keep budget in mind."));

    // Inline queued row wires Send now to sendNowThread, and clears when SSE chat_message reports queued: false.
    fireEvent.click(screen.getByTestId("thread-queued-send-now"));
    await waitFor(() => expect(sendNowThread).toHaveBeenCalledWith("140", { messageId: 3 }));
    expect(screen.getByTestId("thread-queued-row")).toBeInTheDocument();
    await waitFor(() => expect(onStreamEvent).not.toBeNull());
    act(() => {
      onStreamEvent?.({
        kind: "chat_message",
        payload: {
          message: { id: 3, mine: true, text: "Keep it under $250.", time: "10:02", at: "2026-12-26T10:02:00Z", queued: false },
        },
      });
    });
    await waitFor(() => expect(screen.queryByTestId("thread-queued-row")).not.toBeInTheDocument());

    // Typing a message refreshes thread detail so open decisions close.
    const callsBeforeSend = getThread.mock.calls.length;
    fireEvent.change(screen.getByTestId("thread-composer-input"), { target: { value: "Use Typesense" } });
    fireEvent.click(screen.getByTestId("thread-composer-send"));
    await waitFor(() => expect(sendThreadMessage).toHaveBeenCalledWith("140", { text: "Use Typesense", files: [] }));
    await waitFor(() => expect(getThread.mock.calls.length).toBeGreaterThan(callsBeforeSend));

    // Expand wide hides resizer and main chat column.
    fireEvent.click(screen.getByTestId("sidebar-expand-toggle"));
    expect(screen.queryByTestId("room-right-sidebar-resizer")).not.toBeInTheDocument();
  });
});

describe("Unified ThreadPane rerouting across Desktop surfaces", () => {
  it("routes MessageBubble inline task links and MessageRef chips into ThreadPane", () => {
    const store = createWorkspaceStore({ demoMode: null });
    const onNavigate = vi.fn();
    const message: ChatMsg = {
      id: 90,
      mine: false,
      text: `Checked ${"OT"}-301 and posted updates.`,
      time: "10:00",
      at: "2026-12-03T10:00:00Z",
      refs: [{ kind: "task", label: "E-301", task: 301, title: "Checklist redesign" }],
    };

    renderWithStore(
      <MessageBubble
        message={message}
        roomId={3}
        authorLabel="OpenSecond"
        isPinned={false}
        isHighlighted={false}
        onReply={vi.fn()}
        onJumpToMessage={vi.fn()}
        onPinToggle={vi.fn().mockResolvedValue(undefined)}
        onOpenReport={vi.fn()}
        onOpenTrace={vi.fn()}
        onNavigate={onNavigate}
        onOpenExternal={vi.fn()}
      />,
      store,
    );

    fireEvent.click(screen.getByTestId("task-ref-301"));
    expect(roomSidebarStore.getState().open).toBe(true);
    expect(roomSidebarStore.getState().rooms[3]?.activeThreadId).toBe("task:301");
    expect(onNavigate).not.toHaveBeenCalled();

    resetRoomSidebar();
    fireEvent.click(screen.getByRole("button", { name: /Checklist redesign/ }));
    expect(roomSidebarStore.getState().open).toBe(true);
    expect(roomSidebarStore.getState().rooms[3]?.activeThreadId).toBe("task:301");
    expect(onNavigate).not.toHaveBeenCalled();
  });

  it("routes ApprovalsPage and ApprovalDetailPage task links into ThreadPane", async () => {
    const store = createWorkspaceStore({ demoMode: null });
    const approval = {
      id: 55,
      agent: "coder",
      kind: "merge",
      target: "main",
      summary: "Merge header polish",
      payloadHash: "abc123",
      approver: "owner",
      waitsOnOwner: true,
      task: 301,
      state: "pending",
      createdAt: "2026-12-22T10:00:00Z",
    };
    store.setState({
      connectionMode: "live",
      state: { ...store.getState().state!, approvals: [approval] },
      getClient: () =>
        ({
          listApprovals: vi.fn().mockResolvedValue({ approvals: [approval] }),
          getApproval: vi.fn().mockResolvedValue({ approval }),
          listConnections: vi.fn().mockResolvedValue({ connections: [] }),
        }) as unknown as OpenSecondApiClient,
    });

    renderWithStore(<ApprovalsPage />, store);
    fireEvent.click(await screen.findByRole("button", { name: /Task #301/ }));
    expect(roomSidebarStore.getState().open).toBe(true);
    expect(roomSidebarStore.getState().rooms[3]?.activeThreadId).toBe("task:301");
    expect(store.getState().route).toEqual({ kind: "room", roomId: 3 });

    cleanup();
    resetRoomSidebar();
    store.setState({ route: { kind: "approval", approvalId: 55 } });
    renderWithStore(<ApprovalDetailPage approvalId={55} />, store);
    fireEvent.click(await screen.findByRole("button", { name: /Task #301/ }));
    expect(roomSidebarStore.getState().open).toBe(true);
    expect(roomSidebarStore.getState().rooms[3]?.activeThreadId).toBe("task:301");
  });

  it("routes NeedsYouPage Request tweak through steerThread when threadRoom exists, falling back to messageTask otherwise", async () => {
    const store = createWorkspaceStore({ demoMode: null });
    const steerThread = vi.fn().mockResolvedValue({ ok: true });
    const messageTask = vi.fn().mockResolvedValue({ ok: true });
    const baseState = store.getState().state!;
    const waitingIssue = {
      ...baseState.issues![0]!,
      id: 701,
      key: "E-701",
      title: "Review release notes",
      status: "waiting" as const,
      owner: "assistant",
      threadRoom: 740,
      decision: {
        kind: "approve" as const,
        question: "Approve notes?",
        options: ["Approve", "Hold"],
        context: "Release notes ready to verify",
      },
    };
    store.setState({
      connectionMode: "live",
      activeUrl: "http://127.0.0.1:18990",
      state: { ...baseState, working: [], issues: [waitingIssue], approvals: [] },
      getClient: () =>
        ({
          getBaseUrl: () => "http://127.0.0.1:18990",
          steerThread,
          messageTask,
          postTalk: vi.fn().mockResolvedValue({ ok: true }),
          sendToSession: vi.fn().mockResolvedValue({ ok: true }),
          listApprovals: vi.fn().mockResolvedValue([]),
          listConnections: vi.fn().mockResolvedValue({ connections: [] }),
          applySettings: vi.fn().mockResolvedValue({ ok: true }),
          refresh: vi.fn(),
        }) as unknown as OpenSecondApiClient,
    });

    renderWithStore(<NeedsYouPage onOpenExternal={vi.fn()} />, store);
    await screen.findByTestId("needs-you-page");
    const showQueue1 = screen.queryByTestId("waiting-show-queue");
    if (showQueue1) fireEvent.click(showQueue1);
    const tweakBtn = await screen.findByRole("button", { name: /Request tweak/i });
    fireEvent.click(tweakBtn);
    const input = await screen.findByLabelText(/Tweak request for/i);
    fireEvent.change(input, { target: { value: "Tighten intro line" } });
    fireEvent.click(screen.getByRole("button", { name: "Send tweak" }));
    await waitFor(() => expect(steerThread).toHaveBeenCalledWith(740, { text: "Tighten intro line", files: [] }));
    expect(messageTask).not.toHaveBeenCalled();

    // Without threadRoom, falls back to messageTask
    cleanup();
    steerThread.mockClear();
    messageTask.mockClear();
    store.setState({
      state: { ...baseState, working: [], issues: [{ ...waitingIssue, threadRoom: null }], approvals: [] },
    });
    renderWithStore(<NeedsYouPage onOpenExternal={vi.fn()} />, store);
    await screen.findByTestId("needs-you-page");
    const showQueue2 = screen.queryByTestId("waiting-show-queue");
    if (showQueue2) fireEvent.click(showQueue2);
    fireEvent.click(await screen.findByRole("button", { name: /Request tweak/i }));
    const input2 = await screen.findByLabelText(/Tweak request for/i);
    fireEvent.change(input2, { target: { value: "Add changelog link" } });
    fireEvent.click(screen.getByRole("button", { name: "Send tweak" }));
    await waitFor(() => expect(messageTask).toHaveBeenCalledWith(701, { text: "Add changelog link", files: [] }));
    expect(steerThread).not.toHaveBeenCalled();
  });

  it("mounts ThreadPane inside TaskSplitPane and expands to full-width ThreadPane", async () => {
    const store = createWorkspaceStore({ demoMode: null });
    renderWithStore(
      <TaskSplitPane roomId={3} taskId={301} isMac={false} onOpenExternal={vi.fn()}>
        <div>Chat column</div>
      </TaskSplitPane>,
      store,
    );

    expect(await screen.findByTestId("task-split-close")).toBeInTheDocument();
    expect(screen.getByTestId("thread-detail-view")).toHaveAttribute("data-thread-pane", "true");
    fireEvent.click(screen.getByTestId("sidebar-expand-toggle"));
    expect(roomSidebarStore.getState().open).toBe(true);
    expect(roomSidebarStore.getState().expanded).toBe(true);
    expect(roomSidebarStore.getState().rooms[3]?.activeThreadId).toBe("task:301");
    expect(store.getState().route).toEqual({ kind: "room", roomId: 3 });
  });
});
