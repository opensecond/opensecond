import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { OpenSecondApiClient } from "@/api/client.ts";
import type { ChatMsg, DecisionCardBlock } from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { RoomAsks } from "./agent/RoomAsks.tsx";
import { DecisionBlockCard } from "./DecisionBlockCard.tsx";
import { formatWaitingSince, isLegacyRecheckMessage } from "./decisionCards.ts";
import { buildRows } from "./eventRows.ts";
import { ThreadPane } from "./sidebar/ThreadPane.tsx";
import type { ChannelThreadItem } from "./sidebar/threadModel.ts";

afterEach(() => {
  cleanup();
});

describe("desktop decisionCards helpers and eventRows filtering", () => {
  it("hides legacy Re-checked bubbles without dropping real messages or decision cards", () => {
    const msgs: ChatMsg[] = [
      { id: 1, mine: false, text: "Benchmarked both.", time: "11:24", at: "2026-11-05T11:24:00Z" },
      { id: 2, mine: false, text: "Re-checked: still waiting on your pick", time: "11:25", at: "2026-11-05T11:25:00Z" },
      {
        id: 3,
        mine: false,
        text: "Re-checked: pick one",
        time: "11:26",
        at: "2026-11-05T11:26:00Z",
        blocks: [{ kind: "decision", payload: { question: "Pick one", options: ["A", "B"] } }],
      },
      { id: 4, mine: true, text: "Re-checked: looks fine", time: "11:27", at: "2026-11-05T11:27:00Z" },
    ];
    expect(isLegacyRecheckMessage(msgs[1]!)).toBe(true);
    expect(isLegacyRecheckMessage(msgs[2]!)).toBe(false);
    expect(isLegacyRecheckMessage(msgs[3]!)).toBe(false);
    expect(buildRows(msgs).map((r) => r.key)).toEqual(["1", "3", "4"]);
    expect(formatWaitingSince("2026-11-05T11:24:00Z", new Date("2026-12-24T12:00:00Z"))).toBe("since Nov 5");
  });
});

describe("DecisionBlockCard", () => {
  it("renders recommended and neutral option cards, resolves via updateThreadWork, and renders answered state", async () => {
    const updateThreadWork = vi.fn().mockResolvedValue({ id: 40 });
    const history = vi.fn().mockResolvedValue({ chat: [] });
    const onDecisionAnswered = vi.fn();
    const store = createWorkspaceStore({ demoMode: null });
    store.setState({
      connectionMode: "live",
      getClient: () =>
        ({
          updateThreadWork,
          history,
          getState: vi.fn().mockResolvedValue(store.getState().state),
        }) as unknown as OpenSecondApiClient,
    });

    const block: DecisionCardBlock = {
      askId: 77,
      taskId: 12,
      threadId: 40,
      question: "Benchmarked both on 120k docs:",
      options: ["Pick A", "Pick B"],
      recommend: 0,
      choices: [
        { label: "Pick A", title: "Option A · Managed Search", summary: "$180/mo · zero ops", why: "Ready today" },
        { label: "Pick B", title: "Option B · Self-hosted index", summary: "$45/mo · ~1 day setup" },
      ],
      state: "open",
    };

    render(
      <ThemeProvider initialReducedMotion={true}>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <DecisionBlockCard block={block} messageText={block.question} roomId={40} onDecisionAnswered={onDecisionAnswered} />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );

    expect(screen.getByText("Option A · Managed Search")).toBeInTheDocument();
    expect(screen.getByText("Recommended")).toBeInTheDocument();
    expect(screen.getByText("Option B · Self-hosted index")).toBeInTheDocument();
    expect(screen.getByText("Tap an option or reply below")).toBeInTheDocument();

    fireEvent.click(screen.getByTestId("inline-decision-option-0"));
    await waitFor(() => expect(updateThreadWork).toHaveBeenCalledWith("40", { decideChoice: "Pick A" }));
    await waitFor(() => expect(onDecisionAnswered).toHaveBeenCalledOnce());
    expect(screen.getByText("Chosen")).toBeInTheDocument();
    expect(screen.getByTestId("inline-decision-option-0")).toHaveAttribute("aria-disabled", "true");
    expect(screen.queryByText("Tap an option or reply below")).toBeNull();
  });
});

describe("RoomAsks and ThreadPane inline decision sync", () => {
  it("suppresses floating RoomAsks QuestionCard when an open inline DecisionCardBlock exists", () => {
    const store = createWorkspaceStore({ demoMode: null });
    const baseState = store.getState().state!;
    store.setState({
      state: {
        ...baseState,
        approvals: [],
        working: [
          {
            id: "w-12",
            kind: "task",
            task: 12,
            state: "waiting",
            title: "Search vendor",
            ask: "Pick a vendor?",
            options: ["Pick A", "Pick B"],
          },
        ] as typeof baseState.working,
      },
      roomMessages: {
        1: [
          {
            id: 50,
            mine: false,
            text: "Pick a vendor?",
            time: "11:24",
            at: "2026-11-05T11:24:00Z",
            blocks: [{ kind: "decision", payload: { askId: 50, taskId: 12, question: "Pick a vendor?", options: ["Pick A", "Pick B"] } }],
          },
        ],
      },
    });

    const { container } = render(
      <ThemeProvider initialReducedMotion={true}>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <RoomAsks roomId={1} onPrefill={vi.fn()} />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );
    expect(container.querySelector('[data-testid="room-asks"]')).toBeNull();
  });

  it("shows Needs you · since <date> pill and hides redundant waiting callout when decision is inline in ThreadPane", async () => {
    const store = createWorkspaceStore({ demoMode: null });
    const thread: ChannelThreadItem = {
      id: "task:12",
      kind: "task",
      group: "waiting",
      title: "Vendor pick",
      subtitle: "Waiting",
      taskId: 12,
      roomId: 40,
      parentRoomId: 1,
      timeLabel: "now",
      repliesCount: 2,
      decision: { question: "Pick one?", options: ["Pick A", "Pick B"] },
      messages: [
        { id: "1", mine: true, author: "You", time: "11:18", text: "Compare search vendors." },
        { id: "2", mine: false, author: "Maya", time: "11:24", text: "Re-checked: still waiting" },
        {
          id: "3",
          mine: false,
          author: "Maya",
          time: "11:24",
          text: "Benchmarked both:",
          blocks: [
            {
              kind: "decision",
              payload: {
                askId: 3,
                taskId: 12,
                threadId: 40,
                question: "Benchmarked both:",
                options: ["Pick A", "Pick B"],
                recommend: 0,
                asked: "2026-11-05T11:24:00Z",
                state: "open",
              },
            },
          ],
        },
      ],
    };
    const baseState = store.getState().state!;
    store.setState({
      connectionMode: "live",
      state: {
        ...baseState,
        approvals: [],
        issues: [
          {
            id: 12,
            key: "OS-12",
            title: "Vendor pick",
            owner: "assistant",
            status: "waiting",
            priority: 2,
            today: false,
            updated: "2026-11-05T11:24:00Z",
            decision: { question: "Benchmarked both:", options: ["Pick A", "Pick B"], asked: "2026-11-05T11:24:00Z" },
          },
        ],
      },
      getClient: () =>
        ({
          getTask: vi.fn().mockResolvedValue({
            id: 12,
            key: "OS-12",
            title: "Vendor pick",
            status: "waiting",
            owner: "assistant",
            priority: 2,
            today: false,
            updated: "2026-11-05T11:24:00Z",
            decision: { question: "Benchmarked both:", options: ["Pick A", "Pick B"], asked: "2026-11-05T11:24:00Z" },
          }),
          history: vi.fn().mockResolvedValue({ chat: [] }),
        }) as unknown as OpenSecondApiClient,
    });

    render(
      <ThemeProvider initialReducedMotion={true}>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <ThreadPane
              roomId={1}
              parentRoomName="Docs"
              thread={thread}
              expanded={false}
              onToggleExpand={vi.fn()}
              onBack={vi.fn()}
              onCloseSidebar={vi.fn()}
              onOpenExternal={vi.fn()}
            />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );

    expect(await screen.findByTestId("inline-decision-card")).toBeInTheDocument();
    expect(screen.queryByTestId("thread-status-pill")).toBeNull();
    expect(screen.queryByTestId("thread-waiting-callout")).toBeNull();
    expect(screen.queryByText(/Re-checked: still waiting/)).toBeNull();
    expect(screen.getByTestId("thread-composer-input").getAttribute("placeholder")).toMatch(/^Or answer .+ here$/);
  });
});
