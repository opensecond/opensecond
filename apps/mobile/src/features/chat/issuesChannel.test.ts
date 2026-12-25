import { describe, expect, it } from "vitest";
import type { AgentRow, Issue } from "@/api";
import { ISSUES_CHANNEL_DEFAULT_ICON, findLocalDuplicates, isIssuesChannel, issueQuickChips, issuesChannelSummary } from "./issuesChannel";

const issue = (id: number, extra: Partial<Issue> = {}): Issue => ({
  id,
  key: `T-${id}`,
  title: `Issue ${id}`,
  owner: "assistant",
  status: "todo",
  priority: 2,
  today: false,
  updated: "2026-12-24T12:00:00Z",
  ...extra,
});

describe("issuesChannel helpers", () => {
  it("detects ongoing # issues channels and never task threads or DMs", () => {
    expect(isIssuesChannel({ name: "issues", task: null, kind: "ongoing" })).toBe(true);
    expect(isIssuesChannel({ name: "  Issues ", task: null, kind: "ongoing" })).toBe(true);
    expect(isIssuesChannel({ name: "issues", task: 5, kind: "bounded" })).toBe(false);
    expect(isIssuesChannel({ name: "issues", task: null, kind: "direct" })).toBe(false);
    expect(ISSUES_CHANNEL_DEFAULT_ICON).toEqual({ kind: "geometry", shape: "concentric", color: "#0284C7" });
  });

  it("summarizes live open and waiting issue counts per Space", () => {
    const items = [
      issue(1, { status: "waiting", spaceId: 1 }),
      issue(2, { status: "working", spaceId: 1 }),
      issue(3, { status: "done", spaceId: 1 }),
      issue(4, { status: "waiting", spaceId: 2 }),
    ];
    expect(issuesChannelSummary(items, new Set(), 1)).toEqual({ openCount: 2, needsCount: 1, preview: "1 needs you, 2 open" });
    expect(issuesChannelSummary(items, new Set([1]), 1)).toEqual({
      openCount: 2,
      needsCount: 0,
      preview: "2 open, nothing needs you",
    });
    expect(issuesChannelSummary([], new Set(), 1)).toEqual({ openCount: 0, needsCount: 0, preview: "No open issues" });
  });

  it("builds quick-ask chips including the first enabled teammate", () => {
    const agents: AgentRow[] = [
      { id: "main", name: "Spark", principal: "You", room: 1, enabled: true, pendingApprovals: 0 },
      { id: "maya", name: "Maya", principal: "You", room: 2, enabled: true, pendingApprovals: 0 },
    ];
    expect(issueQuickChips(agents)).toEqual(["What is open?", "What needs me?", "What shipped?", "What is Maya on?"]);
    expect(issueQuickChips(undefined)).toEqual(["What is open?", "What needs me?", "What shipped?"]);
  });

  it("detects duplicate open issues and skips closed ones", () => {
    const items = [
      issue(10, { title: "Stripe webhook retry fails on timeout", status: "working", spaceId: 1 }),
      issue(11, { title: "Billing email template typo", status: "done", spaceId: 1 }),
    ];
    expect(findLocalDuplicates("Stripe webhook keeps failing on timeout", items, 1).map((d) => d.id)).toEqual([10]);
    expect(findLocalDuplicates("Billing email template typo", items, 1)).toEqual([]);
  });
});
