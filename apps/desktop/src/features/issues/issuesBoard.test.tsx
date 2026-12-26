// License: PolyForm-Noncommercial-1.0.0

import { readFileSync } from "node:fs";
import path from "node:path";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiError } from "@/api/client/errors.ts";
import type { OpenSecondApiClient } from "@/api/client.ts";
import type {
  AgentRow,
  IssuesBoardResponse,
  OpenSecondState,
  RoomRow,
  ThreadDetail,
  ThreadSummary,
  WorkAssignment,
  WorkItemDetail,
  WorkItemSummary,
} from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { contrastRatio } from "@/design-system/theme/colorMath.ts";
import { PALETTES } from "@/design-system/theme/palette.ts";
import { ChatRoomView } from "@/features/chat/ChatRoomView.tsx";
import { WorkspaceHeader } from "@/features/shell/WorkspaceHeader.tsx";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { useIssuesBoardStore } from "./issuesBoardStore.ts";

const AGENTS: AgentRow[] = [
  { id: "main", name: "Maya", principal: "Alex", room: 1, enabled: true, pendingApprovals: 0 },
  { id: "theo", name: "Theo", principal: "Alex", room: 11, enabled: true, pendingApprovals: 0 },
  { id: "elena", name: "Elena", principal: "Alex", room: 12, enabled: true, pendingApprovals: 0 },
  { id: "sam", name: "Sam", principal: "Alex", room: 13, enabled: true, pendingApprovals: 0 },
];

const ROOMS: RoomRow[] = [
  { id: 1, name: "Maya", unread: 0, needs: 0, busy: false, active: true, space: 1 },
  { id: 21, name: "issues", unread: 0, needs: 0, busy: false, active: true, space: 1, kind: "ongoing" },
];

const theo: WorkAssignment = {
  id: 1,
  principalKind: "agent",
  agentId: "theo",
  displayName: "Theo",
  role: "lead",
  assignedAt: "2026-12-26T09:00:00Z",
};

const elena: WorkAssignment = {
  id: 2,
  principalKind: "agent",
  agentId: "elena",
  displayName: "Elena",
  role: "reviewer",
  assignedAt: "2026-12-26T09:00:00Z",
};

const sam: WorkAssignment = {
  id: 3,
  principalKind: "agent",
  agentId: "sam",
  displayName: "Sam",
  role: "contributor",
  assignedAt: "2026-12-26T09:00:00Z",
};

function makeSummary(overrides: Partial<WorkItemSummary> = {}): WorkItemSummary {
  return {
    threadId: 419,
    key: "OS-419",
    workKind: "issue",
    stage: "in_review",
    childRequired: true,
    needsYou: false,
    needsDecision: false,
    blocked: false,
    buildTrackingEnabled: false,
    regressionFound: false,
    lead: theo,
    helpers: [elena],
    proofSummary: {
      requiredTotal: 0,
      requiredPassed: 0,
      requiredFailed: 0,
      requiredWaived: 0,
      childrenRequiredTotal: 1,
      childrenDone: 0,
      childrenCanceled: 0,
    },
    statusLine: "In review",
    ...overrides,
  };
}

function makeThreadSummary(id: number, title: string, wi: WorkItemSummary): ThreadSummary {
  return {
    id,
    handle: `thread-${id}`,
    title,
    channelId: 21,
    spaceId: 1,
    status: wi.stage === "done" ? "done" : wi.stage === "canceled" ? "canceled" : "working",
    statusLabel: wi.stage,
    statusSummary: wi.statusLine,
    surface: "room",
    threadGroup: wi.stage === "done" ? "done" : "active",
    threadState: wi.stage === "done" ? "done" : "working",
    activity: "idle",
    createdAt: "2026-12-20T10:00:00Z",
    updatedAt: "2026-12-26T10:00:00Z",
    workItem: wi,
  };
}

function makeDetail(id: number, title: string, wi: WorkItemDetail): ThreadDetail {
  return {
    ...makeThreadSummary(id, title, wi),
    workItemDetail: wi,
  };
}

function assertNoPr5Leaks(container: HTMLElement) {
  const text = container.textContent ?? "";
  expect(text).not.toMatch(/PR #\d+/i);
  expect(text).not.toMatch(/Confirmed by GitHub/i);
  expect(text).not.toMatch(/GitHub confirms/i);
  expect(text).not.toMatch(/Checks passed/i);
  expect(text).not.toMatch(/Checks failed/i);
  expect(text).not.toMatch(/merge queue/i);
  expect(text).not.toMatch(/Ready to merge/i);
  expect(text).not.toMatch(/In build \d+/i);
  expect(text).not.toMatch(/Not in a build yet/i);
}

beforeEach(() => {
  useIssuesBoardStore.setState({
    viewByRoom: {},
    panel: null,
    reportDialogOpen: false,
    boardCountsBySpace: {},
    boardRevision: 0,
  });
});

afterEach(() => {
  cleanup();
  localStorage.clear();
});

function buildFixtureClient() {
  const todoItem = makeSummary({ threadId: 433, key: "OS-433", stage: "todo", lead: sam, helpers: [] });
  const workingEmpty = makeSummary({
    threadId: 432,
    key: "OS-432",
    stage: "working",
    lead: sam,
    helpers: [],
    proofSummary: {
      requiredTotal: 0,
      requiredPassed: 0,
      requiredFailed: 0,
      requiredWaived: 0,
      childrenRequiredTotal: 0,
      childrenDone: 0,
      childrenCanceled: 0,
    },
  });
  const canceledWithLead = makeSummary({
    threadId: 411,
    key: "OS-411",
    stage: "working",
    needsDecision: true,
    needsDecisionReason: "all_required_children_canceled",
    lead: elena,
    helpers: [],
    proofSummary: {
      requiredTotal: 0,
      requiredPassed: 0,
      requiredFailed: 0,
      requiredWaived: 0,
      childrenRequiredTotal: 1,
      childrenDone: 0,
      childrenCanceled: 1,
    },
  });
  const canceledNoLead = makeSummary({
    threadId: 412,
    key: "OS-412",
    stage: "working",
    needsYou: true,
    needsDecision: true,
    needsDecisionReason: "all_required_children_canceled",
    lead: null,
    helpers: [],
    proofSummary: {
      requiredTotal: 0,
      requiredPassed: 0,
      requiredFailed: 0,
      requiredWaived: 0,
      childrenRequiredTotal: 1,
      childrenDone: 0,
      childrenCanceled: 1,
    },
  });
  const inReviewCode = makeSummary({
    threadId: 419,
    key: "OS-419",
    stage: "in_review",
    buildTrackingEnabled: true,
    buildLabel: "In build 10034",
    proofSummary: {
      requiredTotal: 1,
      requiredPassed: 0,
      requiredFailed: 0,
      requiredWaived: 0,
      childrenRequiredTotal: 2,
      childrenDone: 1,
      childrenCanceled: 0,
      nextMissingProof: "PR #212 merge pending",
    },
    statusLine: "In review",
  });
  const inReviewAccept = makeSummary({
    threadId: 424,
    key: "OS-424",
    stage: "in_review",
    needsYou: true,
    lead: elena,
    helpers: [],
    proofSummary: {
      requiredTotal: 1,
      requiredPassed: 0,
      requiredFailed: 0,
      requiredWaived: 0,
      childrenRequiredTotal: 0,
      childrenDone: 0,
      childrenCanceled: 0,
      nextMissingProof: "Waiting for owner acceptance",
    },
  });
  const doneManual = makeSummary({
    threadId: 402,
    key: "OS-402",
    stage: "done",
    closureKind: "manual",
    firstDoneAt: "2026-12-21T11:20:00Z",
    latestStatusEvent: { id: 1, kind: "manual_close", actor: { kind: "human", displayName: "Owner" }, at: "2026-12-21T11:20:00Z" },
  });
  const doneVerifiedReg = makeSummary({
    threadId: 398,
    key: "OS-398",
    stage: "done",
    closureKind: "verified",
    firstDoneAt: "2026-12-18T14:30:00Z",
    buildTrackingEnabled: true,
    buildLabel: "In build 10029",
    regressionFound: true,
    regressions: [
      {
        id: 9,
        kind: "regression_of",
        threadId: 433,
        key: "OS-433",
        title: "Receipts are doubled again",
        stage: "todo",
        createdAt: "2026-12-26T08:00:00Z",
      },
    ],
  });
  const olderDone = makeSummary({
    threadId: 361,
    key: "OS-361",
    stage: "done",
    closureKind: "manual",
    firstDoneAt: "2026-12-01T10:00:00Z",
    latestStatusEvent: { id: 2, kind: "manual_close", actor: { kind: "human", displayName: "Owner" }, at: "2026-12-01T10:00:00Z" },
  });
  const canceledOld = makeSummary({
    threadId: 368,
    key: "OS-368",
    stage: "canceled",
    latestStatusEvent: {
      id: 3,
      kind: "status_changed",
      toStatus: "canceled",
      actor: { kind: "human", displayName: "Owner" },
      at: "2026-12-08T10:00:00Z",
    },
  });

  const board: IssuesBoardResponse = {
    spaceId: 1,
    doneWindowDays: 14,
    needsYou: [canceledNoLead, inReviewAccept],
    columns: {
      backlog: [],
      todo: [todoItem],
      working: [workingEmpty, canceledWithLead, canceledNoLead],
      inReview: [inReviewCode, inReviewAccept],
      done: [doneManual, doneVerifiedReg],
    },
    canceledCount: 1,
    olderDoneCount: 1,
    syncSeq: 12,
  };

  const allThreads: ThreadSummary[] = [
    makeThreadSummary(433, "Receipts are doubled again", todoItem),
    makeThreadSummary(432, "Rename the support inbox", workingEmpty),
    makeThreadSummary(411, "Print labels from the app", canceledWithLead),
    makeThreadSummary(412, "Unowned labels", canceledNoLead),
    makeThreadSummary(419, "Push alerts stop overnight on iPhone", inReviewCode),
    makeThreadSummary(424, "Empty screens for new Spaces", inReviewAccept),
    makeThreadSummary(402, "Clean up old test accounts", doneManual),
    makeThreadSummary(398, "Customers get two receipts", doneVerifiedReg),
    makeThreadSummary(361, "Old logo on receipts", olderDone),
    makeThreadSummary(368, "Print two labels per order", canceledOld),
  ];

  const detailsById: Record<number, ThreadDetail> = {
    419: makeDetail(419, "Push alerts stop overnight on iPhone", {
      ...inReviewCode,
      children: [
        {
          threadId: 1001,
          key: "OS-1001",
          title: "Test on four iPhones",
          stage: "done",
          childRequired: true,
          lead: sam,
          dependsOnChildIds: [],
          proofChecks: [{ id: 1, kind: "artifact_attached", label: "Test report", required: true, status: "passed" }],
        },
        {
          threadId: 1002,
          key: "OS-1002",
          title: "Refresh the push token nightly",
          stage: "in_review",
          childRequired: true,
          lead: theo,
          dependsOnChildIds: [],
          proofChecks: [{ id: 2, kind: "pr_merged", label: "PR #212", required: true, status: "pending" }],
        },
        {
          threadId: 1003,
          key: "OS-1003",
          title: "Confirm delivery after deploy",
          stage: "todo",
          childRequired: true,
          lead: elena,
          dependsOnChildIds: [1002],
          proofChecks: [],
        },
      ],
      proofChecks: [{ id: 2, kind: "pr_merged", label: "PR #212", required: true, status: "pending" }],
      evidence: [],
      regressionLinks: [],
      statusHistory: [],
    }),
    424: makeDetail(424, "Empty screens for new Spaces", {
      ...inReviewAccept,
      children: [],
      proofChecks: [{ id: 9, kind: "owner_accepted", label: "Accepted by you", required: true, status: "pending" }],
      evidence: [],
      regressionLinks: [],
      statusHistory: [],
    }),
    432: makeDetail(432, "Rename the support inbox", {
      ...workingEmpty,
      children: [],
      proofChecks: [],
      evidence: [],
      regressionLinks: [],
      statusHistory: [],
    }),
    411: makeDetail(411, "Print labels from the app", {
      ...canceledWithLead,
      children: [
        {
          threadId: 901,
          key: "OS-901",
          title: "Design the label",
          stage: "canceled",
          childRequired: true,
          lead: elena,
          dependsOnChildIds: [],
        },
      ],
      proofChecks: [],
      evidence: [],
      regressionLinks: [],
      statusHistory: [],
    }),
    412: makeDetail(412, "Unowned labels", {
      ...canceledNoLead,
      children: [
        {
          threadId: 902,
          key: "OS-902",
          title: "Design the label",
          stage: "canceled",
          childRequired: true,
          lead: elena,
          dependsOnChildIds: [],
        },
      ],
      proofChecks: [],
      evidence: [],
      regressionLinks: [],
      statusHistory: [],
    }),
    398: makeDetail(398, "Customers get two receipts", {
      ...doneVerifiedReg,
      children: [],
      proofChecks: [],
      evidence: [],
      regressionLinks: doneVerifiedReg.regressions ?? [],
      statusHistory: [],
    }),
    433: makeDetail(433, "Receipts are doubled again", {
      ...todoItem,
      regressionOf: {
        id: 9,
        kind: "regression_of",
        threadId: 398,
        key: "OS-398",
        title: "Customers get two receipts",
        stage: "done",
        createdAt: "2026-12-26T08:00:00Z",
      },
      children: [],
      proofChecks: [],
      evidence: [],
      regressionLinks: [],
      statusHistory: [],
    }),
  };

  const accept = vi.fn(() =>
    Promise.resolve({
      check: { id: 9, kind: "owner_accepted" as const, label: "Accepted by you", required: true, status: "passed" as const },
      evidence: {
        id: 1,
        kind: "approval" as const,
        externalUri: "internal:accept",
        state: "passed" as const,
        trustLevel: "verified_human" as const,
        sourcePlugin: "kernel",
        observedAt: "2026-12-26T16:00:00Z",
        updatedAt: "2026-12-26T16:00:00Z",
      },
      workItem: { ...detailsById[424]!.workItemDetail!, stage: "done" as const, closureKind: "verified" as const },
    }),
  );

  const transitionStage = vi.fn((_id: number, req: { stage: string; manualClose?: boolean; reason?: string }) =>
    Promise.resolve({
      workItem: {
        ...detailsById[432]!.workItemDetail!,
        stage: req.stage as WorkItemDetail["stage"],
        closureKind: req.manualClose ? ("manual" as const) : null,
      },
    }),
  );

  const updateCheck = vi.fn(() => Promise.resolve({ workItem: detailsById[419]!.workItemDetail! }));
  const createThread = vi.fn(() => Promise.resolve({ id: 999 }));
  const getThread = vi.fn((id: number) => Promise.resolve(detailsById[id]!));
  const getBoard = vi.fn(() => Promise.resolve(board));
  const listThreads = vi.fn(() => Promise.resolve({ threads: allThreads }));
  const listTasks = vi.fn(() => Promise.resolve([]));

  const client = {
    getBoard,
    getThread,
    accept,
    transitionStage,
    createThread,
    listThreads,
    listTasks,
    refreshRoomState: vi.fn(() => Promise.resolve(undefined)),
    ensureIssuesChannel: vi.fn(() => Promise.resolve({ created: false, room: 21 })),
    workItems: {
      getBoard,
      getThread,
      accept,
      transitionStage,
      upsertAssignment: vi.fn(),
      removeAssignment: vi.fn(),
      addCheck: vi.fn(),
      updateCheck,
      deleteCheck: vi.fn(),
      addRelation: vi.fn(),
      removeRelation: vi.fn(),
      revertBeforeShip: vi.fn(),
      linkPr: vi.fn(),
      recordBuildProvenance: vi.fn(),
    },
    trackIssue: vi.fn(() => Promise.resolve({ ok: true, key: "OS-500", room: 500, task: 500 })),
    sendThreadMessage: vi.fn(() => Promise.resolve({ ok: true })),
  } as unknown as OpenSecondApiClient;

  return { client, accept, transitionStage, updateCheck, createThread, getThread, getBoard, listThreads, listTasks, detailsById, board };
}

function renderIssuesRoom(client: OpenSecondApiClient) {
  const store = createWorkspaceStore();
  const serverState: OpenSecondState = {
    room: 21,
    rooms: ROOMS,
    agents: AGENTS,
    issues: [],
    approvals: [],
    chat: [],
    on: true,
    busy: false,
    emberName: { name: "Maya", custom: false },
  } as unknown as OpenSecondState;

  store.setState({
    activeRoom: 21,
    route: { kind: "room", roomId: 21 },
    state: serverState,
    spaces: [{ id: 1, name: "Product Studio", kind: "shared" } as never],
    activeSpaceId: 1,
    connectionMode: "live",
    getClient: () => client,
    refreshRoomState: () => Promise.resolve(undefined),
  });

  return render(
    <ThemeProvider>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>
          <div className="flex h-screen flex-col">
            <WorkspaceHeader isMac={false} />
            <ChatRoomView roomId={21} isMac={false} onOpenExternal={() => undefined} />
          </div>
        </WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
}

describe("Desktop Issues PR 5 Board, Finish-Line Panel & Older Issues", () => {
  it("opens # issues on Board by default with 4 real-count columns, no Backlog, no dragging, and switches to Chat", async () => {
    const { client } = buildFixtureClient();
    const { container } = renderIssuesRoom(client);

    await waitFor(() => expect(screen.getByTestId("issues-board-view")).toBeInTheDocument());
    await waitFor(() => expect(screen.getByTestId("issues-column-count-working")).toHaveTextContent("3"));

    expect(screen.getByTestId("issues-column-count-todo")).toHaveTextContent("1");
    expect(screen.getByTestId("issues-column-count-in_review")).toHaveTextContent("2");
    expect(screen.getByTestId("issues-column-count-done")).toHaveTextContent("2");
    expect(screen.queryByText(/Backlog/i)).not.toBeInTheDocument();
    expect(screen.getByTestId("issues-header-needs-count")).toHaveTextContent("2 need you");
    expect(screen.getByTestId("issues-report-button")).toBeInTheDocument();

    // No drag handles or draggable cards anywhere
    expect(container.querySelectorAll("[draggable='true']")).toHaveLength(0);

    // Code waiting in In review shows "Merge not confirmed", zero PR/CI/GitHub/build labels
    expect(screen.getByTestId("issue-board-card-419")).toHaveTextContent("Merge not confirmed");
    expect(screen.getByTestId("issue-board-card-398")).toHaveTextContent("Regression found");
    assertNoPr5Leaks(container);

    // Toggle to Chat and back to Board
    fireEvent.click(screen.getByTestId("issues-view-chat"));
    await waitFor(() => expect(screen.queryByTestId("issues-board-view")).not.toBeInTheDocument());
    fireEvent.click(screen.getByTestId("issues-view-board"));
    await waitFor(() => expect(screen.getByTestId("issues-board-view")).toBeInTheDocument());
  });

  it("opens finish-line panel with connectors ONLY on explicit dependsOnChildIds and enforces PR 5 redaction", async () => {
    const { client } = buildFixtureClient();
    const { container } = renderIssuesRoom(client);

    await waitFor(() => expect(screen.getByTestId("issue-board-card-419")).toBeInTheDocument());
    fireEvent.click(screen.getByTestId("issue-board-card-419"));

    await waitFor(() => expect(screen.getByTestId("issue-detail-panel")).toBeInTheDocument());
    await waitFor(() => expect(screen.getByTestId("issue-part-1002")).toBeInTheDocument());

    // 1001 and 1002 are independent -> NO connector; 1003 waits for 1002 -> connector present
    expect(screen.queryByTestId("issue-part-connector-1001")).not.toBeInTheDocument();
    expect(screen.getByTestId("issue-part-connector-1002")).toBeInTheDocument();
    expect(screen.getByTestId("issue-detail-panel")).toHaveTextContent("Merge not confirmed");
    expect(screen.getByTestId("issue-stage-bar")).toHaveAttribute("data-tone", "active");
    assertNoPr5Leaks(container);
  });

  it("handles Accept, Ask for changes, Close by hand, all-children-canceled, regression navigation, and 409 refusal toast", async () => {
    const { client, accept, transitionStage } = buildFixtureClient();
    renderIssuesRoom(client);

    // Accept
    await waitFor(() => expect(screen.getByTestId("issue-board-card-424")).toBeInTheDocument());
    fireEvent.click(screen.getByTestId("issue-board-card-424"));
    await waitFor(() => expect(screen.getByTestId("issue-amber-btn-accept")).toBeInTheDocument());
    fireEvent.click(screen.getByTestId("issue-amber-btn-accept"));
    await waitFor(() => expect(accept).toHaveBeenCalledWith(424, {}));

    // Close by hand (non-blank reason required)
    fireEvent.click(screen.getByTestId("issue-board-card-432"));
    await waitFor(() => expect(screen.getByTestId("issue-close-by-hand-btn")).toBeInTheDocument());
    fireEvent.click(screen.getByTestId("issue-close-by-hand-btn"));
    await waitFor(() =>
      expect(transitionStage).toHaveBeenCalledWith(432, {
        stage: "done",
        manualClose: true,
        reason: "Closed by hand",
      }),
    );

    // All children canceled WITH lead -> no amber buttons
    fireEvent.click(screen.getByTestId("issue-board-card-411"));
    await waitFor(() => expect(screen.getByTestId("issue-finish-row")).toHaveTextContent("Waiting for Elena"));
    expect(screen.queryByTestId("issue-amber-box")).not.toBeInTheDocument();

    // All children canceled WITHOUT lead -> equal-weight Cancel issue & Add work
    fireEvent.click(screen.getByTestId("issue-board-card-412"));
    await waitFor(() => expect(screen.getByTestId("issue-amber-box")).toHaveAttribute("data-kind", "all_canceled_no_lead"));
    expect(screen.getByTestId("issue-amber-btn-cancel-issue")).toHaveTextContent("Cancel issue");
    expect(screen.getByTestId("issue-amber-btn-add-work")).toHaveTextContent("Add work");

    // Regression chip navigates from OS-398 to OS-433
    fireEvent.click(screen.getByTestId("issue-board-card-398"));
    await waitFor(() => expect(screen.getByTestId("issue-regression-chip")).toHaveTextContent("Regression found: OS-433"));
    expect(screen.getByTestId("issue-stage-bar")).toHaveAttribute("data-tone", "verified_done");
    fireEvent.click(screen.getByTestId("issue-regression-chip"));
    await waitFor(() => expect(screen.getByTestId("issue-regression-chip")).toHaveTextContent("Regression of OS-398"));

    // 409 refusal surfaces toast cleanly
    transitionStage.mockRejectedValueOnce(new ApiError(409, "unmet required checks prevent moving to done", undefined, "unmet_checks"));
    fireEvent.click(screen.getByTestId("issue-board-card-432"));
    await waitFor(() => expect(screen.getByTestId("issue-close-by-hand-btn")).toBeInTheDocument());
    act(() => {
      fireEvent.click(screen.getByTestId("issue-close-by-hand-btn"));
    });
    await waitFor(() => expect(screen.getByText("Blocked by proof rules")).toBeInTheDocument());
  });

  it("renders PR 6 verified GitHub captions, failed CI styling, PR 7 build chips, and zero chip wrapper DOM when untracked", async () => {
    const fixture = buildFixtureClient();
    const { client, detailsById, board } = fixture;

    // Verified merged Done issue with build tracking enabled
    const shippedDone = makeSummary({
      threadId: 601,
      key: "OS-601",
      stage: "done",
      closureKind: "verified",
      firstDoneAt: "2026-12-26T10:00:00Z",
      buildTrackingEnabled: true,
      buildLabel: "In build 10034",
      shippedLabel: "In build 10034",
      statusLine: "PR #212 merged · In build 10034",
    });
    // Tracked Done issue not in a build yet
    const pendingBuildDone = makeSummary({
      threadId: 602,
      key: "OS-602",
      stage: "done",
      closureKind: "verified",
      firstDoneAt: "2026-12-26T10:00:00Z",
      buildTrackingEnabled: true,
      buildLabel: "Not in a build yet",
      shippedLabel: null,
      statusLine: "Done",
    });
    // Failed CI In Review issue
    const failedCiItem = makeSummary({
      threadId: 603,
      key: "OS-603",
      stage: "in_review",
      proofSummary: {
        requiredTotal: 1,
        requiredPassed: 0,
        requiredFailed: 1,
        requiredWaived: 0,
        childrenRequiredTotal: 0,
        childrenDone: 0,
        childrenCanceled: 0,
        nextMissingProof: "Checks failed, 2 of 7",
      },
      statusLine: "PR #88 · Checks failed, 2 of 7",
    });
    // Non-code Done issue with buildTrackingEnabled === false (zero wrapper DOM!)
    const untrackedDone = makeSummary({
      threadId: 604,
      key: "OS-604",
      stage: "done",
      closureKind: "verified",
      buildTrackingEnabled: false,
      buildLabel: null,
      shippedLabel: null,
      statusLine: "Done",
    });

    board.columns.inReview.push(failedCiItem);
    board.columns.done.push(shippedDone, pendingBuildDone, untrackedDone);

    detailsById[601] = makeDetail(601, "Shipped push fix", {
      ...shippedDone,
      children: [],
      proofChecks: [],
      evidence: [
        {
          id: 501,
          kind: "pr",
          externalUri: "https://github.com/acme/app/pull/212",
          externalId: "github:acme/app#212",
          state: "merged",
          trustLevel: "verified_external",
          sourcePlugin: "jisr",
          observedAt: "2026-12-26T10:00:00Z",
          updatedAt: "2026-12-26T10:00:00Z",
          pr: { repo: "acme/app", number: 212, mergeState: "merged", confirmedBy: "github" },
        },
      ],
      regressionLinks: [],
      statusHistory: [],
    });
    detailsById[602] = makeDetail(602, "Pending build fix", {
      ...pendingBuildDone,
      children: [],
      proofChecks: [],
      evidence: [],
      regressionLinks: [],
      statusHistory: [],
    });
    detailsById[603] = makeDetail(603, "Broken CI PR", {
      ...failedCiItem,
      children: [],
      proofChecks: [],
      evidence: [
        {
          id: 502,
          kind: "pr",
          externalUri: "https://github.com/acme/app/pull/88",
          externalId: "github:acme/app#88",
          state: "open",
          trustLevel: "verified_external",
          sourcePlugin: "jisr",
          observedAt: "2026-12-26T10:00:00Z",
          updatedAt: "2026-12-26T10:00:00Z",
          pr: { repo: "acme/app", number: 88, mergeState: "checks_failed", confirmedBy: "github" },
        },
        {
          id: 503,
          kind: "ci_suite",
          externalUri: "https://github.com/acme/app/pull/88/checks",
          externalId: "github:acme/app#88",
          state: "failed",
          trustLevel: "verified_external",
          sourcePlugin: "jisr",
          observedAt: "2026-12-26T10:00:00Z",
          updatedAt: "2026-12-26T10:00:00Z",
          ci: { repo: "acme/app", headSha: "abc", passedCount: 5, failedCount: 2, pendingCount: 0, totalCount: 7 },
        },
      ],
      regressionLinks: [],
      statusHistory: [],
    });
    detailsById[604] = makeDetail(604, "Untracked non-code issue", {
      ...untrackedDone,
      children: [],
      proofChecks: [],
      evidence: [],
      regressionLinks: [],
      statusHistory: [],
    });

    renderIssuesRoom(client);

    // Board corners: shipped build wins on 601, regression wins on 398, pending build stays OS-602 on card
    await waitFor(() => expect(screen.getByTestId("issue-card-corner-601")).toHaveTextContent("In build 10034"));
    expect(screen.getByTestId("issue-card-corner-601")).toHaveAttribute("data-corner-kind", "build");
    expect(screen.getByTestId("issue-card-corner-398")).toHaveTextContent("Regression found");
    expect(screen.getByTestId("issue-card-corner-398")).toHaveAttribute("data-corner-kind", "regression");
    expect(screen.getByTestId("issue-card-corner-602")).toHaveTextContent("OS-602");
    expect(screen.getByTestId("issue-board-card-603")).toHaveTextContent("Checks failed, 2 of 7");

    // Detail 601: Confirmed by GitHub + In build 10034 chip
    fireEvent.click(screen.getByTestId("issue-board-card-601"));
    await waitFor(() => expect(screen.getByTestId("issue-build-chip")).toHaveTextContent("In build 10034"));
    expect(screen.getByTestId("issue-build-chip")).toHaveAttribute("data-shipped", "true");
    expect(screen.getByTestId("issue-parent-github-caption")).toHaveTextContent("Confirmed by GitHub");

    // Detail 602: Not in a build yet chip
    fireEvent.click(screen.getByTestId("issue-board-card-602"));
    await waitFor(() => expect(screen.getByTestId("issue-build-chip")).toHaveTextContent("Not in a build yet"));
    expect(screen.getByTestId("issue-build-chip")).toHaveAttribute("data-shipped", "false");

    // Detail 603: GitHub confirms these + bad glyph + no build chip
    fireEvent.click(screen.getByTestId("issue-board-card-603"));
    await waitFor(() => expect(screen.getByTestId("issue-parent-github-caption")).toHaveTextContent("GitHub confirms these"));
    expect(screen.getByTestId("issue-detail-panel").querySelector("[data-glyph='bad']")).not.toBeNull();
    expect(screen.queryByTestId("issue-build-chip")).not.toBeInTheDocument();

    // Detail 604: ZERO chip wrapper DOM when buildTrackingEnabled === false and no regression
    fireEvent.click(screen.getByTestId("issue-board-card-604"));
    await waitFor(() => expect(screen.getByTestId("issue-detail-panel")).toHaveTextContent("OS-604"));
    expect(screen.queryByTestId("issue-detail-chips")).not.toBeInTheDocument();
    expect(screen.queryByTestId("issue-build-chip")).not.toBeInTheDocument();
    expect(screen.queryByTestId("issue-parent-github-caption")).not.toBeInTheDocument();
  });

  it("opens OlderIssuesPanel from Done showing older Done and cancelled pre-search, then searches all issues", async () => {
    const { client } = buildFixtureClient();
    renderIssuesRoom(client);

    await waitFor(() => expect(screen.getByTestId("issues-find-older-btn")).toBeInTheDocument());
    fireEvent.click(screen.getByTestId("issues-find-older-btn"));

    await waitFor(() => expect(screen.getByTestId("older-issues-panel")).toBeInTheDocument());
    await waitFor(() => {
      const results = screen.getByTestId("older-issues-results");
      expect(within(results).getByTestId("older-issue-row-361")).toBeInTheDocument();
      expect(within(results).getByTestId("older-issue-row-368")).toBeInTheDocument();
      expect(within(results).queryByTestId("older-issue-row-419")).not.toBeInTheDocument();
    });

    fireEvent.change(screen.getByTestId("older-issues-search"), { target: { value: "Push alerts" } });
    await waitFor(() => {
      const results = screen.getByTestId("older-issues-results");
      expect(within(results).getByTestId("older-issue-row-419")).toBeInTheDocument();
    });
  });

  it("waives child checks on part.threadId (reloading parent), renders and waives parent checks, and skips transitionStage on working Add work", async () => {
    const fixture = buildFixtureClient();
    const { client, updateCheck, getThread, createThread, transitionStage, detailsById } = fixture;
    // Give OS-419 a waivable child check on 1002 and a waivable parent custom check
    const orig419 = detailsById[419]!.workItemDetail!;
    detailsById[419] = makeDetail(419, "Push alerts stop overnight on iPhone", {
      ...orig419,
      proofChecks: [{ id: 88, kind: "custom", label: "Runbook updated", required: true, status: "pending" }],
      children: orig419.children.map((c) =>
        c.threadId === 1002
          ? {
              ...c,
              proofChecks: [
                ...(c.proofChecks ?? []),
                { id: 77, kind: "artifact_attached", label: "Nightly log", required: true, status: "pending" },
              ],
            }
          : c,
      ),
    });
    // Make OS-412 stage "working" with all_required_children_canceled and no lead
    detailsById[412] = makeDetail(412, "Fix label margin", {
      ...detailsById[412]!.workItemDetail!,
      stage: "working",
      needsDecision: true,
      needsDecisionReason: "all_required_children_canceled",
      lead: null,
    });

    updateCheck.mockResolvedValueOnce({
      workItem: { ...orig419, threadId: 1002, key: "OS-1002" },
    });

    renderIssuesRoom(client);

    await waitFor(() => expect(screen.getByTestId("issue-board-card-419")).toBeInTheDocument());
    fireEvent.click(screen.getByTestId("issue-board-card-419"));

    // Waive child check 77 on part 1002 -> must target 1002 and reload parent 419
    await waitFor(() => expect(screen.getByTestId("issue-waive-check-1002-77")).toBeInTheDocument());
    fireEvent.click(screen.getByTestId("issue-waive-check-1002-77"));
    fireEvent.change(screen.getByPlaceholderText("Why skip this check?"), { target: { value: "Verified manually" } });
    getThread.mockClear();
    fireEvent.click(screen.getByRole("button", { name: "Skip check" }));
    await waitFor(() => expect(updateCheck).toHaveBeenCalledWith(1002, 77, { status: "waived", waiveReason: "Verified manually" }));
    await waitFor(() => expect(getThread).toHaveBeenCalledWith(419));
    // Must NOT have replaced parent title/key with OS-1002
    expect(screen.getByTestId("issue-detail-panel")).toHaveTextContent("OS-419");

    // Parent proof row renders and waives against parent threadId 419
    await waitFor(() => expect(screen.getByTestId("issue-parent-proof-rows")).toHaveTextContent("Runbook updated"));
    fireEvent.click(screen.getByTestId("issue-waive-check-419-88"));
    fireEvent.change(screen.getByPlaceholderText("Why skip this check?"), { target: { value: "Not needed" } });
    fireEvent.click(screen.getByRole("button", { name: "Skip check" }));
    await waitFor(() => expect(updateCheck).toHaveBeenCalledWith(419, 88, { status: "waived", waiveReason: "Not needed" }));

    // Add work on already-working OS-412 skips transitionStage("working")
    fireEvent.click(screen.getByTestId("issue-board-card-412"));
    await waitFor(() => expect(screen.getByTestId("issue-amber-btn-add-work")).toBeInTheDocument());
    fireEvent.click(screen.getByTestId("issue-amber-btn-add-work"));
    fireEvent.change(screen.getByTestId("issue-add-work-input"), { target: { value: "Adjust margin CSS" } });
    transitionStage.mockClear();
    getThread.mockClear();
    fireEvent.click(screen.getByRole("button", { name: "Add part" }));
    await waitFor(() => expect(createThread).toHaveBeenCalledWith({ channelId: 21, parentThreadId: 412, title: "Adjust margin CSS" }));
    await waitFor(() => expect(getThread).toHaveBeenCalledWith(412));
    expect(transitionStage).not.toHaveBeenCalled();
  });

  it("debounces OlderIssuesPanel fetches and excludes fallback tasks without threadRoom or recent Done pre-search", async () => {
    const { client, listThreads, listTasks } = buildFixtureClient();
    listThreads.mockResolvedValue({ threads: [] });
    listTasks.mockResolvedValue([
      {
        id: 111,
        key: "OS-111",
        title: "Missing room task",
        threadRoom: null,
        priority: 2,
        today: false,
        updated: "2020-01-01T00:00:00Z",
        doneAt: "2020-01-01T00:00:00Z",
        status: "done",
        owner: "assistant",
        spaceId: 1,
      },
      {
        id: 112,
        key: "OS-112",
        title: "Recent done task",
        threadRoom: 912,
        priority: 2,
        today: false,
        updated: new Date().toISOString(),
        doneAt: new Date().toISOString(),
        status: "done",
        owner: "assistant",
        spaceId: 1,
      },
      {
        id: 113,
        key: "OS-113",
        title: "Old done task",
        threadRoom: 913,
        priority: 2,
        today: false,
        updated: "2020-01-01T00:00:00Z",
        doneAt: "2020-01-01T00:00:00Z",
        status: "done",
        owner: "assistant",
        spaceId: 1,
      },
    ] as never);

    renderIssuesRoom(client);
    await waitFor(() => expect(screen.getByTestId("issues-find-older-btn")).toBeInTheDocument());
    fireEvent.click(screen.getByTestId("issues-find-older-btn"));

    await waitFor(() => expect(screen.getByTestId("older-issue-row-913")).toBeInTheDocument());
    expect(screen.queryByTestId("older-issue-row-111")).not.toBeInTheDocument();
    expect(screen.queryByTestId("older-issue-row-912")).not.toBeInTheDocument();

    listTasks.mockClear();
    const input = screen.getByTestId("older-issues-search");
    fireEvent.change(input, { target: { value: "a" } });
    fireEvent.change(input, { target: { value: "ab" } });
    fireEvent.change(input, { target: { value: "abc" } });
    expect(listTasks).not.toHaveBeenCalled();

    await waitFor(() => expect(listTasks).toHaveBeenCalledTimes(1), { timeout: 1000 });
    expect(listTasks).toHaveBeenCalledWith(expect.objectContaining({ q: "abc" }));
  });

  it("ignores stale out-of-order Space board fetches and thread detail responses", async () => {
    const { client, getBoard, getThread, board, detailsById } = buildFixtureClient();
    useIssuesBoardStore.setState({ boardCountsBySpace: {} });

    let resolveSpace1!: (val: IssuesBoardResponse) => void;
    let resolveSpace2!: (val: IssuesBoardResponse) => void;
    getBoard.mockImplementation((opts?: { spaceId?: number }) => {
      if (opts?.spaceId === 1) {
        return new Promise((resolve) => {
          resolveSpace1 = resolve;
        });
      }
      return new Promise((resolve) => {
        resolveSpace2 = resolve;
      });
    });

    const store = createWorkspaceStore();
    store.setState({
      activeRoom: 21,
      route: { kind: "room", roomId: 21 },
      state: {
        room: 21,
        rooms: ROOMS,
        agents: AGENTS,
        issues: [],
        approvals: [],
        chat: [],
        on: true,
        busy: false,
        emberName: { name: "Maya", custom: false },
      } as unknown as OpenSecondState,
      spaces: [{ id: 1, name: "Space One", kind: "shared" } as never, { id: 2, name: "Space Two", kind: "shared" } as never],
      activeSpaceId: 1,
      activeUrl: "http://test",
      connectionMode: "live",
      getClient: () => client,
      refreshRoomState: () => Promise.resolve(undefined),
    });

    render(
      <ThemeProvider>
        <ToastProvider>
          <WorkspaceStoreProvider value={store}>
            <ChatRoomView roomId={21} isMac={false} onOpenExternal={() => undefined} />
          </WorkspaceStoreProvider>
        </ToastProvider>
      </ThemeProvider>,
    );

    await waitFor(() => expect(getBoard).toHaveBeenCalledTimes(1));

    act(() => {
      store.setState({ activeSpaceId: 2 });
    });
    await waitFor(() => expect(getBoard).toHaveBeenCalledTimes(2));

    const space2Board: IssuesBoardResponse = {
      spaceId: 2,
      doneWindowDays: 14,
      needsYou: [],
      columns: { backlog: [], todo: [], working: [], inReview: [], done: [] },
      olderDoneCount: 0,
      canceledCount: 0,
      syncSeq: 2,
    };
    await act(async () => {
      resolveSpace2(space2Board);
      await Promise.resolve();
    });
    await waitFor(() => expect(screen.getByTestId("issues-column-count-working")).toHaveTextContent("0"));
    expect(useIssuesBoardStore.getState().boardCountsBySpace["http://test:2"]).toEqual({ needsCount: 0, openCount: 0 });

    // Stale Space 1 resolves AFTER Space 2 -> must NOT overwrite board or Space 2 counts
    await act(async () => {
      resolveSpace1(board);
      await Promise.resolve();
    });
    expect(screen.getByTestId("issues-column-count-working")).toHaveTextContent("0");
    expect(useIssuesBoardStore.getState().boardCountsBySpace["http://test:2"]).toEqual({ needsCount: 0, openCount: 0 });
    expect(useIssuesBoardStore.getState().boardCountsBySpace["http://test:1"]).toBeUndefined();

    // Out-of-order IssueDetailPanel getThread race
    let resolve419!: (val: ThreadDetail) => void;
    let resolve424!: (val: ThreadDetail) => void;
    getThread.mockImplementation((id: number) => {
      if (id === 419) {
        return new Promise((resolve) => {
          resolve419 = resolve;
        });
      }
      return new Promise((resolve) => {
        resolve424 = resolve;
      });
    });

    act(() => {
      useIssuesBoardStore.getState().openIssuePanel(419);
    });
    await waitFor(() => expect(getThread).toHaveBeenCalledWith(419));
    act(() => {
      useIssuesBoardStore.getState().openIssuePanel(424);
    });
    await waitFor(() => expect(getThread).toHaveBeenCalledWith(424));

    await act(async () => {
      resolve424(detailsById[424]!);
      await Promise.resolve();
    });
    await waitFor(() => expect(screen.getByTestId("issue-detail-panel")).toHaveTextContent("OS-424"));

    await act(async () => {
      resolve419(detailsById[419]!);
      await Promise.resolve();
    });
    expect(screen.getByTestId("issue-detail-panel")).toHaveTextContent("OS-424");
    expect(screen.getByTestId("issue-detail-panel")).not.toHaveTextContent("OS-419");
  });

  it("styles .iss-sun-btn with --eh-sun and --eh-sun-ink matching Doop C37X2i8KBN with >= 4.5:1 contrast", () => {
    const css = readFileSync(path.resolve(import.meta.dirname, "issuesBoard.css"), "utf8");
    const blockMatch = css.match(/\.iss-sun-btn\s*\{([^}]*)\}/);
    expect(blockMatch).not.toBeNull();
    const block = blockMatch![1]!;
    expect(block).toContain("background: var(--eh-sun)");
    expect(block).toContain("color: var(--eh-sun-ink)");
    expect(block).not.toContain("var(--eh-ring-needs)");
    expect(block).not.toMatch(/#1b1712/i);

    expect(PALETTES.light.sun).toBe("#FFB84D");
    expect(contrastRatio(PALETTES.light.sunInk, PALETTES.light.sun)).toBeGreaterThanOrEqual(4.5);
    expect(contrastRatio(PALETTES.dark.sunInk, PALETTES.dark.sun)).toBeGreaterThanOrEqual(4.5);
  });
});
