import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { OpenSecondApiClient } from "@/api/client.ts";
import type { ChatMsg, SessionLiveEvent } from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { ApprovalDetailPage } from "@/features/approvals/ApprovalDetailPage.tsx";
import { ApprovalsPage } from "@/features/approvals/ApprovalsPage.tsx";
import { MessageBubble } from "@/features/chat/MessageBubble.tsx";
import { NeedsYouPage } from "@/features/needsYou/NeedsYouPage.tsx";
import { TaskSplitPane } from "@/features/workStrip/TaskSplitPane.tsx";
import { resetWorkStrip } from "@/features/workStrip/workStripStore.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { resetRoomSidebar, roomSidebarStore } from "./roomSidebarStore.ts";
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

    await waitFor(() => expect(screen.getByTestId("thread-sse-live")).toBeInTheDocument());
    expect(screen.getByTestId("thread-pill-live-screen")).toHaveTextContent("Live screen");
    await waitFor(() => expect(screen.getByTestId("thread-pill-outputs")).toHaveTextContent("Outputs · 2"));

    // Outputs pill mounts lazy ThreadOutputsPanel
    fireEvent.click(screen.getByTestId("thread-pill-outputs"));
    expect(await screen.findByTestId("thread-outputs-panel")).toHaveTextContent("PR #55");

    // Details pill mounts lazy ThreadDetailsPanel
    fireEvent.click(screen.getByTestId("thread-pill-details"));
    expect(await screen.findByTestId("thread-details-panel")).toHaveTextContent("Ship clean header spacing.");

    // Live SSE delta & runner question appear inline inside ThreadPane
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

    expect(screen.getByTestId("thread-live-stream")).toHaveTextContent("Streaming token output");
    expect(screen.getByTestId("thread-waiting-callout")).toHaveTextContent("Keep compact padding?");
    fireEvent.click(screen.getByTestId("thread-decision-opt-0"));
    await waitFor(() => expect(steerThread).toHaveBeenCalledWith(140, { text: "Keep", files: [] }));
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
