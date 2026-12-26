import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { AgentRow, ChatMsg, Issue, RoomRow } from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { MessageList } from "./MessageList.tsx";
import { ThreadUpdateRow } from "./ThreadUpdateRow.tsx";

const decideIssueMock = vi.hoisted(() => ({
  fn: vi.fn(() => Promise.resolve()),
}));

vi.mock("@/features/issues/decideIssue.ts", () => ({
  decideIssue: decideIssueMock.fn,
}));

afterEach(() => {
  cleanup();
  decideIssueMock.fn.mockReset();
});

const agents: AgentRow[] = [
  { id: "main", name: "Maya", enabled: true, principal: "owner", dmRoomId: 1 },
  { id: "theo", name: "Theo", enabled: true, principal: "owner", dmRoomId: 2 },
  { id: "elena", name: "Elena", enabled: true, principal: "owner", dmRoomId: 3 },
  { id: "sam", name: "Sam", enabled: true, principal: "owner", dmRoomId: 4 },
];

const rooms: RoomRow[] = [
  { id: 1, name: "Maya", active: true, busy: false, needs: 0, unread: 0, kind: "direct" },
  { id: 42, name: "Fix saved cards at checkout", active: true, busy: false, needs: 0, unread: 0, kind: "bounded", leadAgentId: "theo" },
  { id: 43, name: "Pick a search vendor", active: true, busy: false, needs: 0, unread: 0, kind: "bounded", leadAgentId: "elena" },
  { id: 44, name: "Test prices", active: true, busy: false, needs: 0, unread: 0, kind: "bounded", leadAgentId: "sam" },
];

const makeIssue = (overrides: Partial<Issue> = {}): Issue => ({
  id: 13,
  key: "K-13",
  title: "Pick a search vendor",
  owner: "owner",
  priority: 2,
  status: "waiting",
  today: false,
  updated: "2026-12-26T13:09:00Z",
  threadRoom: 43,
  assigneeAgentId: "elena",
  decision: {
    question: "Which search vendor should we use?",
    context: "I recommend Typesense. It was faster in the Toronto test.",
    options: ["Typesense", "Algolia"],
    notes: ["$90 a month", "$240 a month"],
    recommend: 0,
  },
  ...overrides,
});

const makeRollupMsg = (id: number, overrides: Partial<ChatMsg> = {}): ChatMsg => ({
  id,
  mine: false,
  event: true,
  time: "12:58",
  at: `2026-12-26T12:${String(id % 60).padStart(2, "0")}:00Z`,
  text: 'Thread "Fix saved cards at checkout" finished: Done',
  rollup: { room: 42, task: 12, key: "Fix saved cards at checkout", title: "Fix saved cards at checkout", trigger: "done" },
  refs: [
    {
      kind: "thread",
      label: "Fix saved cards at checkout",
      task: 12,
      title: "Fix saved cards at checkout",
      room: 42,
      trigger: "done",
    },
  ],
  ...overrides,
});

function makeStore(issues: Issue[] = [makeIssue()]) {
  const store = createWorkspaceStore({ demoMode: null });
  store.setState({
    state: {
      assistant: "Maya",
      rooms,
      agents,
      issues,
    } as never,
  });
  return store;
}

function renderList(
  messages: ChatMsg[],
  opts: {
    scheme?: "dark" | "light";
    isDirectDm?: boolean;
    roomId?: number;
    issues?: Issue[];
    jumpRequest?: { room: number; messageId: number; seq: number } | null;
    onOpenThread?: ReturnType<typeof vi.fn>;
  } = {},
) {
  const store = makeStore(opts.issues);
  const onOpenThread = opts.onOpenThread ?? vi.fn();
  const view = render(
    <ThemeProvider initialAppearance={opts.scheme ?? "dark"} initialReducedMotion>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>
          <MessageList
            roomId={opts.roomId ?? 1}
            roomName="product-launch"
            authorLabel="Maya"
            isDirectDm={opts.isDirectDm}
            messages={messages}
            pinnedIds={new Set()}
            liveTurn={null}
            failedSends={[]}
            hasEarlier={false}
            loadingEarlier={false}
            jumpRequest={opts.jumpRequest ?? null}
            onClearJumpRequest={vi.fn()}
            onLoadEarlier={vi.fn().mockResolvedValue(undefined)}
            onReply={vi.fn()}
            onJumpToMessage={vi.fn()}
            onPinToggle={vi.fn().mockResolvedValue(undefined)}
            onRetryFailed={vi.fn()}
            onDismissFailed={vi.fn()}
            onOpenReport={vi.fn()}
            onOpenTrace={vi.fn()}
            onNavigate={vi.fn()}
            onOpenExternal={vi.fn()}
            onOpenThread={onOpenThread}
            onConnectHut={vi.fn()}
            isMac
          />
        </WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
  return { ...view, onOpenThread, store };
}

describe("desktop ThreadUpdateRow", () => {
  it("renders a finished thread once as a single calm row in Evening Dark & Morning Light and opens the thread on click", async () => {
    for (const scheme of ["dark", "light"] as const) {
      cleanup();
      const { onOpenThread } = renderList(
        [
          makeRollupMsg(10),
          {
            id: 11,
            mine: false,
            event: true,
            time: "12:58",
            at: "2026-12-26T12:58:00Z",
            text: '- [rollup] Thread "Fix saved cards at checkout" finished: Done',
          },
          {
            id: 12,
            mine: false,
            event: true,
            time: "12:58",
            at: "2026-12-26T12:58:00Z",
            text: '- [link] From thread "Fix saved cards at checkout"',
          },
        ],
        { scheme },
      );

      const row = await screen.findByTestId("thread-update-row-10");
      expect(row).toHaveTextContent("Theo finished Fix saved cards at checkout");
      expect(screen.queryByTestId("rollup-badge-10")).not.toBeInTheDocument();
      expect(screen.queryByText(/Roll-up ·/)).not.toBeInTheDocument();
      expect(screen.queryByText(/finished: Done/)).not.toBeInTheDocument();
      expect(screen.queryByTestId("chat-event-batch")).not.toBeInTheDocument();
      expect(screen.getAllByText(/Fix saved cards at checkout/)).toHaveLength(1);

      fireEvent.click(row);
      expect(onOpenThread).toHaveBeenCalledWith(expect.objectContaining({ room: 42, task: 12 }));
    }
  });

  it("renders a question thread once as an amber card, fills only the recommended option, opens thread, answers, and shows error on failure", async () => {
    const askMsg = makeRollupMsg(20, {
      text: 'Thread "Pick a search vendor" needs your decision: Which search vendor should we use?',
      rollup: { room: 43, task: 13, key: "Pick a search vendor", title: "Pick a search vendor", trigger: "ask" },
      refs: [{ kind: "thread", label: "Pick a search vendor", task: 13, title: "Pick a search vendor", room: 43, trigger: "ask" }],
    });

    const { onOpenThread } = renderList([askMsg]);
    expect(await screen.findByTestId("thread-update-card-20")).toBeInTheDocument();
    expect(screen.queryByTestId("rollup-badge-20")).not.toBeInTheDocument();
    expect(screen.getByText("Elena asks")).toBeInTheDocument();
    expect(screen.getByText("Which search vendor should we use?")).toBeInTheDocument();
    expect(screen.getByText("I recommend Typesense. It was faster in the Toronto test.")).toBeInTheDocument();

    const opt0 = screen.getByTestId("thread-update-option-20-0");
    const opt1 = screen.getByTestId("thread-update-option-20-1");
    expect(opt0.className).toContain("bg-[var(--eh-sun)]");
    expect(opt1.className).not.toContain("bg-[var(--eh-sun)]");

    fireEvent.click(screen.getByTestId("thread-update-card-header-20"));
    expect(onOpenThread).toHaveBeenCalledWith(expect.objectContaining({ room: 43, task: 13 }));

    decideIssueMock.fn.mockRejectedValueOnce(new Error("boom"));
    fireEvent.click(opt0);
    await waitFor(() => expect(screen.getByTestId("thread-update-error-20")).toHaveTextContent("Could not send. Try again"));

    decideIssueMock.fn.mockResolvedValueOnce(undefined);
    fireEvent.click(screen.getByTestId("thread-update-option-20-0"));
    await waitFor(() =>
      expect(screen.getByTestId("thread-update-row-20")).toHaveTextContent("You chose Typesense for Pick a search vendor"),
    );
  });

  it("does not fill any option button when no option is recommended", async () => {
    const askMsg = makeRollupMsg(21, {
      text: 'Thread "Pick a search vendor" needs your decision: Pick one?',
      rollup: { room: 43, task: 13, key: "Pick a search vendor", title: "Pick a search vendor", trigger: "ask" },
    });
    renderList([askMsg], {
      issues: [makeIssue({ decision: { question: "Pick one?", options: ["Alpha", "Beta"], recommend: null } })],
    });
    expect((await screen.findByTestId("thread-update-option-21-0")).className).not.toContain("bg-[var(--eh-sun)]");
    expect(screen.getByTestId("thread-update-option-21-1").className).not.toContain("bg-[var(--eh-sun)]");
  });

  it("folds 3 finished rows into one expandable summary and opens individual threads", async () => {
    const { onOpenThread } = renderList([
      makeRollupMsg(30, { rollup: { room: 42, task: 12, key: "One", title: "One", trigger: "done" }, text: 'Thread "One" finished: Done' }),
      makeRollupMsg(31, { rollup: { room: 43, task: 13, key: "Two", title: "Two", trigger: "done" }, text: 'Thread "Two" finished: Done' }),
      makeRollupMsg(32, {
        rollup: { room: 44, task: 14, key: "Three", title: "Three", trigger: "done" },
        text: 'Thread "Three" finished: Done',
      }),
    ]);

    const toggle = await screen.findByTestId("thread-update-fold-toggle-30");
    expect(toggle).toHaveTextContent("3 finished");
    expect(screen.queryByTestId("thread-update-fold-list-30")).not.toBeInTheDocument();

    fireEvent.click(toggle);
    const item = screen.getByTestId("thread-update-fold-item-31");
    expect(item).toHaveTextContent("Elena Two");
    fireEvent.click(item);
    expect(onOpenThread).toHaveBeenCalledWith(expect.objectContaining({ room: 43, task: 13 }));
  });

  it("hides agent for unknown owners and same-agent DMs, and handles stuck, stopped, results, and files", () => {
    const store = makeStore([]);
    const wrap = (node: React.ReactNode) => (
      <ThemeProvider initialAppearance="light" initialReducedMotion>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>{node}</WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>
    );

    const { rerender } = render(
      wrap(
        <ThreadUpdateRow
          message={makeRollupMsg(40, { rollup: { room: 99, task: 99, key: "Old", title: "Old task", trigger: "done" } })}
          onOpenReport={vi.fn()}
          onOpenExternal={vi.fn()}
        />,
      ),
    );
    expect(screen.getByTestId("thread-update-row-40")).toHaveTextContent("Finished Old task");
    expect(screen.queryByText("Maya")).not.toBeInTheDocument();

    rerender(wrap(<ThreadUpdateRow message={makeRollupMsg(41)} roomId={2} isDirectDm onOpenReport={vi.fn()} onOpenExternal={vi.fn()} />));
    expect(screen.getByTestId("thread-update-row-41")).toHaveTextContent("Finished Fix saved cards at checkout");
    expect(screen.queryByText("Theo")).not.toBeInTheDocument();

    rerender(
      wrap(
        <ThreadUpdateRow
          message={makeRollupMsg(42, {
            text: 'Thread "Export orders" is blocked: Sign-in expired.',
            rollup: { room: 42, task: 12, key: "Export orders", title: "Export orders", trigger: "blocked" },
          })}
          onOpenReport={vi.fn()}
          onOpenExternal={vi.fn()}
        />,
      ),
    );
    expect(screen.getByTestId("thread-update-reason-42")).toHaveTextContent("Sign-in expired.");

    rerender(
      wrap(
        <ThreadUpdateRow
          message={makeRollupMsg(43, {
            text: 'Thread "Print labels" was stopped: Hidden detail',
            rollup: { room: 42, task: 12, key: "Print labels", title: "Print labels", trigger: "stopped" },
          })}
          onOpenReport={vi.fn()}
          onOpenExternal={vi.fn()}
        />,
      ),
    );
    expect(screen.getByTestId("thread-update-row-43")).toHaveTextContent("Theo was stopped Print labels");
    expect(screen.queryByText("Hidden detail")).not.toBeInTheDocument();

    rerender(
      wrap(
        <ThreadUpdateRow
          message={makeRollupMsg(44, {
            files: [{ name: "Vendor comparison.pdf", url: "/u/vendor.pdf", kind: "file" }],
          })}
          onOpenReport={vi.fn()}
          onOpenExternal={vi.fn()}
        />,
      ),
    );
    expect(screen.getByText("Vendor comparison.pdf")).toBeInTheDocument();
  });

  it("routes PDFs and relative server files to openFileViewer, HTML reports to onOpenReport, opensecond links to onOpenLink, and external URLs to onOpenExternal", () => {
    const store = makeStore([
      makeIssue({
        id: 12,
        threadRoom: 42,
        status: "done",
        artifacts: [
          { id: 7, kind: "html", name: "Summary.html", url: "/api/artifacts/7", at: "2026-12-26T12:58:00Z" },
          { id: 9, kind: "video", name: "Clip.mp4", url: "/api/artifacts/9", at: "2026-12-26T12:58:00Z" },
        ],
      }),
    ]);
    const onOpenReport = vi.fn();
    const onOpenExternal = vi.fn();
    const onOpenLink = vi.fn();
    const openFileViewerSpy = vi.spyOn(store.getState(), "openFileViewer");
    const pdfFile = { name: "Vendor comparison.pdf", url: "/u/vendor.pdf", kind: "file" as const };

    render(
      <ThemeProvider initialAppearance="dark" initialReducedMotion>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <ThreadUpdateRow
              message={makeRollupMsg(50, {
                files: [pdfFile],
                refs: [
                  {
                    kind: "thread",
                    label: "Fix saved cards at checkout",
                    task: 12,
                    title: "Fix saved cards at checkout",
                    room: 42,
                    trigger: "done",
                  },
                  { kind: "link", label: "Report URL", url: "/uploads/out.html?v=1" },
                  { kind: "link", label: "Preview", url: "preview://report" },
                  { kind: "task", label: "Open task", url: "opensecond://task/12" },
                  { kind: "pr", label: "PR #42", url: "https://example.com/pr/42" },
                ],
              })}
              onOpenReport={onOpenReport}
              onOpenExternal={onOpenExternal}
              onOpenLink={onOpenLink}
            />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );

    fireEvent.click(screen.getByTestId("thread-update-att-50-0"));
    expect(openFileViewerSpy).toHaveBeenCalledWith(pdfFile, "modal");

    fireEvent.click(screen.getByTestId("thread-update-att-50-1"));
    expect(onOpenReport).toHaveBeenCalledWith("Report URL", "/uploads/out.html?v=1");

    fireEvent.click(screen.getByTestId("thread-update-att-50-2"));
    expect(onOpenReport).toHaveBeenCalledWith("Preview", "preview://report");

    fireEvent.click(screen.getByTestId("thread-update-att-50-3"));
    expect(onOpenLink).toHaveBeenCalledWith("opensecond://task/12");

    fireEvent.click(screen.getByTestId("thread-update-att-50-4"));
    expect(onOpenExternal).toHaveBeenCalledWith("https://example.com/pr/42");

    fireEvent.click(screen.getByTestId("thread-update-att-50-5"));
    expect(onOpenReport).toHaveBeenCalledWith("Summary.html", "/api/artifacts/7");

    fireEvent.click(screen.getByTestId("thread-update-att-50-6"));
    expect(openFileViewerSpy).toHaveBeenCalledWith({ name: "Clip.mp4", url: "/api/artifacts/9", kind: "video" }, "modal");

    expect(onOpenExternal).toHaveBeenCalledTimes(1);
    expect(onOpenLink).toHaveBeenCalledTimes(1);
  });

  it("rejects answers and shows an error when offline or missing target thread", async () => {
    const wrap = (store: ReturnType<typeof makeStore>, node: React.ReactNode) => (
      <ThemeProvider initialAppearance="dark" initialReducedMotion>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>{node}</WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>
    );

    const offlineStore = makeStore([makeIssue()]);
    offlineStore.setState({ connectionMode: "offline", getClient: () => null });
    const askMsg = makeRollupMsg(60, {
      text: 'Thread "Pick a search vendor" needs your decision',
      rollup: { room: 43, task: 13, key: "Pick a search vendor", title: "Pick a search vendor", trigger: "ask" },
    });
    const { rerender } = render(wrap(offlineStore, <ThreadUpdateRow message={askMsg} onOpenReport={vi.fn()} onOpenExternal={vi.fn()} />));
    fireEvent.click(screen.getByTestId("thread-update-option-60-0"));
    await waitFor(() => expect(screen.getByTestId("thread-update-error-60")).toHaveTextContent("Could not send. Try again"));
    expect(decideIssueMock.fn).not.toHaveBeenCalled();

    const liveNoClientStore = makeStore([]);
    liveNoClientStore.setState({ connectionMode: "live", getClient: () => null });
    const roomOnlyAsk = makeRollupMsg(61, {
      text: 'Thread "Room only" needs your decision',
      rollup: { room: 43, key: "Room only", title: "Room only", trigger: "ask" },
      refs: [{ kind: "thread", label: "Room only", room: 43, title: "Room only", trigger: "ask" }],
      blocks: [{ kind: "decision", payload: { question: "Proceed?", options: ["Yes", "No"], recommend: 0 } }],
    });
    rerender(wrap(liveNoClientStore, <ThreadUpdateRow message={roomOnlyAsk} onOpenReport={vi.fn()} onOpenExternal={vi.fn()} />));
    fireEvent.click(screen.getByTestId("thread-update-option-61-0"));
    await waitFor(() => expect(screen.getByTestId("thread-update-error-61")).toHaveTextContent("Could not send. Try again"));

    const missingTargetStore = makeStore([]);
    missingTargetStore.setState({ connectionMode: "preview", getClient: () => null });
    const noTargetAsk = makeRollupMsg(62, {
      text: 'Thread "Orphan" needs your decision',
      rollup: { room: null as unknown as number, key: "Orphan", title: "Orphan", trigger: "ask" },
      refs: [],
      blocks: [{ kind: "decision", payload: { question: "Proceed?", options: ["Yes", "No"], recommend: 0 } }],
    });
    rerender(wrap(missingTargetStore, <ThreadUpdateRow message={noTargetAsk} onOpenReport={vi.fn()} onOpenExternal={vi.fn()} />));
    fireEvent.click(screen.getByTestId("thread-update-option-62-0"));
    await waitFor(() => expect(screen.getByTestId("thread-update-error-62")).toHaveTextContent("Could not send. Try again"));
  });

  it("renders only the newest ask rollup as an active card and never falls through a resolved decisionBlock", async () => {
    const waitingIssue = makeIssue();
    const ask = (id: number) =>
      makeRollupMsg(id, {
        text: 'Thread "Pick a search vendor" needs your decision: Which search vendor should we use?',
        rollup: { room: 43, task: 13, key: "Pick a search vendor", title: "Pick a search vendor", trigger: "ask" },
        refs: [{ kind: "thread", label: "Pick a search vendor", task: 13, title: "Pick a search vendor", room: 43, trigger: "ask" }],
      });

    renderList([ask(70), ask(71)], { issues: [waitingIssue] });
    expect(await screen.findByTestId("thread-update-row-70")).toBeInTheDocument();
    expect(screen.queryByTestId("thread-update-card-70")).not.toBeInTheDocument();
    expect(screen.queryByTestId("thread-update-option-70-0")).not.toBeInTheDocument();
    expect(await screen.findByTestId("thread-update-card-71")).toBeInTheDocument();
    expect(screen.getByTestId("thread-update-option-71-0")).toBeInTheDocument();

    cleanup();
    const store = makeStore([waitingIssue]);
    render(
      <ThemeProvider initialAppearance="dark" initialReducedMotion>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <ThreadUpdateRow message={ask(72)} onOpenReport={vi.fn()} onOpenExternal={vi.fn()} />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );
    expect(screen.getByTestId("thread-update-card-72")).toBeInTheDocument();

    cleanup();
    render(
      <ThemeProvider initialAppearance="dark" initialReducedMotion>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <ThreadUpdateRow
              message={{
                ...ask(73),
                blocks: [{ kind: "decision", payload: { question: "Which vendor?", state: "resolved" } }],
              }}
              onOpenReport={vi.fn()}
              onOpenExternal={vi.fn()}
            />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );
    expect(screen.getByTestId("thread-update-row-73")).toBeInTheDocument();
    expect(screen.queryByTestId("thread-update-card-73")).not.toBeInTheDocument();
  });

  it("highlights jumped ThreadUpdateRow and auto-expands and highlights jumped items inside ThreadUpdateFold", async () => {
    renderList([makeRollupMsg(80)], { jumpRequest: { room: 1, messageId: 80, seq: 1 } });
    const row = await screen.findByTestId("thread-update-row-80");
    expect(row.className).toContain("ring-2");

    cleanup();
    renderList(
      [
        makeRollupMsg(81, {
          rollup: { room: 42, task: 12, key: "One", title: "One", trigger: "done" },
          text: 'Thread "One" finished: Done',
        }),
        makeRollupMsg(82, {
          rollup: { room: 43, task: 13, key: "Two", title: "Two", trigger: "done" },
          text: 'Thread "Two" finished: Done',
        }),
        makeRollupMsg(83, {
          rollup: { room: 44, task: 14, key: "Three", title: "Three", trigger: "done" },
          text: 'Thread "Three" finished: Done',
        }),
      ],
      { jumpRequest: { room: 1, messageId: 82, seq: 2 } },
    );

    const fold = await screen.findByTestId("thread-update-fold-81");
    expect(fold.className).toContain("ring-2");
    expect(screen.getByTestId("thread-update-fold-list-81")).toBeInTheDocument();
    expect(screen.getByTestId("thread-update-fold-item-82").className).toContain("ring-2");
    expect(screen.getByTestId("thread-update-fold-item-81").className).not.toContain("ring-2");
  });
});
