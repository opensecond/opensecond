// License: PolyForm-Noncommercial-1.0.0

import type {
  ThreadSummary,
  WorkAssignment,
  WorkEvidenceView,
  WorkItemChildView,
  WorkItemDetail,
  WorkItemSummary,
} from "@opensecond/api-types";
import { describe, expect, it } from "vitest";
import {
  ALL_REQUIRED_CHILDREN_CANCELED_REASON,
  DEFAULT_DONE_WINDOW_DAYS,
  extractWorkItemSummary,
  findWorkItems,
  finishLineStageRank,
  formatNextMissingProof,
  isTopLevelBoardIssue,
  listOlderDoneWorkItems,
  projectFinishLine,
  projectIssuesBoard,
  selectDodProgress,
  selectRealDoneState,
  selectWorkItemAssignees,
  type MirrorThreadRecord,
} from "./index";

const NOW_MS = Date.parse("2026-12-26T12:00:00.000Z");

function makeAssignment(overrides: Partial<WorkAssignment> = {}): WorkAssignment {
  return {
    id: 1,
    principalKind: "agent",
    agentId: "agent-lead",
    displayName: "Lead Bot",
    role: "lead",
    assignedAt: "2026-12-20T10:00:00.000Z",
    ...overrides,
  };
}

function makeSummary(overrides: Partial<WorkItemSummary> = {}): WorkItemSummary {
  return {
    threadId: 100,
    key: "OS-100",
    workKind: "issue",
    stage: "working",
    childRequired: true,
    closureKind: null,
    firstDoneAt: null,
    needsYou: false,
    needsDecision: false,
    needsDecisionReason: null,
    blocked: false,
    blockedReason: null,
    blockedSince: null,
    buildTrackingEnabled: false,
    buildLabel: null,
    shippedLabel: null,
    regressionFound: false,
    regressions: [],
    regressionOf: null,
    lead: makeAssignment(),
    helpers: [],
    proofSummary: {
      requiredTotal: 1,
      requiredPassed: 0,
      requiredFailed: 0,
      requiredWaived: 0,
      childrenRequiredTotal: 0,
      childrenDone: 0,
      childrenCanceled: 0,
      nextMissingProof: null,
    },
    startsAfter: [],
    blocks: [],
    latestStatusEvent: null,
    statusLine: "Working",
    ...overrides,
  };
}

function makeDetail(overrides: Partial<WorkItemDetail> = {}): WorkItemDetail {
  return {
    ...makeSummary(),
    children: [],
    proofChecks: [],
    evidence: [],
    regressionLinks: [],
    statusHistory: [],
    ...overrides,
  };
}

function makeThread(threadId: number, workItem: WorkItemSummary | null | undefined, overrides: Partial<ThreadSummary> = {}): ThreadSummary {
  return {
    id: threadId,
    handle: `thread-${threadId}`,
    title: `Title ${threadId}`,
    status: "working",
    statusLabel: "Working",
    statusSummary: "",
    surface: "silent",
    threadGroup: "working",
    threadState: "working",
    activity: "idle",
    channelId: 5, // hosted in # issues; still top-level when parentThreadId is null/undefined
    parentThreadId: null,
    spaceId: 1,
    createdAt: "2026-12-20T10:00:00.000Z",
    updatedAt: "2026-12-25T10:00:00.000Z",
    ...(workItem !== undefined ? { workItem } : {}),
    ...overrides,
  };
}

function makeMirrorRecord(summary: ThreadSummary): MirrorThreadRecord {
  const wi = summary.workItem ?? null;
  return {
    serverId: "srv-1",
    id: summary.id,
    roomId: summary.id,
    spaceId: summary.spaceId ?? 1,
    // Deliberately non-null (falls back to channelId = 5) just like serializeThread().
    parentRoomId: summary.parentThreadId ?? summary.channelId ?? null,
    taskId: null,
    title: summary.title,
    status: summary.status,
    phase: null,
    urgencyTier: null,
    assigneeAgentId: wi?.lead?.agentId ?? null,
    needsYou: Boolean(wi?.needsYou),
    workStage: wi?.stage ?? null,
    workKind: wi?.workKind ?? null,
    closureKind: wi?.closureKind ?? null,
    firstDoneAt: wi?.firstDoneAt ?? null,
    needsDecision: Boolean(wi?.needsDecision),
    blocked: Boolean(wi?.blocked),
    shippedLabel: wi?.shippedLabel ?? null,
    regressionFound: Boolean(wi?.regressionFound),
    leadKind: wi?.lead?.principalKind ?? null,
    leadAgentId: wi?.lead?.agentId ?? null,
    summary,
    detailJson: null,
    etag: null,
    detailFetchedAt: null,
    updatedAt: summary.updatedAt ?? summary.createdAt,
    deletedAt: null,
  };
}

function makePrEvidence(overrides: Partial<WorkEvidenceView> = {}): WorkEvidenceView {
  return {
    id: 1,
    kind: "pr",
    externalUri: "https://github.com/org/repo/pull/212",
    externalId: "github:org/repo#212",
    state: "open",
    trustLevel: "verified_external",
    sourcePlugin: "jisr",
    observedAt: "2026-12-26T10:00:00.000Z",
    updatedAt: "2026-12-26T10:00:00.000Z",
    pr: {
      repo: "org/repo",
      number: 212,
      mergeState: "open",
      confirmedBy: "github",
    },
    ...overrides,
  };
}

describe("workItemSelectors", () => {
  it("keeps top-level issues with non-null parentRoomId/channelId and excludes non-issue or nested items", () => {
    const topLevelRecord = makeMirrorRecord(makeThread(1, makeSummary({ threadId: 1, workKind: "issue" }), { parentThreadId: null }));
    const nestedIssue = makeMirrorRecord(makeThread(2, makeSummary({ threadId: 2, workKind: "issue" }), { parentThreadId: 1 }));
    const subtask = makeMirrorRecord(makeThread(3, makeSummary({ threadId: 3, workKind: "subtask" })));
    const finding = makeMirrorRecord(makeThread(4, makeSummary({ threadId: 4, workKind: "finding" })));
    const personalTodo = makeMirrorRecord(makeThread(5, makeSummary({ threadId: 5, workKind: "personal_todo" })));
    const sessionTask = makeMirrorRecord(makeThread(6, makeSummary({ threadId: 6, workKind: "session_task" })));
    const noWorkItem = makeMirrorRecord(makeThread(7, null));

    expect(isTopLevelBoardIssue(topLevelRecord)).toBe(true);
    expect(isTopLevelBoardIssue(nestedIssue)).toBe(false);
    expect(isTopLevelBoardIssue(subtask)).toBe(false);
    expect(isTopLevelBoardIssue(finding)).toBe(false);
    expect(isTopLevelBoardIssue(personalTodo)).toBe(false);
    expect(isTopLevelBoardIssue(sessionTask)).toBe(false);
    expect(isTopLevelBoardIssue(noWorkItem)).toBe(false);
    expect(extractWorkItemSummary(topLevelRecord)?.threadId).toBe(1);
    expect(extractWorkItemSummary(noWorkItem)).toBeNull();
  });

  it("projects board columns, needsYou banner, needsDecision visibility, done window, and canceled items", () => {
    const threads: MirrorThreadRecord[] = [
      makeMirrorRecord(
        makeThread(10, makeSummary({ threadId: 10, key: "OS-10", stage: "backlog", needsYou: true }), {
          updatedAt: "2026-12-26T10:00:00.000Z",
        }),
      ),
      makeMirrorRecord(
        makeThread(11, makeSummary({ threadId: 11, key: "OS-11", stage: "todo" }), { updatedAt: "2026-12-26T09:00:00.000Z" }),
      ),
      makeMirrorRecord(
        makeThread(
          12,
          makeSummary({
            threadId: 12,
            key: "OS-12",
            stage: "working",
            needsDecision: true,
            needsDecisionReason: ALL_REQUIRED_CHILDREN_CANCELED_REASON,
            needsYou: true,
          }),
          { updatedAt: "2026-12-26T08:00:00.000Z" },
        ),
      ),
      makeMirrorRecord(
        makeThread(13, makeSummary({ threadId: 13, key: "OS-13", stage: "in_review", needsYou: true }), {
          updatedAt: "2026-12-26T07:00:00.000Z",
        }),
      ),
      makeMirrorRecord(
        makeThread(14, makeSummary({ threadId: 14, key: "OS-14", stage: "done", firstDoneAt: "2026-12-20T12:00:00.000Z" }), {
          updatedAt: "2026-12-20T12:00:00.000Z",
        }),
      ),
      makeMirrorRecord(
        makeThread(15, makeSummary({ threadId: 15, key: "OS-15", stage: "done", firstDoneAt: "2026-12-01T12:00:00.000Z" }), {
          updatedAt: "2026-12-25T12:00:00.000Z",
        }),
      ),
      makeMirrorRecord(
        makeThread(16, makeSummary({ threadId: 16, key: "OS-16", stage: "canceled", needsYou: true }), {
          updatedAt: "2026-12-26T11:00:00.000Z",
        }),
      ),
      makeMirrorRecord(
        makeThread(17, makeSummary({ threadId: 17, key: "OS-17", stage: "todo" }), {
          spaceId: 2,
          updatedAt: "2026-12-26T11:30:00.000Z",
        }),
      ),
    ];

    const defaultBoard = projectIssuesBoard(threads, { spaceId: 1, nowMs: NOW_MS });
    expect(defaultBoard.doneWindowDays).toBe(DEFAULT_DONE_WINDOW_DAYS);
    expect(defaultBoard.columns.backlog).toEqual([]);
    expect(defaultBoard.columns.todo.map((i) => i.key)).toEqual(["OS-11"]);
    expect(defaultBoard.columns.working.map((i) => i.key)).toEqual(["OS-12"]); // stays visible!
    expect(defaultBoard.columns.inReview.map((i) => i.key)).toEqual(["OS-13"]);
    expect(defaultBoard.columns.done.map((i) => i.key)).toEqual(["OS-14"]);
    expect(defaultBoard.olderDone.map((i) => i.key)).toEqual(["OS-15"]);
    expect(defaultBoard.olderDoneCount).toBe(1);
    expect(defaultBoard.canceled.map((i) => i.key)).toEqual(["OS-16"]);
    expect(defaultBoard.canceledCount).toBe(1);
    expect(defaultBoard.needsYou.map((i) => i.key)).toEqual(["OS-12", "OS-13"]);

    const withBacklog = projectIssuesBoard(threads, { spaceId: 1, includeBacklog: true, nowMs: NOW_MS });
    expect(withBacklog.columns.backlog.map((i) => i.key)).toEqual(["OS-10"]);
    expect(withBacklog.needsYou.map((i) => i.key)).toEqual(["OS-10", "OS-12", "OS-13"]);
    expect(listOlderDoneWorkItems(threads, { spaceId: 1, nowMs: NOW_MS }).map((i) => i.key)).toEqual(["OS-15"]);
  });

  it("keeps older Done and canceled items findable in findWorkItems with filtering", () => {
    const threads: ThreadSummary[] = [
      makeThread(
        1,
        makeSummary({
          threadId: 1,
          key: "OS-401",
          stage: "done",
          firstDoneAt: "2026-11-15T12:00:00.000Z",
          shippedLabel: "In build 99",
          lead: makeAssignment({ id: 1, agentId: "agent-alpha", displayName: "Alpha" }),
        }),
        { title: "Legacy billing export", updatedAt: "2026-11-15T12:00:00.000Z" },
      ),
      makeThread(
        2,
        makeSummary({
          threadId: 2,
          key: "OS-402",
          stage: "canceled",
          helpers: [makeAssignment({ id: 2, agentId: "agent-beta", displayName: "Beta", role: "reviewer" })],
        }),
        { title: "Dropped prototype", updatedAt: "2026-12-24T12:00:00.000Z" },
      ),
      makeThread(3, makeSummary({ threadId: 3, key: "OS-403", stage: "done", firstDoneAt: "2026-12-24T12:00:00.000Z" }), {
        title: "Recent billing fix",
        updatedAt: "2026-12-24T12:00:00.000Z",
      }),
    ];

    expect(findWorkItems(threads, { query: "billing", nowMs: NOW_MS }).map((h) => h.workItem.key)).toEqual(["OS-403", "OS-401"]);
    expect(findWorkItems(threads, { query: "in build 99", olderDoneOnly: true, nowMs: NOW_MS }).map((h) => h.workItem.key)).toEqual([
      "OS-401",
    ]);
    expect(findWorkItems(threads, { includeOlderDone: false, includeCanceled: false, nowMs: NOW_MS }).map((h) => h.workItem.key)).toEqual([
      "OS-403",
    ]);
    expect(findWorkItems(threads, { assigneeAgentId: "agent-beta", nowMs: NOW_MS }).map((h) => h.workItem.key)).toEqual(["OS-402"]);
  });

  it("sorts finish-line children topologically with stage tie-breaks, cycle fallback, and canceled visibility", () => {
    expect(finishLineStageRank("done")).toBeLessThan(finishLineStageRank("in_review"));
    expect(finishLineStageRank("in_review")).toBeLessThan(finishLineStageRank("working"));
    expect(finishLineStageRank("working")).toBeLessThan(finishLineStageRank("todo"));
    expect(finishLineStageRank("todo")).toBeLessThan(finishLineStageRank("backlog"));
    expect(finishLineStageRank("backlog")).toBeLessThan(finishLineStageRank("canceled"));

    const children: WorkItemChildView[] = [
      {
        threadId: 30,
        key: "OS-430",
        title: "Ship docs",
        stage: "todo",
        childRequired: false,
        dependsOnChildIds: [20, 999, 30], // ignores unknown and self edge
        handoffNote: "   ",
        proofChecks: [],
      },
      {
        threadId: 20,
        key: "OS-420",
        title: "Write API",
        stage: "done",
        childRequired: true,
        dependsOnChildIds: [10],
        handoffNote: "Send final schema",
        proofChecks: [{ id: 1, kind: "custom", label: "Doc", required: true, status: "passed" }],
      },
      {
        threadId: 10,
        key: "OS-410",
        title: "Define contract",
        stage: "working",
        childRequired: true,
        dependsOnChildIds: [],
        handoffNote: null,
        proofChecks: [],
      },
      {
        threadId: 40,
        key: "OS-440",
        title: "Canceled step",
        stage: "canceled",
        childRequired: true,
        dependsOnChildIds: [],
        handoffNote: null,
        proofChecks: [],
      },
    ];

    const projected = projectFinishLine(makeDetail({ children }));
    expect(projected.children.map((c) => c.child.key)).toEqual(["OS-410", "OS-420", "OS-430", "OS-440"]);
    expect(projected.children[1]?.startsAfterKeys).toEqual(["OS-410"]);
    expect(projected.children[1]?.handoffNote).toBe("Send final schema");
    expect(projected.children[1]?.dodProgress.isVerifiedSatisfied).toBe(true);
    expect(projected.children[2]?.startsAfterKeys).toEqual(["OS-420"]);
    expect(projected.children[2]?.handoffNote).toBeNull();
    expect(projected.children[2]?.isOptional).toBe(true);
    expect(projected.children[3]?.isCanceled).toBe(true);
    expect(projected.requiredTotal).toBe(3);
    expect(projected.requiredDone).toBe(1);
    expect(projected.requiredCanceled).toBe(1);
    expect(projected.optionalTotal).toBe(1);
    expect(projected.allRequiredCanceled).toBe(false);

    // Cycle safety: never hangs or drops nodes.
    const cyclic = projectFinishLine(
      makeDetail({
        children: [
          { threadId: 1, key: "OS-1", title: "A", stage: "working", childRequired: true, dependsOnChildIds: [2], proofChecks: [] },
          { threadId: 2, key: "OS-2", title: "B", stage: "done", childRequired: true, dependsOnChildIds: [1], proofChecks: [] },
        ],
      }),
    );
    expect(cyclic.children.map((c) => c.child.key)).toEqual(["OS-2", "OS-1"]);
  });

  it("derives assignees, DoD progress, nextMissingProof, and real Done state honestly", () => {
    const item = makeSummary({
      lead: makeAssignment({ id: 1, principalKind: "agent", agentId: "lead-1", role: "lead" }),
      helpers: [
        makeAssignment({ id: 4, principalKind: "human", agentId: null, displayName: "Owner", role: "approver" }),
        makeAssignment({ id: 3, principalKind: "agent", agentId: "rev-1", displayName: "Rev", role: "reviewer" }),
        makeAssignment({ id: 2, principalKind: "agent", agentId: "contrib-1", displayName: "Contrib", role: "contributor" }),
      ],
    });
    const assignees = selectWorkItemAssignees(item);
    expect(assignees.leadAgentId).toBe("lead-1");
    expect(assignees.hasAgentLead).toBe(true);
    expect(assignees.isHumanLead).toBe(false);
    expect(assignees.helpers.map((h) => h.role)).toEqual(["contributor", "reviewer", "approver"]);
    expect(assignees.participantAgentIds).toEqual(["lead-1", "contrib-1", "rev-1"]);

    const manualZeroChecks = selectDodProgress(
      makeSummary({
        proofSummary: {
          requiredTotal: 0,
          requiredPassed: 0,
          requiredFailed: 0,
          requiredWaived: 0,
          childrenRequiredTotal: 0,
          childrenDone: 0,
          childrenCanceled: 0,
          nextMissingProof: null,
        },
      }),
    );
    expect(manualZeroChecks.requiresManualClose).toBe(true);
    expect(manualZeroChecks.isVerifiedSatisfied).toBe(false);
    expect(manualZeroChecks.completionFraction).toBe(0);

    const allCanceled = makeSummary({
      stage: "working",
      needsDecision: true,
      needsDecisionReason: ALL_REQUIRED_CHILDREN_CANCELED_REASON,
      proofSummary: {
        requiredTotal: 0,
        requiredPassed: 0,
        requiredFailed: 0,
        requiredWaived: 0,
        childrenRequiredTotal: 2,
        childrenDone: 0,
        childrenCanceled: 2,
        nextMissingProof: null,
      },
    });
    expect(formatNextMissingProof(allCanceled)).toBe("Decision needed: all required items canceled");
    expect(selectDodProgress(allCanceled).allRequiredChildrenCanceled).toBe(true);

    const partial = selectDodProgress({
      requiredTotal: 3,
      requiredPassed: 1,
      requiredWaived: 1,
      requiredFailed: 0,
      childrenRequiredTotal: 2,
      childrenDone: 1,
      childrenCanceled: 1,
      nextMissingProof: null,
    });
    expect(partial.requiredPending).toBe(1);
    expect(partial.completionFraction).toBeCloseTo(3 / 4);
    expect(partial.nextMissingProof).toBe("1 pending check");

    // Green vs grey tick, buildTrackingEnabled gating, shipped revert lock, and merge-queue truth.
    const verifiedDoneUntracked = selectRealDoneState(
      makeDetail({
        stage: "done",
        closureKind: "verified",
        firstDoneAt: "2026-12-25T10:00:00.000Z",
        buildTrackingEnabled: false,
        regressionFound: true,
        evidence: [makePrEvidence({ trustLevel: "unverified_claim" })],
      }),
      { nowMs: NOW_MS },
    );
    expect(verifiedDoneUntracked.tickKind).toBe("green");
    expect(verifiedDoneUntracked.buildChipLabel).toBeNull();
    expect(verifiedDoneUntracked.canRevertBeforeShip).toBe(true);
    expect(verifiedDoneUntracked.hasRegression).toBe(true);
    expect(verifiedDoneUntracked.hasVerifiedExternalPr).toBe(false);
    expect(verifiedDoneUntracked.mergeQueueLabel).toBeNull();

    const manualDoneTrackedUnshipped = selectRealDoneState(
      makeDetail({
        stage: "done",
        closureKind: "manual",
        firstDoneAt: "2026-12-25T10:00:00.000Z",
        buildTrackingEnabled: true,
      }),
      { nowMs: NOW_MS },
    );
    expect(manualDoneTrackedUnshipped.tickKind).toBe("grey");
    expect(manualDoneTrackedUnshipped.buildChipLabel).toBe("Not in a build yet");

    const shippedDone = selectRealDoneState(
      makeDetail({
        stage: "done",
        closureKind: "verified",
        firstDoneAt: "2026-12-01T10:00:00.000Z",
        buildTrackingEnabled: true,
        shippedLabel: "In build 412",
        evidence: [
          makePrEvidence({
            id: 2,
            pr: { repo: "org/repo", number: 212, mergeState: "in_merge_queue", mergeQueuePosition: 2, confirmedBy: "github" },
          }),
        ],
      }),
      { nowMs: NOW_MS },
    );
    expect(shippedDone.isShipped).toBe(true);
    expect(shippedDone.canRevertBeforeShip).toBe(false);
    expect(shippedDone.buildChipLabel).toBe("In build 412");
    expect(shippedDone.isOlderDone).toBe(true);
    expect(shippedDone.hasVerifiedExternalPr).toBe(true);
    expect(shippedDone.mergeQueueLabel).toBe("2nd in merge queue");

    const queueWithoutPosition = selectRealDoneState(
      makeDetail({
        stage: "in_review",
        firstDoneAt: "2026-12-20T10:00:00.000Z",
        evidence: [
          makePrEvidence({
            pr: { repo: "org/repo", number: 212, mergeState: "auto_merge_enabled", mergeQueuePosition: null, confirmedBy: "github" },
          }),
        ],
      }),
      { nowMs: NOW_MS },
    );
    expect(queueWithoutPosition.tickKind).toBe("none");
    expect(queueWithoutPosition.firstDoneAt).toBe("2026-12-20T10:00:00.000Z");
    expect(queueWithoutPosition.mergeQueueLabel).toBe("Auto-merge enabled");
  });
});
