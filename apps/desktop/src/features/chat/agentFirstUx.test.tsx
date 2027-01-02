import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiError, type OpenSecondApiClient } from "@/api/client.ts";
import type { AgentRow, ChatMsg, RoomRow } from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { MessageBubble } from "./MessageBubble.tsx";
import { resetRoomSidebar } from "./sidebar/roomSidebarStore.ts";
import { ThreadPane } from "./sidebar/ThreadPane.tsx";
import type { ChannelThreadItem } from "./sidebar/threadModel.ts";

beforeEach(() => {
  localStorage.clear();
  resetRoomSidebar();
});

afterEach(() => {
  cleanup();
  localStorage.clear();
  resetRoomSidebar();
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

const AGENTS: AgentRow[] = [
  { id: "main", name: "Ember", principal: "owner", room: 1, dmRoomId: 1, homeSpace: 1, enabled: true, pendingApprovals: 0 },
  {
    id: "coder",
    name: "Coder",
    principal: "owner",
    room: 10,
    dmRoomId: 10,
    homeSpace: 1,
    enabled: true,
    pendingApprovals: 0,
    maxConcurrentThreads: 4,
    workSummary: { needsYou: 0, homeDirect: 1, teamDrawer: 0, escalated: 0, active: 2, directReports: 0, descendants: 0 },
  },
  {
    id: "scout",
    name: "Scout",
    principal: "owner",
    room: null,
    dmRoomId: null,
    homeSpace: 1,
    enabled: true,
    pendingApprovals: 0,
    maxConcurrentThreads: 4,
  },
];

describe("MessageBubble authorAgentId attribution", () => {
  const baseHandlers = {
    isPinned: false,
    isHighlighted: false,
    onReply: vi.fn(),
    onJumpToMessage: vi.fn(),
    onPinToggle: vi.fn(() => Promise.resolve(undefined)),
    onOpenReport: vi.fn(),
    onOpenTrace: vi.fn(),
    onNavigate: vi.fn(),
    onOpenExternal: vi.fn(),
  };

  it("attributes distinct speaking teammates inside multi-agent Channels", () => {
    const store = createWorkspaceStore({ demoMode: null });
    const channel: RoomRow = {
      id: 2,
      name: "engineering",
      kind: "ongoing",
      visibility: "public",
      unread: 0,
      needs: 0,
      busy: false,
      active: true,
      agents: [
        { agent: "main", name: "Ember", mode: "active", lanePolicy: "per_channel", role: "member" },
        { agent: "coder", name: "Coder", mode: "active", lanePolicy: "per_channel", role: "member" },
      ],
    };
    store.setState({ state: { ...store.getState().state!, rooms: [channel], agents: AGENTS } });

    const msg: ChatMsg = { id: 11, mine: false, authorAgentId: "coder", text: "Patch ready.", time: "2m", at: "2026-12-23T00:00:00Z" };
    renderWithStore(
      <MessageBubble {...baseHandlers} message={msg} roomId={2} authorLabel="Ember" authorRole="lead" authorTitle="Lead" />,
      store,
    );

    const head = screen.getByTestId("assistant-turn-head-11");
    expect(head.getAttribute("data-multi-agent-attribution")).toBe("true");
    expect(head.textContent).toContain("Coder");
    expect(screen.getByTestId("chat-message-11").getAttribute("data-author-agent-id")).toBe("coder");
  });

  it("keeps 1:1 direct DM turn headers calm without role suffix clutter", () => {
    const store = createWorkspaceStore({ demoMode: null });
    const dm: RoomRow = {
      id: 10,
      name: "Coder",
      kind: "direct",
      visibility: "private",
      unread: 0,
      needs: 0,
      busy: false,
      active: true,
      agents: [{ agent: "coder", name: "Coder", mode: "active", lanePolicy: "per_channel", role: "member" }],
    };
    store.setState({ state: { ...store.getState().state!, rooms: [dm], agents: AGENTS } });

    const msg: ChatMsg = { id: 12, mine: false, authorAgentId: "coder", text: "All tests green.", time: "1m", at: "2026-12-23T00:00:00Z" };
    renderWithStore(
      <MessageBubble
        {...baseHandlers}
        message={msg}
        roomId={10}
        authorLabel="Coder"
        authorRole="coder"
        authorTitle="Developer"
        isDirectDm
      />,
      store,
    );

    const head = screen.getByTestId("assistant-turn-head-12");
    expect(head.getAttribute("data-dm-quiet")).toBe("true");
    expect(head.textContent).not.toContain("Developer");
  });
});

describe("ThreadPane assignee chip, calm header, and 409 stale_fence handling", () => {
  it("hides budget/fence clutter by default and recovers cleanly from 409 stale_fence on reassign", async () => {
    const store = createWorkspaceStore({ demoMode: null });
    let calls = 0;
    const assignThread = vi.fn().mockImplementation(() => {
      calls += 1;
      if (calls === 1) {
        return Promise.reject(
          new ApiError(409, "Fence token is stale", { error: "Fence token is stale", code: "stale_fence" }, "stale_fence"),
        );
      }
      return Promise.resolve({
        threadId: 500,
        assigneeKind: "agent",
        assigneeAgentId: "scout",
        previousAgentId: "coder",
        fenceToken: 5,
        withdrawnApprovals: 0,
      });
    });
    const getThread = vi.fn().mockResolvedValue({
      id: 500,
      handle: "thread-500",
      title: "Fix retry policy",
      spaceId: 1,
      channelId: 2,
      status: "active",
      activity: "idle",
      threadGroup: "idle",
      threadState: "ready",
      surface: "home_direct",
      statusLabel: "Ready",
      statusSummary: "",
      assigneeKind: "agent",
      assigneeAgentId: "coder",
      fenceToken: 4,
      createdAt: "2026-12-23T00:00:00Z",
      updatedAt: "2026-12-23T00:00:00Z",
      messages: [],
      earlier: false,
    });
    const listThreadDelegations = vi.fn().mockResolvedValue({ threadId: 500, groups: [] });

    store.setState({
      connectionMode: "live",
      getClient: () => ({ assignThread, getThread, listThreadDelegations }) as unknown as OpenSecondApiClient,
      state: { ...store.getState().state!, agents: AGENTS },
    });

    const thread: ChannelThreadItem = {
      id: "room:500",
      kind: "discussion",
      group: "idle",
      title: "Fix retry policy",
      subtitle: "",
      roomId: 500,
      parentRoomId: 2,
      timeLabel: "now",
      repliesCount: 0,
      assigneeKind: "agent",
      assigneeAgentId: "coder",
      fenceToken: 4,
    };

    renderWithStore(
      <ThreadPane
        roomId={2}
        parentRoomName="engineering"
        thread={thread}
        expanded={false}
        onToggleExpand={vi.fn()}
        onBack={vi.fn()}
        onCloseSidebar={vi.fn()}
        onOpenExternal={vi.fn()}
      />,
      store,
    );

    // Calm default header: only agent face, name, and topic (no budget pill or fence token clutter).
    expect(screen.queryByTestId("thread-budget-pill")).toBeNull();
    expect(screen.queryByTestId("thread-assignee-chip")).toBeNull();
    expect(screen.getByTestId("thread-info-trigger").textContent).toContain("Coder");
    expect(screen.getByTestId("thread-info-trigger").textContent).not.toContain("fence");

    fireEvent.click(screen.getByTestId("thread-info-trigger"));
    await waitFor(() => expect(screen.getByTestId("thread-info-popover")).toBeTruthy());
    fireEvent.click(screen.getByTestId("thread-info-row-agent"));
    await waitFor(() => expect(screen.getByTestId("assign-thread-popover")).toBeTruthy());

    fireEvent.click(screen.getByTestId("assign-option-scout"));
    await waitFor(() => expect(screen.getByTestId("assign-stale-fence-banner")).toBeTruthy());

    fireEvent.click(screen.getByTestId("assign-stale-fence-retry"));
    await waitFor(() => {
      expect(assignThread).toHaveBeenCalledTimes(2);
      expect(getThread.mock.calls.length).toBeGreaterThanOrEqual(2);
    });
  });
});
