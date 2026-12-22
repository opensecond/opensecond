import { describe, expect, it } from "vitest";
import { ASSISTANT, OWNER, type Issue } from "@/api";
import {
  composerPlaceholder,
  conversation,
  elapsedWords,
  isConversationMoment,
  isLogArtifact,
  isSystemMoment,
  resultCallouts,
  resultText,
  ringFraction,
  stepMeta,
  threadPrimary,
  threadState,
  threadStateLabel,
  splitHistory,
  splitOutputs,
} from "./threadState";

type T = Pick<Issue, "status" | "live" | "plan" | "decision">;
const running = { state: "running", alarm: false };

describe("a task thread's one state", () => {
  it("treats a stale overlay without an active run over a complete plan as ready for review", () => {
    const finished: T = { status: "working", live: running, plan: { done: 5, total: 5 } };
    expect(threadState(finished)).toBe("ready");
    expect(threadStateLabel(finished)).toBe("Ready for review");
    expect(threadPrimary(finished)).toBe("markDone");
  });

  it("keeps an actively running session or worker in working even after the last plan step is ticked", () => {
    const activeRun: T = {
      status: "working",
      live: {
        state: "running",
        alarm: false,
        run: { machine: "runner", thread: "r-1234", worker: false },
      },
      plan: { done: 5, total: 5 },
    };
    expect(threadState(activeRun)).toBe("running");
    expect(threadStateLabel(activeRun)).toBe("Working");
    expect(threadPrimary(activeRun)).toBe("stop");
  });

  it("treats active watch and detached unit runners as working even when the plan is complete", () => {
    const watched: T = {
      status: "working",
      live: {
        state: "scheduled",
        alarm: false,
        runner: "watch:9",
        watch: { id: 9, title: "CI checks", nextAt: "2026-12-09T12:05:00Z", every: 5 },
      },
      plan: { done: 4, total: 4 },
    };
    const unit: T = {
      status: "working",
      live: { state: "running", alarm: false, runner: "unit:deploy-job" },
      plan: { done: 3, total: 3 },
    };
    expect(threadState(watched)).toBe("running");
    expect(threadStateLabel(watched)).toBe("Working");
    expect(threadState(unit)).toBe("running");
    expect(threadStateLabel(unit)).toBe("Working");
  });

  it("runs while live and open (with steps left or an active run); Stop is offered only then", () => {
    const live: T = { status: "working", live: running, plan: { done: 3, total: 5 } };
    expect(threadState(live)).toBe("running");
    expect(threadStateLabel(live)).toBe("Working");
    expect(threadPrimary(live)).toBe("stop");
    const idle: T = { status: "todo", live: { state: "todo", alarm: false }, plan: { done: 1, total: 5 } };
    expect(threadState(idle)).toBe("ready");
    expect(threadStateLabel(idle)).toBe("Not running");
    expect(threadPrimary(idle)).not.toBe("stop");
  });

  it("reads waiting, done and failed before anything else", () => {
    expect(threadState({ status: "waiting", live: running, plan: null })).toBe("waiting");
    expect(threadPrimary({ status: "waiting", live: null, plan: null, decision: { question: "Ship?", options: ["Ship"] } })).toBe("decide");
    expect(threadState({ status: "done", live: running, plan: { done: 2, total: 5 } })).toBe("done");
    expect(threadPrimary({ status: "done", live: null, plan: null })).toBe("reopen");
    expect(threadState({ status: "working", live: { state: "failed", alarm: true }, plan: null })).toBe("failed");
    expect(threadStateLabel({ status: "working", live: { state: "crashed", alarm: true }, plan: null })).toBe("Failed");
  });

  it("trusts canonical server threadState and statusLabel without local heuristic drift", () => {
    const task: T = {
      status: "todo",
      live: {
        state: "todo",
        alarm: false,
        threadState: "running",
        statusLabel: "Working",
      },
      plan: { done: 4, total: 4 },
    };
    expect(threadState(task)).toBe("running");
    expect(threadStateLabel(task)).toBe("Working");
    expect(threadPrimary(task)).toBe("stop");
    expect(threadPrimary({ status: "canceled", live: { state: "done", alarm: false, threadState: "done" }, plan: null })).toBeNull();
  });
});

describe("the progress ring's arc", () => {
  it("fills done of total, keeps a sliver while running, shows real progress while waiting, and is full once done", () => {
    expect(ringFraction(2, 5, "running")).toBeCloseTo(0.4);
    expect(ringFraction(0, 5, "running")).toBeCloseTo(0.12);
    expect(ringFraction(0, 5, "waiting")).toBe(0);
    expect(ringFraction(0, 0, "waiting")).toBe(0);
    expect(ringFraction(1, 4, "waiting")).toBeCloseTo(0.25);
    expect(ringFraction(0, 5, "idle")).toBe(0);
    expect(ringFraction(1, 4, "done")).toBe(1);
  });
});

describe("the result and the trace", () => {
  it("takes the assistant's latest word as the result, skipping the system's bookkeeping", () => {
    const history = [
      { at: "1", who: ASSISTANT, text: "Created by the assistant" },
      { at: "2", who: ASSISTANT, text: "Draft is ready.\n- [confirm] the launch date\n- links checked" },
      { at: "3", who: ASSISTANT, text: "Plan set: 5 steps" },
      { at: "4", who: ASSISTANT, text: "Ticked step 5" },
      { at: "5", who: OWNER, text: "Thanks" },
    ];
    const text = resultText({ last: null }, history);
    expect(text).toContain("Draft is ready.");
    expect(resultCallouts(text)).toEqual(["the launch date"]);
    expect(isSystemMoment({ text: "Plan set: 5 steps" })).toBe(true);
    expect(isSystemMoment({ text: "Draft is ready." })).toBe(false);
    expect(resultText({ last: "Shipped it" }, [])).toBe("Shipped it");
  });

  it("speaks plainly in the composer and the hero's meta line", () => {
    expect(composerPlaceholder("running")).toBe("Steer this task...");
    expect(composerPlaceholder("ready")).toBe("Ask for a revision or follow up...");
    expect(composerPlaceholder("done")).toBe("Ask for a revision or follow up...");
    const now = new Date("2026-12-09T12:00:00Z");
    expect(elapsedWords(new Date("2026-12-09T11:46:00Z"), now)).toBe("14m");
    expect(stepMeta(2, 5, "14m", "running")).toBe("Step 3 of 5 · 14m elapsed");
  });
});

describe("the conversation and the outputs, apart from the bookkeeping", () => {
  const history = [
    { at: "1", who: ASSISTANT, text: "Created by the assistant" },
    { at: "2", who: ASSISTANT, text: "Requested by the owner: their message at 07:40 in Launch." },
    { at: "3", who: ASSISTANT, text: "A worker started on it" },
    { at: "4", who: "worker", text: "All four handles are free." },
    { at: "5", who: OWNER, text: "Which one is shortest?" },
    { at: "6", who: "worker", text: "I'd take @opensecond." },
    { at: "7", who: ASSISTANT, text: "Re-checked: still needs you" },
  ];

  it("keeps lifecycle lines out of the conversation and out of the result", () => {
    expect(isSystemMoment({ text: "Requested by the owner: their message" })).toBe(true);
    expect(isSystemMoment({ text: "A worker started on it" })).toBe(true);
    expect(isSystemMoment({ text: "Re-checked: still needs you" })).toBe(true);
    const result = resultText({ last: null }, history);
    expect(result).toBe("I'd take @opensecond.");
    expect(conversation(history, result).map((m) => m.text)).toEqual(["All four handles are free.", "Which one is shortest?"]);
  });

  it("puts an HTML deliverable first and keeps browser logs out of the outputs", () => {
    expect(isLogArtifact({ name: "AB-12.md", caption: null })).toBe(true);
    expect(isLogArtifact({ name: "notes.md", caption: "Browser log" })).toBe(true);
    expect(isLogArtifact({ name: "beta-invite.md", caption: "The invite" })).toBe(false);
    const split = splitOutputs([
      { id: 1, kind: "image", name: "avatar.png", url: "/a/1", at: "" },
      { id: 2, kind: "md", name: "task-906.md", caption: "Browser log", url: "/a/2", at: "" },
      { id: 3, kind: "html", name: "report.html", url: "/a/3", at: "" },
    ]);
    expect(split.outputs.map((a) => a.id)).toEqual([3]);
    expect(split.media.map((a) => a.id)).toEqual([1]);
    expect(split.logs.map((a) => a.id)).toEqual([2]);
  });
});

describe("the conversation apart from Activity & logs", () => {
  it("goes by the line's own kind first: traces and asks to Activity & logs, checkpoints and messages stay", () => {
    expect(isSystemMoment({ who: ASSISTANT, text: "Looks good to me", kind: "trace" })).toBe(true);
    expect(isSystemMoment({ who: ASSISTANT, text: "Which one ships?", kind: "ask" })).toBe(true);
    // A checkpoint that opens like bookkeeping is still a checkpoint.
    expect(isSystemMoment({ who: ASSISTANT, text: "Plan done: Round 2 is ready, 4 images", kind: "checkpoint" })).toBe(false);
    expect(isSystemMoment({ who: "system", text: "Started", kind: "message" })).toBe(false);
    expect(isConversationMoment({ who: OWNER, text: "Make it warmer", kind: "message" })).toBe(true);
  });

  it("reads an older line by who wrote it and how it opens", () => {
    const trace = [
      "Created from the inbox",
      "Plan set: 4 steps",
      "Plan updated",
      "Ticked step 2",
      "Step 3 started",
      "Started",
      "Stopped by the owner",
      "Run 12 finished",
      "Moved to Launch",
      "Linked to a pull request",
      "Branched from the main thread",
      "Parked until Monday",
      "Archived",
      "Reopened",
      "Renamed to Pricing page",
      "Changed the description",
      "Turned ultra mode on",
      "Note on step 2: needs a second look",
      "Runner session 4 opened",
      "Replied in runner session 4",
      "Requested by the owner",
      "A worker on the laptop finished",
      "A run on the server stopped",
      "Re-checked: still needs you",
      "Rechecked the links",
      "Now waiting",
      "Now running on the server.",
      "All its subtasks are done",
      "Filed as a finding",
      "Looked at the build log",
    ];
    for (const text of trace) expect(isSystemMoment({ who: ASSISTANT, text }), text).toBe(true);
    expect(isSystemMoment({ who: "system", text: "Anything at all" })).toBe(true);
    const said = [
      "Make the header warmer",
      "Here are the four shots: the grouped pill in both themes.",
      "Now that I see it, the dark one reads better.",
      "Planning to ship this today?",
      "Stepping back, the list is too long.",
      "Running late, sorry",
      "A worker would help here",
    ];
    for (const text of said) expect(isSystemMoment({ who: OWNER, text }), text).toBe(false);
  });

  it("splits a task's history into both, each in the order it came", () => {
    const history = [
      { at: "1", who: ASSISTANT, text: "Plan set: 2 steps" },
      { at: "2", who: OWNER, text: "Make it warmer" },
      { at: "3", who: ASSISTANT, text: "Round 2: the warm light set", kind: "checkpoint", round: 2 },
      { at: "4", who: ASSISTANT, text: "Uploaded 4 files", kind: "trace" },
      { at: "5", who: ASSISTANT, text: "Ship it?", kind: "ask" },
    ];
    const { conversation: talk, activity } = splitHistory(history);
    expect(talk.map((m) => m.at)).toEqual(["2", "3"]);
    expect(activity.map((m) => m.at)).toEqual(["1", "4", "5"]);
    expect(conversation(history, null).map((m) => m.at)).toEqual(["2", "3"]);
  });
});
