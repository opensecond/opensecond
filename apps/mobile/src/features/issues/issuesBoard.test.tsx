// License: PolyForm-Noncommercial-1.0.0

import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Issue, IssuesBoardResponse, ThreadDetail, ThreadSummary, WorkAssignment, WorkItemDetail, WorkItemSummary } from "@/api";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

type Props = { children?: ReactNode; testID?: string; onPress?: () => void } & Record<string, unknown>;
const pressMap = new Map<string, () => void>();
let mockStateMap: {
  boardRes: IssuesBoardResponse | null;
  detailById: Record<number, ThreadDetail>;
  threads: ThreadSummary[];
  searchQuery: string;
} = { boardRes: null, detailById: {}, threads: [], searchQuery: "" };

const mockMutations = {
  accept: { mutate: vi.fn(), mutateAsync: vi.fn(), isPending: false },
  transitionStage: { mutate: vi.fn(), mutateAsync: vi.fn(), isPending: false },
  upsertAssignment: { mutate: vi.fn(), isPending: false },
  removeAssignment: { mutate: vi.fn(), isPending: false },
  addCheck: { mutate: vi.fn(), isPending: false },
  updateCheck: { mutate: vi.fn(), isPending: false },
  deleteCheck: { mutate: vi.fn(), isPending: false },
  addRelation: { mutate: vi.fn(), isPending: false },
  removeRelation: { mutate: vi.fn(), isPending: false },
  addWork: { mutate: vi.fn(), isPending: false },
  busy: false,
  invalidateAll: vi.fn(),
};

const capturedMutations: {
  mutationFn: (vars: unknown) => Promise<unknown>;
  onSuccess?: (res: unknown, vars: unknown) => void;
}[] = [];
const mockInvalidateQueries = vi.fn(() => Promise.resolve());

vi.mock("react-native", () => ({
  StyleSheet: { create: <T,>(s: T) => s },
  Alert: { alert: vi.fn() },
  RefreshControl: () => null,
  ScrollView: ({ children, testID }: Props) => <div data-testid={testID}>{children}</div>,
  View: ({ children, testID, accessibilityLabel }: Props) => (
    <div data-testid={testID} aria-label={typeof accessibilityLabel === "string" ? accessibilityLabel : undefined}>
      {children}
    </div>
  ),
  TextInput: ({ testID, placeholder }: Props) => <input data-testid={testID} placeholder={String(placeholder ?? "")} />,
  Pressable: ({ children, testID, onPress }: Props) => {
    if (testID && onPress) pressMap.set(testID, onPress);
    const body = typeof children === "function" ? (children as (s: { pressed: boolean }) => ReactNode)({ pressed: false }) : children;
    return <button data-testid={testID}>{body}</button>;
  },
}));

vi.mock("react-native-keyboard-controller", () => ({
  KeyboardStickyView: ({ children }: Props) => <div>{children}</div>,
}));

vi.mock("react-native-safe-area-context", () => ({
  useSafeAreaInsets: () => ({ top: 44, bottom: 34, left: 0, right: 0 }),
}));

vi.mock("react-native-svg", () => ({
  default: ({ children, testID }: Props) => <svg data-testid={testID}>{children}</svg>,
  Circle: () => <circle />,
  Path: () => <path />,
}));

vi.mock("@tanstack/react-query", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@tanstack/react-query")>();
  return {
    ...actual,
    useQueryClient: () => ({ invalidateQueries: mockInvalidateQueries }),
    useQuery: ({ queryKey }: { queryKey: readonly unknown[] }) => {
      const key0 = queryKey[0];
      if (key0 === "issuesBoard") {
        return {
          data: mockStateMap.boardRes ? { boardRes: mockStateMap.boardRes, threads: mockStateMap.threads } : undefined,
          isLoading: false,
          isFetching: false,
          refetch: vi.fn(),
        };
      }
      if (key0 === "workItemDetail") {
        const id = Number(queryKey[1]);
        return {
          data: mockStateMap.detailById[id],
          isLoading: false,
          isError: false,
          error: null,
          refetch: vi.fn(),
        };
      }
      return {
        data: { threads: mockStateMap.threads, tasks: [] as Issue[] },
        isLoading: false,
      };
    },
    useMutation: (opts: { mutationFn: (vars: unknown) => Promise<unknown>; onSuccess?: (res: unknown, vars: unknown) => void }) => {
      capturedMutations.push(opts);
      return { ...opts, mutate: vi.fn(), mutateAsync: vi.fn(), isPending: false };
    },
  };
});

vi.mock("@/services", () => ({
  api: {
    workItems: {
      getBoard: vi.fn(),
      getThread: vi.fn(() => Promise.resolve({ id: 419 })),
      accept: vi.fn(),
      transitionStage: vi.fn(() => Promise.resolve({ workItem: {} })),
      updateCheck: vi.fn(() => Promise.resolve({ workItem: {} })),
    },
    threads: {
      list: vi.fn(),
      create: vi.fn(() => Promise.resolve({ id: 999 })),
      sendMessage: vi.fn(),
    },
    tasks: {
      list: vi.fn(),
    },
  },
  mirrorDb: {
    getWorkItemDetail: () => null,
  },
  syncEngine: {
    getActiveServerId: () => null,
    ingestThreads: vi.fn(),
    ingestThreadDetail: vi.fn(),
  },
  chatStore: {},
}));

vi.mock("@/state/hooks", () => ({
  useMirror: (selector: (s: { threads: ThreadSummary[]; serverId: string | null }) => unknown) =>
    selector({ threads: mockStateMap.threads, serverId: null }),
}));

vi.mock("@/state/queries", () => ({
  useOpenSecondState: () => ({
    data: {
      agents: [{ id: "main", name: "Maya", enabled: true }],
      issues: [],
      rooms: [],
      emberName: { name: "Maya", custom: false },
    },
  }),
}));

vi.mock("@/state/optimisticMutations", () => ({
  runOptimisticDecisionResponse: vi.fn(),
}));

vi.mock("@/features/chat/Composer", () => ({
  Composer: ({ placeholder }: { placeholder: string }) => <div data-testid="detail-composer">{placeholder}</div>,
}));

vi.mock("@/theme", () => ({
  useTheme: () => ({
    colors: {
      background: "#0D0D0D",
      surface: "#161616",
      surfaceRaised: "#212121",
      surfaceL3: "#212121",
      border: "#2A2A2A",
      borderHeavy: "#444444",
      text: "#F5F2EC",
      textSecondary: "#B0ACA6",
      textTertiary: "#94908A",
    },
    warm: {
      sun: "#FFB84D",
      sunInk: "#1B1712",
      sunFill: "#231B0E",
      sunLine: "rgba(255,184,77,0.36)",
      chipSelectedInk: "#FFC872",
      ringNeeds: "#FFB84D",
      ringMoving: "#5FC48D",
      okDot: "#5FC48D",
      circle: 44,
      capsule: 44,
    },
  }),
}));

vi.mock("@/ui", () => ({
  ActionSheet: () => null,
  Button: ({ label }: { label: string }) => <button>{label}</button>,
  FloatingTopBar: ({ left, center, right, testID }: Props & { left?: ReactNode; center?: ReactNode; right?: ReactNode }) => (
    <header data-testid={testID}>
      {left}
      {center}
      {right}
    </header>
  ),
  GlassCircle: ({ testID, label, onPress }: Props & { label?: string }) => {
    if (testID && onPress) pressMap.set(testID, onPress);
    return <button data-testid={testID} aria-label={label} />;
  },
  GlassPill: ({ children }: Props) => <div>{children}</div>,
  Icon: () => <i />,
  Screen: ({ children }: Props) => <div>{children}</div>,
  Sheet: () => null,
  TeammateAvatar: ({ name }: { name: string }) => <span data-avatar={name} />,
  Text: ({ children, testID }: Props) => <span data-testid={testID}>{children}</span>,
  TextField: () => <input />,
  castRoleFor: ({ id }: { id: string }) => (id === "main" ? "lead" : "coder"),
  floatingBarBottom: (top: number, circle: number) => top + 4 + circle,
}));

let actualUseWorkItemMutations!: typeof import("./useWorkItems").useWorkItemMutations;
vi.mock("./useWorkItems", async (importOriginal) => {
  const actual = await importOriginal<typeof import("./useWorkItems")>();
  actualUseWorkItemMutations = actual.useWorkItemMutations;
  return {
    ...actual,
    useWorkItemMutations: () => mockMutations,
  };
});

const { IssuesBoardView } = await import("./IssuesBoardView");
const { IssueDetailScreen } = await import("./IssueDetailScreen");
const { OlderIssuesScreen } = await import("./OlderIssuesScreen");
const { submitBoardIssueReport } = await import("./reportBoardIssue");
const { api: mockedApi } = await import("@/services");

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

function makeThread(id: number, title: string, wi: WorkItemSummary): ThreadSummary {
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

function assertNoPr5Leaks(html: string) {
  expect(html).not.toMatch(/PR #\d+/i);
  expect(html).not.toMatch(/Confirmed by GitHub/i);
  expect(html).not.toMatch(/GitHub confirms/i);
  expect(html).not.toMatch(/Checks passed/i);
  expect(html).not.toMatch(/Checks failed/i);
  expect(html).not.toMatch(/merge queue/i);
  expect(html).not.toMatch(/Ready to merge/i);
  expect(html).not.toMatch(/In build \d+/i);
  expect(html).not.toMatch(/Not in a build yet/i);
}

beforeEach(() => {
  pressMap.clear();
  vi.clearAllMocks();

  const workingItem = makeSummary({ threadId: 431, key: "OS-431", stage: "working" });
  const needsItem = makeSummary({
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
  const codeReview = makeSummary({
    threadId: 419,
    key: "OS-419",
    stage: "in_review",
    buildTrackingEnabled: true,
    buildLabel: "In build 10035",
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
  });
  const doneManual = makeSummary({
    threadId: 402,
    key: "OS-402",
    stage: "done",
    closureKind: "manual",
    firstDoneAt: "2026-12-21T11:20:00Z",
    latestStatusEvent: { id: 1, kind: "manual_close", actor: { kind: "human", displayName: "Owner" }, at: "2026-12-21T11:20:00Z" },
  });
  const doneOlder = makeSummary({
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
  const allCanceledNoLead = makeSummary({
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

  mockStateMap = {
    searchQuery: "",
    boardRes: {
      spaceId: 1,
      doneWindowDays: 14,
      needsYou: [needsItem, allCanceledNoLead],
      columns: {
        backlog: [],
        todo: [],
        working: [workingItem, allCanceledNoLead],
        inReview: [codeReview, needsItem],
        done: [doneManual],
      },
      canceledCount: 1,
      olderDoneCount: 1,
      syncSeq: 5,
    },
    threads: [
      makeThread(431, "Saved cards fail at checkout", workingItem),
      makeThread(424, "Empty screens for new Spaces", needsItem),
      makeThread(419, "Push alerts stop overnight on iPhone", codeReview),
      makeThread(402, "Clean up old test accounts", doneManual),
      makeThread(361, "Old logo on receipts", doneOlder),
      makeThread(368, "Print two labels per order", canceledOld),
      makeThread(412, "Unowned labels", allCanceledNoLead),
    ],
    detailById: {
      419: {
        ...makeThread(419, "Push alerts stop overnight on iPhone", codeReview),
        workItemDetail: {
          ...codeReview,
          children: [
            {
              threadId: 1,
              key: "OS-1",
              title: "Test on four iPhones",
              stage: "done",
              childRequired: true,
              lead: elena,
              dependsOnChildIds: [],
            },
            {
              threadId: 2,
              key: "OS-2",
              title: "Refresh the push token nightly",
              stage: "in_review",
              childRequired: true,
              lead: theo,
              dependsOnChildIds: [],
              proofChecks: [{ id: 10, kind: "pr_merged", label: "PR #212", required: true, status: "pending" }],
            },
            {
              threadId: 3,
              key: "OS-3",
              title: "Verify alerts after deploy",
              stage: "todo",
              childRequired: true,
              lead: elena,
              dependsOnChildIds: [2],
            },
          ],
          proofChecks: [{ id: 10, kind: "pr_merged", label: "PR #212", required: true, status: "pending" }],
          evidence: [],
          regressionLinks: [],
          statusHistory: [],
        } satisfies WorkItemDetail,
      },
      412: {
        ...makeThread(412, "Unowned labels", allCanceledNoLead),
        workItemDetail: {
          ...allCanceledNoLead,
          children: [
            {
              threadId: 9,
              key: "OS-9",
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
        },
      },
    },
  };
});

describe("Mobile Issues PR 5 Board, Finish-Line Detail & Older Issues", () => {
  it("renders amber needs-you banner, 4 real-count tabs without Backlog, and navigates on tap", () => {
    const onOpenIssue = vi.fn();
    const onOpenOlderIssues = vi.fn();
    const html = renderToStaticMarkup(
      <IssuesBoardView
        roomId={21}
        spaceId={1}
        topInset={64}
        bottomInset={80}
        onOpenIssue={onOpenIssue}
        onOpenOlderIssues={onOpenOlderIssues}
      />,
    );

    expect(html).toContain('data-testid="mobile-issues-needs-banner"');
    expect(html).toContain("2 need you");
    expect(html).toContain('data-testid="mobile-issues-stage-count-todo"');
    expect(html).toContain(">0</span>");
    expect(html).toContain(">2</span>");
    expect(html).toContain(">1</span>");
    expect(html).not.toMatch(/Backlog/i);
    assertNoPr5Leaks(html);

    pressMap.get("mobile-needs-item-424")!();
    expect(onOpenIssue).toHaveBeenCalledWith(424, "OS-424", "Empty screens for new Spaces");
  });

  it("renders finish-line detail with connector ONLY on explicit dependsOnChildIds and redacts PR/CI/build strings", () => {
    const html = renderToStaticMarkup(
      <IssueDetailScreen
        route={{ key: "r1", name: "IssueDetail", params: { threadId: 419, key: "OS-419", spaceId: 1 } }}
        navigation={{ goBack: vi.fn(), navigate: vi.fn(), push: vi.fn() } as never}
      />,
    );

    expect(html).toContain("Merge not confirmed");
    expect(html).not.toContain('data-testid="mobile-issue-connector-1"');
    expect(html).toContain('data-testid="mobile-issue-connector-2"');
    expect(html).toContain("Message Theo");
    assertNoPr5Leaks(html);
  });

  it("renders equal-weight Cancel issue and Add work when all parts are cancelled with no lead", () => {
    const html = renderToStaticMarkup(
      <IssueDetailScreen
        route={{ key: "r2", name: "IssueDetail", params: { threadId: 412, key: "OS-412", spaceId: 1 } }}
        navigation={{ goBack: vi.fn(), navigate: vi.fn(), push: vi.fn() } as never}
      />,
    );

    expect(html).toContain("Cancel it or add work?");
    expect(html).toContain("Cancel issue");
    expect(html).toContain("Add work");
    expect(html).toContain("Message Maya");

    pressMap.get("mobile-issue-amber-btn-cancel-issue")!();
    expect(mockMutations.transitionStage.mutate).toHaveBeenCalledWith({
      stage: "canceled",
      reason: "Canceled by owner",
    });
  });

  it("renders OlderIssuesScreen listing older Done and cancelled items pre-search without PR wording", () => {
    const navigate = vi.fn();
    const html = renderToStaticMarkup(
      <OlderIssuesScreen
        route={{ key: "r3", name: "OlderIssues", params: { spaceId: 1 } }}
        navigation={{ goBack: vi.fn(), navigate } as never}
      />,
    );

    expect(html).toContain('data-testid="mobile-older-issue-row-361"');
    expect(html).toContain('data-testid="mobile-older-issue-row-368"');
    expect(html).not.toContain('data-testid="mobile-older-issue-row-419"');
    assertNoPr5Leaks(html);

    pressMap.get("mobile-older-issue-row-361")!();
    expect(navigate).toHaveBeenCalledWith("IssueDetail", {
      threadId: 361,
      key: "OS-361",
      title: "Old logo on receipts",
      spaceId: 1,
      hostRoomId: undefined,
    });
  });

  it("renders parentProofRows with Skip targeting parent threadId and labels canceled stageBar as Cancelled", () => {
    mockStateMap.detailById[700] = {
      ...makeThread(700, "Parent check test", makeSummary({ threadId: 700, key: "OS-700", stage: "in_review" })),
      workItemDetail: {
        ...makeSummary({ threadId: 700, key: "OS-700", stage: "in_review" }),
        children: [],
        proofChecks: [
          { id: 55, kind: "custom", label: "Checklist signed", required: true, status: "pending" },
          { id: 56, kind: "pr_merged", label: "internal code", required: true, status: "pending" },
        ],
        evidence: [],
        regressionLinks: [],
        statusHistory: [],
      },
    };
    const parentHtml = renderToStaticMarkup(
      <IssueDetailScreen
        route={{ key: "r4", name: "IssueDetail", params: { threadId: 700, key: "OS-700", spaceId: 1, hostRoomId: 21 } }}
        navigation={{ goBack: vi.fn(), navigate: vi.fn(), push: vi.fn() } as never}
      />,
    );
    expect(parentHtml).toContain('data-testid="mobile-issue-parent-proof-rows"');
    expect(parentHtml).toContain("Checklist signed");
    expect(parentHtml).toContain("Merge not confirmed");
    expect(parentHtml).toContain('data-testid="mobile-waive-check-700-55"');

    mockStateMap.detailById[701] = {
      ...makeThread(701, "Cancelled issue", makeSummary({ threadId: 701, key: "OS-701", stage: "canceled" })),
      workItemDetail: {
        ...makeSummary({ threadId: 701, key: "OS-701", stage: "canceled" }),
        children: [],
        proofChecks: [],
        evidence: [],
        regressionLinks: [],
        statusHistory: [],
      },
    };
    const canceledHtml = renderToStaticMarkup(
      <IssueDetailScreen
        route={{ key: "r5", name: "IssueDetail", params: { threadId: 701, key: "OS-701", spaceId: 1, hostRoomId: 21 } }}
        navigation={{ goBack: vi.fn(), navigate: vi.fn(), push: vi.fn() } as never}
      />,
    );
    expect(canceledHtml).toContain('aria-label="Cancelled"');
    expect(canceledHtml).not.toContain("Stage undefined");
  });

  it("targets child threadId in updateCheck (invalidating parent+child) and skips transitionStage on working addWork", async () => {
    capturedMutations.length = 0;
    mockInvalidateQueries.mockClear();
    const muts = actualUseWorkItemMutations(419) as unknown as {
      updateCheck: {
        mutationFn: (vars: unknown) => Promise<unknown>;
        onSuccess?: (res: unknown, vars: unknown) => void;
      };
      addWork: {
        mutationFn: (vars: unknown) => Promise<unknown>;
      };
    };
    const updateCheckMut = muts.updateCheck;
    const addWorkMut = muts.addWork;

    await updateCheckMut.mutationFn({
      targetThreadId: 1002,
      checkId: 77,
      request: { status: "waived", waiveReason: "Done" },
    });
    expect(mockedApi.workItems.updateCheck).toHaveBeenCalledWith(1002, 77, { status: "waived", waiveReason: "Done" });
    updateCheckMut.onSuccess?.({}, { targetThreadId: 1002, checkId: 77, request: { status: "waived", waiveReason: "Done" } });
    expect(mockInvalidateQueries).toHaveBeenCalledWith({ queryKey: ["workItemDetail", 419] });
    expect(mockInvalidateQueries).toHaveBeenCalledWith({ queryKey: ["workItemDetail", 1002] });
    expect(mockInvalidateQueries).toHaveBeenCalledWith({ queryKey: ["issuesBoard"] });

    vi.mocked(mockedApi.workItems.transitionStage).mockClear();
    await addWorkMut.mutationFn({ channelId: 21, title: "New child", currentStage: "working" });
    expect(mockedApi.threads.create).toHaveBeenCalledWith({ channelId: 21, parentThreadId: 419, title: "New child" });
    expect(mockedApi.workItems.getThread).toHaveBeenCalledWith(419);
    expect(mockedApi.workItems.transitionStage).not.toHaveBeenCalled();

    await addWorkMut.mutationFn({ channelId: 21, title: "Another child", currentStage: "in_review" });
    expect(mockedApi.workItems.transitionStage).toHaveBeenCalledWith(419, {
      stage: "working",
      reason: "Added work: Another child",
    });
  });

  it("handles Mobile Board duplicate prompt (Same thing / It is new / Cancel) and restores draft on error", async () => {
    const restoreDraft = vi.fn();
    const onSuccessRefresh = vi.fn();
    const showError = vi.fn();
    let capturedButtons: { text: string; onPress: () => void }[] = [];
    const promptDuplicate = vi.fn((_title: string, _msg: string, buttons: { text: string; onPress: () => void }[]) => {
      capturedButtons = buttons;
    });

    const trackIssue = vi.fn(() =>
      Promise.resolve({
        ok: true,
        duplicateFound: true,
        duplicate: { id: 88, key: "OS-88", title: "Checkout crash", status: "working", scoreBps: 9000 },
      }),
    );

    await submitBoardIssueReport({
      text: "  Checkout crashes on Visa  ",
      spaceId: 1,
      channelId: 21,
      trackIssue,
      onSuccessRefresh,
      restoreDraft,
      promptDuplicate,
      showError,
    });

    expect(promptDuplicate).toHaveBeenCalledWith("Matches OS-88", "Checkout crash", expect.any(Array));
    capturedButtons.find((b) => b.text === "Cancel")!.onPress();
    expect(restoreDraft).toHaveBeenCalledWith("Checkout crashes on Visa");

    trackIssue.mockResolvedValueOnce({ ok: true, merged: true, key: "OS-88" } as never);
    capturedButtons.find((b) => b.text === "Same thing")!.onPress();
    await Promise.resolve();
    expect(trackIssue).toHaveBeenCalledWith({
      text: "Checkout crashes on Visa",
      spaceId: 1,
      channelId: 21,
      mergeIntoTaskId: 88,
    });

    trackIssue.mockResolvedValueOnce({ ok: true, key: "OS-99" } as never);
    capturedButtons.find((b) => b.text === "It is new")!.onPress();
    await Promise.resolve();
    expect(trackIssue).toHaveBeenCalledWith({
      text: "Checkout crashes on Visa",
      spaceId: 1,
      channelId: 21,
      forceNew: true,
    });

    restoreDraft.mockClear();
    trackIssue.mockRejectedValueOnce(new Error("Offline"));
    await submitBoardIssueReport({
      text: "Broken receipt",
      spaceId: 1,
      channelId: 21,
      trackIssue,
      onSuccessRefresh,
      restoreDraft,
      promptDuplicate,
      showError,
    });
    expect(restoreDraft).toHaveBeenCalledWith("Broken receipt");
    expect(showError).toHaveBeenCalledWith("Could not report issue", "Offline");
  });
});
