import { describe, expect, it } from "vitest";
import { ASSISTANT, taskKey, type Approval, type Issue, type OpenSecondState, type Project, type WorkRow } from "@/api";
import { buildNeedsItems, type NeedsItem } from "./model";
import { askerOf, cardMeta, holdHint, holdingNote, nextCardLines } from "./waiting";

const now = new Date("2026-12-04T06:00:00Z");
const projects: Project[] = [
  { id: 1, name: "Toronto trip", priority: 1, kind: "deliverable", hard: false, status: "active", open: 2, doneWeek: 0, hoursLeft: 0 },
];

function approval(over: Partial<Approval> = {}): Approval {
  return {
    id: 7,
    agent: "travel-scout",
    agentName: "Maya",
    kind: "payment",
    target: "Northstar Air",
    summary: "Book the 8:05 AM flight to Toronto",
    payloadHash: "8f4e2a1c90b7d3188f4e2a1c90b7d3188f4e2a1c90b7d3188f4e2a1c90b7d318",
    approver: "owner",
    waitsOnOwner: true,
    amountCents: 24_800,
    amountCurrency: "USD",
    state: "pending",
    createdAt: "2026-12-04T05:58:00Z",
    ...over,
  };
}

function approvalItem(over: Partial<Approval> = {}): NeedsItem {
  const state = { projects, issues: [], working: [], approvals: [approval(over)] } as unknown as OpenSecondState;
  return buildNeedsItems(state, new Set(), now).active[0]!;
}

function taskItem(who: string | undefined, stale = false): NeedsItem {
  const issue: Issue = {
    id: 9,
    key: taskKey(9),
    title: "Pick a hotel",
    owner: ASSISTANT,
    status: "waiting",
    priority: 1,
    today: true,
    pid: 1,
    updated: "2026-12-04T05:55:00Z",
    decision: { question: "Which hotel?", options: ["Lakeshore Inn", "Northstar Suites"], context: "Both are near the venue." },
  };
  const row: WorkRow = {
    id: "t9",
    kind: "task",
    task: 9,
    pid: 1,
    title: issue.title,
    who: who as string,
    state: "waiting",
    need: "choose",
    action: "Pick a hotel",
    checked: stale ? "2026-11-01T05:55:00Z" : "2026-12-04T05:55:00Z",
  };
  const state = { projects, issues: [issue], working: [row] } as unknown as OpenSecondState;
  return buildNeedsItems(state, new Set(), now).active[0]!;
}

describe("the Waiting deck's words around a card", () => {
  it("puts the asker's face over the card: your own assistant is the lead, another teammate gets its cast role", () => {
    expect(askerOf(taskItem("Alex"), "Alex")).toEqual({ name: "Alex", role: "lead" });
    // A row the server sent without its asker is your own assistant's.
    expect(askerOf(taskItem(undefined), "Alex")).toEqual({ name: "Alex", role: "lead" });
    const other = askerOf(taskItem("Code reviewer"), "Alex");
    expect(other.name).toBe("Code reviewer");
    expect(other.role).toBe("coder");
    const payer = askerOf(approvalItem(), "Alex");
    expect(payer.name).toBe("Maya");
    expect(payer.role).toBe("scout");
  });

  it("writes the meta line as who asks and for which project, with a stale ask's warning", () => {
    const item = taskItem("Alex");
    expect(cardMeta(item, "Alex", true)).toBe("Alex · Toronto trip");
    expect(cardMeta(item, "Alex", false)).toBe("Alex");
    expect(cardMeta({ ...item, stale: true }, "Alex", true)).toBe("Alex · Toronto trip · may be outdated");
  });

  it("says what a hold does: pays the amount for a payment, approves or confirms otherwise", () => {
    expect(holdHint(approvalItem())).toBe("Press and hold to pay 248.00 USD");
    expect(holdingNote(approvalItem())).toBe("Let go to cancel. Nothing is charged yet.");
    expect(holdHint(approvalItem({ kind: "secret", amountCents: null, amountCurrency: null }))).toBe("Press and hold to approve");
    expect(holdingNote(approvalItem({ kind: "secret", amountCents: null, amountCurrency: null }))).toBe(
      "Let go to cancel. Nothing is sent yet.",
    );
    expect(holdHint(taskItem("Alex"))).toBe("Press and hold to confirm");
  });

  it("gives the next card's compact row its question and why it waits, or its project", () => {
    expect(nextCardLines(taskItem("Alex"))).toEqual({ title: "Pick a hotel", subtitle: "Both are near the venue." });
    const item = taskItem("Alex");
    expect(nextCardLines({ ...item, whyNow: null })).toEqual({ title: "Pick a hotel", subtitle: "Toronto trip" });
  });
});
