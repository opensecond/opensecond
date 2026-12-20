import { describe, expect, it } from "vitest";
import type { RoomThread } from "./roomThreads";
import { THREADS_CONTEXT_TABS, contextFacts, inlinePlan, threadLine, workingThread } from "./threadsContext";

const thread = (id: string, extra: Partial<RoomThread> = {}): RoomThread => ({
  id,
  task: null,
  session: null,
  key: id,
  title: id,
  status: "working",
  policy: "direct",
  running: false,
  waiting: false,
  finished: false,
  step: null,
  planDone: null,
  planTotal: null,
  place: null,
  threadRoom: null,
  lastAt: null,
  ...extra,
});

describe("Threads | Context", () => {
  it("has the two sides the desktop's right pane has, Threads first", () => {
    expect(THREADS_CONTEXT_TABS.map((t) => t.label)).toEqual(["Threads", "Context"]);
  });

  it("finds the thread working now, to draw its plan inline", () => {
    expect(workingThread([thread("a", { waiting: true }), thread("b", { running: true })])?.id).toBe("b");
    expect(workingThread([thread("a")])).toBeNull();
  });

  it("ticks the live plan as a checklist: done, on it now, still to do, skipped and failed", () => {
    expect(
      inlinePlan([
        { id: "1", title: "Read the repo", status: "done" },
        { id: "2", title: "Write tests", status: "in_progress", activeLabel: "Writing tests" },
        { id: "3", title: "Open a PR", status: "pending" },
        { id: "4", title: "Old idea", status: "skipped" },
        { id: "5", title: "Deploy", status: "failed" },
      ]),
    ).toEqual([
      { id: "1", title: "Read the repo", mark: "done" },
      { id: "2", title: "Writing tests", mark: "doing" },
      { id: "3", title: "Open a PR", mark: "todo" },
      { id: "4", title: "Old idea", mark: "skipped" },
      { id: "5", title: "Deploy", mark: "failed" },
    ]);
    expect(inlinePlan(undefined)).toEqual([]);
  });

  it("says what each thread is on, its ticks and where it runs", () => {
    expect(threadLine(thread("a", { running: true, step: "Writing tests", planDone: 2, planTotal: 5, place: "Laptop" }))).toBe(
      "Writing tests · 2/5 · Laptop",
    );
    expect(threadLine(thread("a", { waiting: true, step: "x" }))).toBe("Waiting on you");
    expect(threadLine(thread("a", { finished: true }))).toBe("Finished");
  });

  it("lists the Context side's facts, leaving out what isn't known", () => {
    expect(contextFacts({ usage: null })).toEqual([]);
    const facts = contextFacts({
      usage: { usedTokens: 50_000, maxTokens: 200_000, percent: 25, model: "big-model" } as never,
      space: "Work",
      agents: ["Juniper", "Builder"],
    });
    expect(facts.map((f) => f.label)).toEqual(["Space", "Teammates here", "Conversation memory", "Model"]);
    expect(facts[2]!.value).toMatch(/^25% · /);
  });
});
