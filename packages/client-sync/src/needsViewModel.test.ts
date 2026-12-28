import { ApiError } from "@opensecond/client-api";
import { describe, expect, it } from "vitest";
import * as clientSync from "./index";
import {
  HORIZON_RANK,
  classifyNeedsRiskTier,
  compareNeedsHorizon,
  countPendingNeeds,
  formatDecisionFailureReason,
  inferDecisionGate,
  isPendingApprovalState,
  matchesDecisionWeightFilter,
  type NeedsHorizon,
} from "./needsViewModel";

describe("needsViewModel", () => {
  it("re-exports needs helpers from the package barrel", () => {
    expect(clientSync.HORIZON_RANK).toBe(HORIZON_RANK);
    expect(clientSync.classifyNeedsRiskTier).toBe(classifyNeedsRiskTier);
    expect(clientSync.inferDecisionGate).toBe(inferDecisionGate);
    expect(clientSync.compareNeedsHorizon).toBe(compareNeedsHorizon);
    expect(clientSync.matchesDecisionWeightFilter).toBe(matchesDecisionWeightFilter);
    expect(clientSync.isPendingApprovalState).toBe(isPendingApprovalState);
    expect(clientSync.formatDecisionFailureReason).toBe(formatDecisionFailureReason);
    expect(clientSync.countPendingNeeds).toBe(countPendingNeeds);
  });

  it("orders needs horizons from blocking to later", () => {
    const unsorted: NeedsHorizon[] = ["later", "week", "blocking", "month", "today"];
    expect([...unsorted].sort(compareNeedsHorizon)).toEqual(["blocking", "today", "week", "month", "later"]);
    expect(HORIZON_RANK).toEqual({ blocking: 0, today: 1, week: 2, month: 3, later: 4 });
  });

  it("infers decision gates for approvals and tasks", () => {
    expect(inferDecisionGate({ source: "approval", approval: { kind: "deploy" } })).toBe("verify");
    expect(inferDecisionGate({ source: "approval", approval: { kind: "merge" } })).toBe("verify");
    expect(
      inferDecisionGate({
        source: "approval",
        approval: { kind: "other", summary: "Review release notes", target: "changelog" },
      }),
    ).toBe("verify");
    expect(inferDecisionGate({ source: "approval", approval: { kind: "post", summary: "Publish post", target: "blog" } })).toBe("approve");
    expect(inferDecisionGate({ source: "approval", approval: { kind: "payment", amountCents: 1200 } })).toBe("approve");

    expect(inferDecisionGate({ source: "task", decision: { choices: [{ label: "A" }] } })).toBe("choose");
    expect(inferDecisionGate({ source: "task", decision: { draft: "Hello team" } })).toBe("approve");
    expect(inferDecisionGate({ source: "task", needKind: "do" })).toBe("handoff");
    expect(inferDecisionGate({ source: "task", needKind: "choose" })).toBe("choose");
    expect(inferDecisionGate({ source: "task", needKind: "approve", title: "Audit checklist before launch" })).toBe("verify");
    expect(
      inferDecisionGate({
        source: "task",
        needKind: "approve",
        title: "Audit checklist before launch",
        decision: { draft: "Launch message" },
      }),
    ).toBe("approve");
  });

  it("classifies risk tiers for approvals and tasks", () => {
    expect(
      classifyNeedsRiskTier({
        source: "approval",
        approval: { kind: "payment", amountCents: 123_450, amountCurrency: "eur" },
      }),
    ).toEqual({ tier: 3, reason: "Payment authorization (1,234.50 EUR)" });

    expect(classifyNeedsRiskTier({ source: "approval", approval: { kind: "payment" } })).toEqual({
      tier: 3,
      reason: "Payment authorization",
    });

    expect(classifyNeedsRiskTier({ source: "approval", approval: { kind: "post", amountCents: 500 } })).toEqual({
      tier: 3,
      reason: "Payment authorization (5.00)",
    });

    for (const kind of ["credential", "secret", "account_security"] as const) {
      expect(classifyNeedsRiskTier({ source: "approval", approval: { kind } })).toEqual({
        tier: 3,
        reason: "Credentials & account security",
      });
    }

    expect(classifyNeedsRiskTier({ source: "approval", approval: { kind: "as_owner" } })).toEqual({
      tier: 3,
      reason: "Action taken in your name",
    });

    expect(classifyNeedsRiskTier({ source: "approval", approval: { kind: "other", summary: "Delete production database" } })).toEqual({
      tier: 3,
      reason: "Destructive or irreversible action",
    });
    expect(classifyNeedsRiskTier({ source: "approval", approval: { kind: "other", summary: "Monthly billing invoice" } })).toEqual({
      tier: 3,
      reason: "Financial spend commitment",
    });
    expect(classifyNeedsRiskTier({ source: "approval", approval: { kind: "other", summary: "Update account security settings" } })).toEqual(
      { tier: 3, reason: "Security & credential change" },
    );
    expect(classifyNeedsRiskTier({ source: "approval", approval: { kind: "post", summary: "Share update" } })).toEqual({
      tier: 2,
      reason: null,
    });

    expect(classifyNeedsRiskTier({ source: "task", gate: "approve", title: "Purge old cache permanently" })).toEqual({
      tier: 3,
      reason: "Destructive or irreversible action",
    });
    expect(classifyNeedsRiskTier({ source: "task", gate: "approve", title: "Approve $49.99 subscription" })).toEqual({
      tier: 3,
      reason: "Financial spend commitment",
    });
    expect(classifyNeedsRiskTier({ source: "task", gate: "choose", title: "Compare $49.99 subscription plans" })).toEqual({
      tier: 2,
      reason: null,
    });
    expect(classifyNeedsRiskTier({ source: "task", gate: "approve", title: "Rotate SSH key on server" })).toEqual({
      tier: 3,
      reason: "Credentials & account security",
    });
    expect(classifyNeedsRiskTier({ source: "task", gate: "handoff", title: "Rotate SSH key on server" })).toEqual({
      tier: 2,
      reason: null,
    });
  });

  it("matches decision weight filters accurately", () => {
    expect(matchesDecisionWeightFilter({ tier: 2, gate: "approve" }, "all")).toBe(true);
    expect(matchesDecisionWeightFilter({ tier: 2, gate: "approve" }, "quick")).toBe(true);
    expect(matchesDecisionWeightFilter({ tier: 2, gate: "verify" }, "quick")).toBe(true);
    expect(matchesDecisionWeightFilter({ tier: 2, gate: "approve" }, "choices")).toBe(false);

    expect(matchesDecisionWeightFilter({ tier: 2, gate: "choose" }, "choices")).toBe(true);
    expect(matchesDecisionWeightFilter({ tier: 2, gate: "choose" }, "quick")).toBe(false);

    expect(matchesDecisionWeightFilter({ tier: 3, gate: "approve" }, "only-you")).toBe(true);
    expect(matchesDecisionWeightFilter({ tier: 3, gate: "choose" }, "only-you")).toBe(true);
    expect(matchesDecisionWeightFilter({ tier: 2, gate: "handoff" }, "only-you")).toBe(true);
    expect(matchesDecisionWeightFilter({ tier: 2, gate: "handoff" }, "quick")).toBe(false);
  });

  it("checks pending approval states case-insensitively", () => {
    expect(isPendingApprovalState("pending")).toBe(true);
    expect(isPendingApprovalState(" PENDING ")).toBe(true);
    expect(isPendingApprovalState("approved")).toBe(false);
    expect(isPendingApprovalState("rejected")).toBe(false);
    expect(isPendingApprovalState("expired")).toBe(false);
    expect(isPendingApprovalState(null)).toBe(false);
    expect(isPendingApprovalState(undefined)).toBe(false);
  });

  it("formats decision failure reasons for ApiError, structural errors, and unknown errors", () => {
    expect(formatDecisionFailureReason(new ApiError(409, "conflict"))).toEqual({
      message: "This request changed or was already decided, so nothing was done. Here it is as it is now.",
      refresh: true,
    });
    expect(formatDecisionFailureReason(new ApiError(404, "missing"))).toEqual({
      message: "This request is gone.",
      refresh: true,
    });
    expect(formatDecisionFailureReason(new ApiError(0, "offline"))).toEqual({
      message: "Couldn't reach OpenSecond: it may or may not have gone through. Here it is as the server has it.",
      refresh: true,
    });
    expect(formatDecisionFailureReason(new ApiError(400, "invalid hash"))).toEqual({
      message: "Not done: invalid hash",
      refresh: true,
    });
    expect(formatDecisionFailureReason({ status: 409 })).toEqual({
      message: "This request changed or was already decided, so nothing was done. Here it is as it is now.",
      refresh: true,
    });
    expect(formatDecisionFailureReason({ status: 500 })).toEqual({
      message: "Not done: HTTP 500",
      refresh: true,
    });
    expect(formatDecisionFailureReason(new Error("boom"))).toEqual({
      message: "Not done: boom",
      refresh: false,
    });
    expect(formatDecisionFailureReason("unexpected")).toEqual({
      message: "Not done: unexpected",
      refresh: false,
    });
  });

  it("counts pending needs while excluding later, deferred, paused, resolved, and duplicate items", () => {
    expect(countPendingNeeds(null)).toBe(0);
    expect(countPendingNeeds(undefined)).toBe(0);
    expect(
      countPendingNeeds({
        items: [
          { id: "task-1", horizon: "blocking" },
          { id: "task-2", horizon: "today" },
          { id: "task-3", horizon: "later" },
          { id: "task-4", horizon: "week", deferred: true },
          { id: "task-5", horizon: "week", paused: true },
          { id: "task-6", horizon: "today" },
          { id: "approval-10", horizon: "today" },
          { id: "approval-11", horizon: "later" },
        ],
        approvals: [
          { id: 10, state: "pending", waitsOnOwner: true },
          { id: 11, state: "pending", waitsOnOwner: true },
          { id: 12, state: "pending", waitsOnOwner: true },
          { id: 13, state: "pending", waitsOnOwner: false },
          { id: 14, state: "approved", waitsOnOwner: true },
          { id: 15, state: "pending" },
        ],
        resolvedIds: new Set(["task-6"]),
      }),
    ).toBe(5);
  });
});
