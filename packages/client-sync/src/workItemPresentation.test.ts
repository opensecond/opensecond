// License: PolyForm-Noncommercial-1.0.0

import { describe, expect, it } from "vitest";
import type { WorkAssignment, WorkItemChildView, WorkItemDetail, WorkItemSummary } from "@opensecond/api-types";
import {
  buildWorkItemMetaIndex,
  computePr5BoardCounts,
  PR5_BOARD_STAGES,
  PR5_EMPTY_STAGE_COPY,
  projectLegacyOlderIssuesFallback,
  projectPr5BoardCard,
  projectPr5IssueDetail,
  projectPr5OlderIssues,
} from "./workItemPresentation";
import { projectIssuesBoard, type WorkItemSearchHit } from "./workItemSelectors";

const NOW_MS = Date.parse("2026-12-26T16:00:00Z");

const theo: WorkAssignment = {
  id: 1,
  principalKind: "agent",
  agentId: "theo",
  displayName: "Theo",
  role: "lead",
  assignedAt: "2026-12-26T10:00:00Z",
};

const sam: WorkAssignment = {
  id: 2,
  principalKind: "agent",
  agentId: "sam",
  displayName: "Sam",
  role: "contributor",
  assignedAt: "2026-12-26T10:00:00Z",
};

const elena: WorkAssignment = {
  id: 3,
  principalKind: "agent",
  agentId: "elena",
  displayName: "Elena",
  role: "reviewer",
  assignedAt: "2026-12-26T10:00:00Z",
};

const maya: WorkAssignment = {
  id: 4,
  principalKind: "agent",
  agentId: "maya",
  displayName: "Maya",
  role: "approver",
  assignedAt: "2026-12-26T10:00:00Z",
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
    helpers: [sam, elena],
    proofSummary: {
      requiredTotal: 0,
      requiredPassed: 0,
      requiredFailed: 0,
      requiredWaived: 0,
      childrenRequiredTotal: 2,
      childrenDone: 1,
      childrenCanceled: 0,
      nextMissingProof: null,
    },
    statusLine: "In review",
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

function assertNoPr5ForbiddenStrings(text: string) {
  expect(text).not.toMatch(/PR #\d+/i);
  expect(text).not.toMatch(/Confirmed by GitHub/i);
  expect(text).not.toMatch(/GitHub confirms/i);
  expect(text).not.toMatch(/Checks passed/i);
  expect(text).not.toMatch(/Checks failed/i);
  expect(text).not.toMatch(/merge queue/i);
  expect(text).not.toMatch(/Ready to merge/i);
  expect(text).not.toMatch(/In build \d+/i);
  expect(text).not.toMatch(/Not in a build yet/i);
  expect(text).not.toMatch(/reverted before it shipped/i);
}

describe("workItemPresentation (PR 5 strict templates)", () => {
  it("exports exactly the four visible board stages without Backlog", () => {
    expect(PR5_BOARD_STAGES).toEqual(["todo", "working", "in_review", "done"]);
    expect(PR5_EMPTY_STAGE_COPY).toEqual({
      todo: "Nothing waiting to start",
      working: "Nobody is working on an issue right now",
      in_review: "Nothing waiting for proof",
      done: "Nothing finished in the last 14 days",
    });
  });

  it("never leaks PR numbers, CI counts, GitHub labels, merge queue, or build chips in PR 5 cards or detail", () => {
    const summary = makeSummary({
      stage: "in_review",
      buildTrackingEnabled: true,
      buildLabel: "In build 10034",
      shippedLabel: "In build 10034",
      proofSummary: {
        requiredTotal: 2,
        requiredPassed: 1,
        requiredFailed: 0,
        requiredWaived: 0,
        childrenRequiredTotal: 2,
        childrenDone: 1,
        childrenCanceled: 0,
        nextMissingProof: "PR #212 merge pending",
      },
      statusLine: "PR #212 · Ready to merge · 2nd in merge queue · 5 of 7 checks passed",
    });
    const card = projectPr5BoardCard(
      summary,
      {
        threadId: 419,
        key: "OS-419",
        title: "Push alerts stop overnight on iPhone",
        taskId: 419,
        decision: null,
        action: null,
        artifacts: [],
        roomLastAt: null,
      },
      { nowMs: NOW_MS },
    );

    expect(card.statusText).toBe("Merge not confirmed");
    expect(card.glyph).toBe("hollow");
    expect(card.cornerLabel).toBe("OS-419");
    assertNoPr5ForbiddenStrings(JSON.stringify(card));

    const childWithPr: WorkItemChildView = {
      threadId: 1001,
      key: "OS-1001",
      title: "Refresh the push token nightly",
      stage: "in_review",
      childRequired: true,
      lead: theo,
      dependsOnChildIds: [],
      proofChecks: [
        { id: 11, kind: "ci_green", label: "CI", required: true, status: "passed" },
        { id: 12, kind: "pr_merged", label: "PR #212", required: true, status: "pending" },
      ],
    };
    const childWithReport: WorkItemChildView = {
      threadId: 1002,
      key: "OS-1002",
      title: "Test on four iPhones",
      stage: "done",
      childRequired: true,
      lead: sam,
      dependsOnChildIds: [],
      proofChecks: [{ id: 13, kind: "artifact_attached", label: "Test report", required: true, status: "passed" }],
    };

    const detail = makeDetail({
      stage: "in_review",
      buildTrackingEnabled: true,
      buildLabel: "In build 10035",
      shippedLabel: "In build 10035",
      children: [childWithPr, childWithReport],
      proofChecks: [{ id: 12, kind: "pr_merged", label: "PR #212", required: true, status: "pending" }],
      evidence: [
        {
          id: 50,
          kind: "pr",
          externalUri: "https://github.com/org/repo/pull/212",
          state: "open",
          trustLevel: "verified_external",
          sourcePlugin: "jisr",
          observedAt: "2026-12-26T09:12:00Z",
          updatedAt: "2026-12-26T09:12:00Z",
          pr: {
            repo: "org/repo",
            number: 212,
            mergeState: "in_merge_queue",
            mergeQueuePosition: 2,
            confirmedBy: "github",
          },
        },
        {
          id: 51,
          kind: "ci_suite",
          externalUri: "https://github.com/org/repo/actions/runs/9",
          state: "passed",
          trustLevel: "verified_external",
          sourcePlugin: "jisr",
          observedAt: "2026-12-26T09:12:00Z",
          updatedAt: "2026-12-26T09:12:00Z",
          ci: { repo: "org/repo", headSha: "abc", passedCount: 7, failedCount: 0, pendingCount: 0, totalCount: 7 },
        },
      ],
    });

    const view = projectPr5IssueDetail(detail, undefined, { nowMs: NOW_MS });
    expect(view.sentence).toEqual({ bold: "Finished, but not done.", rest: "The merge is not confirmed." });
    expect(view.finishRow.subtitle).toBe("The merge is confirmed");
    const prChild = view.parts.find((p) => p.threadId === 1001)!;
    expect(prChild.proofRows).toEqual([expect.objectContaining({ label: "Merge not confirmed", glyph: "hollow" })]);
    // Parts have no saved dependency -> strictly no connector line between them
    expect(view.parts.every((p) => p.connectsToNext === null)).toBe(true);
    assertNoPr5ForbiddenStrings(JSON.stringify(view));
  });

  it("distinguishes verified green ticks, explicit manual close grey ticks, and pre-evidence grey ticks", () => {
    const manualExplicit = projectPr5BoardCard(
      makeSummary({
        threadId: 402,
        key: "OS-402",
        stage: "done",
        closureKind: "manual",
        firstDoneAt: "2026-12-21T11:20:00Z",
        latestStatusEvent: {
          id: 1,
          kind: "manual_close",
          actor: { kind: "human", displayName: "Owner" },
          at: "2026-12-21T11:20:00Z",
        },
      }),
      undefined,
      { nowMs: NOW_MS },
    );
    expect(manualExplicit.glyph).toBe("hand");
    expect(manualExplicit.statusText).toBe("Closed by hand");

    const preProof = projectPr5BoardCard(
      makeSummary({
        threadId: 409,
        key: "OS-409",
        stage: "done",
        closureKind: "manual",
        firstDoneAt: "2026-12-22T16:12:00Z",
        latestStatusEvent: {
          id: 2,
          kind: "status_changed",
          fromStatus: "in_review",
          toStatus: "done",
          actor: { kind: "system", id: "migration", displayName: "System" },
          at: "2026-12-22T16:12:00Z",
        },
      }),
      undefined,
      { nowMs: NOW_MS },
    );
    expect(preProof.glyph).toBe("hand");
    expect(preProof.statusText).toBe("Done Tuesday");

    const preProofDetail = projectPr5IssueDetail(
      makeDetail({
        stage: "done",
        closureKind: "manual",
        firstDoneAt: "2026-12-22T16:12:00Z",
      }),
      undefined,
      { nowMs: NOW_MS },
    );
    expect(preProofDetail.stageBarTone).toBe("active");
    expect(preProofDetail.finishRow.glyph).toBe("hand");
    expect(preProofDetail.sentence).toEqual({ bold: "Done.", rest: "It closed before proof was saved." });
    expect(preProofDetail.lastMoveLine).toBe("It closed on an agent’s word, so the tick is grey");

    const acceptedVerified = projectPr5IssueDetail(
      makeDetail({
        stage: "done",
        closureKind: "verified",
        firstDoneAt: "2026-12-21T14:05:00Z",
        latestStatusEvent: {
          id: 3,
          kind: "owner_accepted",
          actor: { kind: "human", displayName: "Owner" },
          at: "2026-12-21T14:05:00Z",
        },
      }),
      undefined,
      { nowMs: NOW_MS },
    );
    expect(acceptedVerified.stageBarTone).toBe("verified_done");
    expect(acceptedVerified.finishRow.glyph).toBe("ok");
  });

  it("draws connecting lines between parts ONLY when lower part depends on upper part", () => {
    const detail = makeDetail({
      stage: "working",
      children: [
        { threadId: 1, key: "OS-1", title: "Independent A", stage: "done", childRequired: true, lead: elena, dependsOnChildIds: [] },
        { threadId: 2, key: "OS-2", title: "Base B", stage: "working", childRequired: true, lead: theo, dependsOnChildIds: [] },
        { threadId: 3, key: "OS-3", title: "Waits for B", stage: "todo", childRequired: true, lead: sam, dependsOnChildIds: [2] },
        { threadId: 4, key: "OS-4", title: "Waits for C", stage: "todo", childRequired: true, lead: maya, dependsOnChildIds: [3] },
      ],
    });
    const view = projectPr5IssueDetail(detail, undefined, { nowMs: NOW_MS });
    expect(view.parts.map((p) => p.threadId)).toEqual([1, 2, 3, 4]);
    expect(view.parts[0]!.connectsToNext).toBeNull();
    expect(view.parts[1]!.connectsToNext).toBe("dashed");
    expect(view.parts[2]!.connectsToNext).toBe("dashed");
    expect(view.parts[3]!.connectsToNext).toBeNull();
  });

  it("handles all-children-canceled with lead (no buttons) vs without lead (equal-weight buttons)", () => {
    const withLead = projectPr5IssueDetail(
      makeDetail({
        stage: "working",
        needsDecision: true,
        needsDecisionReason: "all_required_children_canceled",
        lead: elena,
        helpers: [],
        children: [
          {
            threadId: 10,
            key: "OS-10",
            title: "Design the label",
            stage: "canceled",
            childRequired: true,
            lead: elena,
            dependsOnChildIds: [],
          },
        ],
        proofSummary: {
          requiredTotal: 0,
          requiredPassed: 0,
          requiredFailed: 0,
          requiredWaived: 0,
          childrenRequiredTotal: 1,
          childrenDone: 0,
          childrenCanceled: 1,
        },
      }),
      undefined,
      { nowMs: NOW_MS },
    );
    expect(withLead.amberBox).toBeNull();
    expect(withLead.finishRow.title).toBe("Not done");
    expect(withLead.finishRow.subtitle).toBe("Waiting for Elena");

    const noLead = projectPr5IssueDetail(
      makeDetail({
        stage: "working",
        needsDecision: true,
        needsDecisionReason: "all_required_children_canceled",
        lead: null,
        helpers: [],
        children: [
          {
            threadId: 10,
            key: "OS-10",
            title: "Design the label",
            stage: "canceled",
            childRequired: true,
            lead: elena,
            dependsOnChildIds: [],
          },
        ],
        proofSummary: {
          requiredTotal: 0,
          requiredPassed: 0,
          requiredFailed: 0,
          requiredWaived: 0,
          childrenRequiredTotal: 1,
          childrenDone: 0,
          childrenCanceled: 1,
        },
      }),
      undefined,
      { nowMs: NOW_MS },
    );
    expect(noLead.amberBox?.kind).toBe("all_canceled_no_lead");
    expect(noLead.amberBox?.equalWeight).toBe(true);
    expect(noLead.amberBox?.buttons.map((b) => b.label)).toEqual(["Cancel issue", "Add work"]);
    expect(noLead.composerPlaceholder).toBe("Message Maya");
  });

  it("enables Close by hand only when no required checks, no required children, and not all canceled", () => {
    const emptyWorking = projectPr5IssueDetail(
      makeDetail({
        stage: "working",
        lead: sam,
        helpers: [],
        children: [],
        proofChecks: [],
        proofSummary: {
          requiredTotal: 0,
          requiredPassed: 0,
          requiredFailed: 0,
          requiredWaived: 0,
          childrenRequiredTotal: 0,
          childrenDone: 0,
          childrenCanceled: 0,
        },
      }),
      undefined,
      { nowMs: NOW_MS },
    );
    expect(emptyWorking.finishRow.showCloseByHand).toBe(true);
    expect(emptyWorking.finishRow.subtitle).toBe("Sam or you close it");
  });

  it("shows Regression found corner label and links without any build chip", () => {
    const doneWithReg = makeSummary({
      threadId: 398,
      key: "OS-398",
      stage: "done",
      closureKind: "verified",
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
          createdAt: "2026-12-26T12:00:00Z",
        },
      ],
    });
    const card = projectPr5BoardCard(doneWithReg, undefined, { nowMs: NOW_MS });
    expect(card.cornerLabel).toBe("Regression found");
    expect(card.isRegressionCorner).toBe(true);
    assertNoPr5ForbiddenStrings(JSON.stringify(card));

    const detail = projectPr5IssueDetail(
      { ...doneWithReg, children: [], proofChecks: [], evidence: [], regressionLinks: [], statusHistory: [] },
      undefined,
      { nowMs: NOW_MS },
    );
    expect(detail.regressionChip).toEqual({ kind: "found", label: "Regression found: OS-433", targetThreadId: 433, targetKey: "OS-433" });
    assertNoPr5ForbiddenStrings(JSON.stringify(detail));
  });

  it("projects older issues cleanly without PR/merge wording and computes real stage counts", () => {
    const hits: WorkItemSearchHit[] = [
      {
        threadId: 368,
        spaceId: 1,
        title: "Print two labels per order",
        updatedAt: "2026-12-08T10:00:00Z",
        isOlderDone: false,
        workItem: makeSummary({
          threadId: 368,
          key: "OS-368",
          stage: "canceled",
          latestStatusEvent: {
            id: 1,
            kind: "status_changed",
            toStatus: "canceled",
            actor: { kind: "human", displayName: "Owner" },
            at: "2026-12-08T10:00:00Z",
          },
        }),
      },
      {
        threadId: 361,
        spaceId: 1,
        title: "Old logo on receipts",
        updatedAt: "2026-12-05T10:00:00Z",
        isOlderDone: true,
        workItem: makeSummary({
          threadId: 361,
          key: "OS-361",
          stage: "done",
          closureKind: "manual",
          firstDoneAt: "2026-12-05T10:00:00Z",
          latestStatusEvent: { id: 2, kind: "manual_close", actor: { kind: "human", displayName: "Owner" }, at: "2026-12-05T10:00:00Z" },
        }),
      },
      {
        threadId: 419,
        spaceId: 1,
        title: "Push alerts stop overnight on iPhone",
        updatedAt: "2026-12-26T09:00:00Z",
        isOlderDone: false,
        workItem: makeSummary({ threadId: 419, key: "OS-419", stage: "in_review" }),
      },
    ];
    const preSearch = projectPr5OlderIssues(hits, { query: "", nowMs: NOW_MS });
    expect(preSearch.map((r) => r.key)).toEqual(["OS-368", "OS-361"]);
    expect(preSearch[0]!.subtitle).toBe("Cancelled December 8");
    expect(preSearch[1]!.subtitle).toBe("Closed by hand December 5");
    assertNoPr5ForbiddenStrings(JSON.stringify(preSearch));

    const board = projectIssuesBoard([], { spaceId: 1, includeBacklog: false, doneWindowDays: 14, nowMs: NOW_MS });
    expect(computePr5BoardCounts(board)).toEqual({ todo: 0, working: 0, inReview: 0, done: 0, openTotal: 0, needsYouCount: 0 });
  });

  it("joins titles and decisions from threads and legacy issues", () => {
    const meta = buildWorkItemMetaIndex({
      threads: [
        {
          id: 422,
          handle: "thread-422",
          title: "Pick a search vendor",
          channelId: 5,
          spaceId: 1,
          status: "working",
          statusLabel: "Working",
          statusSummary: "Waiting for your pick",
          surface: "room",
          threadGroup: "active",
          threadState: "working",
          updatedAt: "2026-12-25T10:00:00Z",
          activity: "idle",
          createdAt: "2026-12-25T10:00:00Z",
          workItem: makeSummary({ threadId: 422, key: "OS-422", stage: "in_review", needsYou: true }),
        },
      ],
      issues: [
        {
          id: 422,
          key: "OS-422",
          title: "Pick a search vendor",
          threadRoom: 422,
          priority: 2,
          today: false,
          updated: "2026-12-25T10:00:00Z",
          status: "waiting",
          owner: "assistant",
          decision: { question: "Typesense or Algolia?", context: "Both passed the trial.", options: ["Typesense", "Algolia"] },
        },
      ],
    });
    expect(meta.byThreadId.get(422)?.decision?.question).toBe("Typesense or Algolia?");
  });

  it("renders parent-level proof rows (excluding owner_accepted), emits Merge not confirmed for zero-child in_review, and shows rule", () => {
    const withArtifactAndCustom = projectPr5IssueDetail(
      {
        ...makeSummary({ threadId: 700, key: "OS-700", stage: "in_review", lead: theo }),
        children: [],
        proofChecks: [
          { id: 1, kind: "artifact_attached", label: "QA report", required: true, status: "pending" },
          { id: 2, kind: "custom", label: "Rollout note written", required: true, status: "pending" },
          { id: 3, kind: "owner_accepted", label: "Accepted by you", required: true, status: "pending" },
          { id: 4, kind: "pr_merged", label: "OS-PR-4", required: true, status: "pending" },
        ],
        evidence: [],
        regressionLinks: [],
        statusHistory: [],
      },
      undefined,
      { nowMs: NOW_MS },
    );

    expect(withArtifactAndCustom.parentProofRows.map((r) => r.label)).toEqual([
      "QA report not attached yet",
      "Rollout note written",
      "Merge not confirmed",
    ]);
    expect(withArtifactAndCustom.parentProofRows[0]?.waivable).toBe(true);
    expect(withArtifactAndCustom.parentProofRows[2]?.waivable).toBe(false);
    expect(withArtifactAndCustom.showRuleBeforeFinish).toBe(true);
    assertNoPr5ForbiddenStrings(JSON.stringify(withArtifactAndCustom));

    // When child parts exist, parent code check does NOT duplicate "Merge not confirmed" onto parentProofRows.
    const withChild = projectPr5IssueDetail(
      {
        ...makeSummary({ threadId: 701, key: "OS-701", stage: "in_review", lead: theo }),
        children: [
          {
            threadId: 702,
            key: "OS-702",
            title: "Ship fix",
            stage: "in_review",
            childRequired: true,
            lead: theo,
            dependsOnChildIds: [],
            proofChecks: [{ id: 10, kind: "pr_merged", label: "code merge", required: true, status: "pending" }],
          },
        ],
        proofChecks: [{ id: 11, kind: "pr_merged", label: "parent code", required: true, status: "pending" }],
        evidence: [],
        regressionLinks: [],
        statusHistory: [],
      },
      undefined,
      { nowMs: NOW_MS },
    );
    expect(withChild.parentProofRows).toEqual([]);
  });

  it("handles owner-acceptance summary guard, generic needsYou cards, canceled stageIndex, ownerAccepted subtitles, ThreadDetail artifacts, and backlog close guard", () => {
    // Broad fallback removed: 1 missing non-owner check does NOT claim "accept it"
    const failedNonOwnerCard = projectPr5BoardCard(
      makeSummary({
        threadId: 710,
        key: "OS-710",
        stage: "in_review",
        needsYou: true,
        proofSummary: {
          requiredTotal: 2,
          requiredPassed: 1,
          requiredFailed: 1,
          requiredWaived: 0,
          childrenRequiredTotal: 0,
          childrenDone: 0,
          childrenCanceled: 0,
          nextMissingProof: "qa report missing",
        },
      }),
      undefined,
      { nowMs: NOW_MS },
    );
    expect(failedNonOwnerCard.statusText).not.toContain("accept it");
    expect(failedNonOwnerCard.isNeedsYou).toBe(true);
    expect(failedNonOwnerCard.statusText).toBe("Needs your input");

    // Open required children prevent claiming only owner acceptance is missing
    const openChildCard = projectPr5BoardCard(
      makeSummary({
        threadId: 711,
        key: "OS-711",
        stage: "in_review",
        needsYou: true,
        proofSummary: {
          requiredTotal: 1,
          requiredPassed: 0,
          requiredFailed: 0,
          requiredWaived: 0,
          childrenRequiredTotal: 1,
          childrenDone: 0,
          childrenCanceled: 0,
          nextMissingProof: "owner acceptance",
        },
      }),
      {
        threadId: 711,
        key: "OS-711",
        title: "Wait for child",
        taskId: null,
        decision: null,
        action: "Review test notes",
        artifacts: [],
        roomLastAt: null,
      },
      { nowMs: NOW_MS },
    );
    expect(openChildCard.statusText).toBe("Needs you: Review test notes");
    expect(openChildCard.isAmberCard).toBe(true);

    // stageIndexOf("canceled") === -1 and transition to canceled says "Moved to Cancelled"
    const canceledDetail = projectPr5IssueDetail(
      {
        ...makeSummary({
          threadId: 712,
          key: "OS-712",
          stage: "canceled",
          latestStatusEvent: {
            id: 21,
            kind: "status_changed",
            fromStatus: "working",
            toStatus: "canceled",
            actor: { kind: "human", displayName: "Owner" },
            at: "2026-12-26T12:00:00Z",
          },
        }),
        children: [],
        proofChecks: [],
        evidence: [],
        regressionLinks: [],
        statusHistory: [],
      },
      undefined,
      { nowMs: NOW_MS },
    );
    expect(canceledDetail.stageIndex).toBe(-1);
    expect(canceledDetail.lastMoveLine).toContain("Moved to Cancelled");
    expect(canceledDetail.lastMoveLine).not.toContain("Moved back to Cancelled");

    // ownerAcceptedRow subtitle for 0, 1, 2, 3 active parts
    const mkChild = (id: number): WorkItemChildView => ({
      threadId: id,
      key: `OS-${id}`,
      title: `Part ${id}`,
      stage: "working",
      childRequired: true,
      lead: theo,
      dependsOnChildIds: [],
    });
    const mkOwnerDetail = (count: number): WorkItemDetail => ({
      ...makeSummary({ threadId: 720 + count, key: `OS-${720 + count}`, stage: "working" }),
      children: Array.from({ length: count }, (_, idx) => mkChild(800 + idx)),
      proofChecks: [{ id: 99, kind: "owner_accepted", label: "Accepted by you", required: true, status: "pending" }],
      evidence: [],
      regressionLinks: [],
      statusHistory: [],
    });
    expect(projectPr5IssueDetail(mkOwnerDetail(0), undefined, { nowMs: NOW_MS }).ownerAcceptedRow?.subtitle).toBe(
      "After the work is finished",
    );
    expect(projectPr5IssueDetail(mkOwnerDetail(1), undefined, { nowMs: NOW_MS }).ownerAcceptedRow?.subtitle).toBe(
      "After the part is finished",
    );
    expect(projectPr5IssueDetail(mkOwnerDetail(2), undefined, { nowMs: NOW_MS }).ownerAcceptedRow?.subtitle).toBe(
      "After both parts are finished",
    );
    expect(projectPr5IssueDetail(mkOwnerDetail(3), undefined, { nowMs: NOW_MS }).ownerAcceptedRow?.subtitle).toBe(
      "After all three parts are finished",
    );

    // buildWorkItemMetaIndex hydrates artifacts from ThreadDetail.artifacts
    const metaFromDetail = buildWorkItemMetaIndex({
      threads: [
        {
          id: 730,
          handle: "thread-730",
          title: "Artifacts check",
          channelId: 5,
          spaceId: 1,
          status: "working",
          statusLabel: "Working",
          statusSummary: "Working",
          surface: "room",
          threadGroup: "active",
          threadState: "working",
          updatedAt: "2026-12-25T10:00:00Z",
          activity: "idle",
          createdAt: "2026-12-25T10:00:00Z",
          artifacts: [{ id: 1, name: "report.pdf", url: "/files/report.pdf", kind: "pdf", at: "2026-12-25T10:00:00Z" }],
        },
      ],
    });
    expect(metaFromDetail.byThreadId.get(730)?.artifacts).toEqual([
      { id: 1, name: "report.pdf", url: "/files/report.pdf", kind: "pdf", at: "2026-12-25T10:00:00Z" },
    ]);

    // backlog stage never offers "Close by hand"
    const backlogDetail = projectPr5IssueDetail(
      {
        ...makeSummary({ threadId: 731, key: "OS-731", stage: "backlog" }),
        children: [],
        proofChecks: [],
        evidence: [],
        regressionLinks: [],
        statusHistory: [],
      },
      undefined,
      { nowMs: NOW_MS },
    );
    expect(backlogDetail.finishRow.showCloseByHand).toBe(false);
  });

  it("projectLegacyOlderIssuesFallback requires threadRoom and excludes recent Done pre-search", () => {
    const rows = projectLegacyOlderIssuesFallback(
      [
        {
          id: 101,
          key: "OS-101",
          title: "No room linked",
          threadRoom: null,
          priority: 2,
          today: false,
          updated: "2026-11-01T10:00:00Z",
          doneAt: "2026-11-01T10:00:00Z",
          status: "done",
          owner: "assistant",
          spaceId: 1,
        },
        {
          id: 102,
          key: "OS-102",
          title: "Recent done inside 14d",
          threadRoom: 902,
          priority: 2,
          today: false,
          updated: "2026-12-24T10:00:00Z",
          doneAt: "2026-12-24T10:00:00Z",
          status: "done",
          owner: "assistant",
          spaceId: 1,
        },
        {
          id: 103,
          key: "OS-103",
          title: "Old done beyond 14d",
          threadRoom: 903,
          priority: 2,
          today: false,
          updated: "2026-12-01T10:00:00Z",
          doneAt: "2026-12-01T10:00:00Z",
          status: "done",
          owner: "assistant",
          spaceId: 1,
        },
        {
          id: 104,
          key: "OS-104",
          title: "Cancelled legacy item",
          threadRoom: 904,
          priority: 2,
          today: false,
          updated: "2026-12-25T10:00:00Z",
          status: "canceled",
          owner: "assistant",
          spaceId: 1,
        },
      ],
      { spaceId: 1, query: "", doneWindowDays: 14, nowMs: NOW_MS },
    );

    expect(rows.map((r) => r.threadId)).toEqual([903, 904]);

    const searched = projectLegacyOlderIssuesFallback(
      [
        {
          id: 101,
          key: "OS-101",
          title: "Recent match no room",
          threadRoom: null,
          priority: 2,
          today: false,
          updated: "2026-12-25T10:00:00Z",
          status: "done",
          owner: "assistant",
          spaceId: 1,
        },
        {
          id: 102,
          key: "OS-102",
          title: "Recent match with room",
          threadRoom: 902,
          priority: 2,
          today: false,
          updated: "2026-12-24T10:00:00Z",
          doneAt: "2026-12-24T10:00:00Z",
          status: "done",
          owner: "assistant",
          spaceId: 1,
        },
      ],
      { spaceId: 1, query: "Recent match", doneWindowDays: 14, nowMs: NOW_MS },
    );
    expect(searched.map((r) => r.threadId)).toEqual([902]);
  });
});
