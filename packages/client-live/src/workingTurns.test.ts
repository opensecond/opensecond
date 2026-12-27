import type { LiveStep } from "@opensecond/api-types";
import { describe, expect, it } from "vitest";
import {
  LONG_TURN_MS,
  MAX_STACKED_FACES,
  TOOL_HINT_DELAY_MS,
  TYPING_DEBOUNCE_MS,
  WORKING_FACES,
  groupLabel,
  groupNames,
  groupSpoken,
  groupStepCount,
  liveDetails,
  shouldStreamLiveTurn,
  splitAttributedLiveTurns,
  splitLiveTurns,
  stackFaces,
  stackedFaces,
  toolHintFor,
  turnPhase,
  turnStepCount,
  typingCaption,
  visibleTrailSteps,
  workingNames,
} from "./workingTurns";

const step = (id: string, label: string, status: LiveStep["status"] = "done", kind: LiveStep["kind"] = "tool"): LiveStep => ({
  id,
  kind,
  label,
  status,
});

const turn = (name: string, doing: string | null = null, steps: LiveStep[] = []) => ({
  agent: { id: name.toLowerCase().replace(/\s+/g, "-"), name },
  doing,
  thinkingHeading: null,
  steps,
  groups: [],
});

describe("workingTurns — constants & channel delivery splitting", () => {
  it("exports canonical timing and face-stack constants", () => {
    expect(TYPING_DEBOUNCE_MS).toBe(150);
    expect(TOOL_HINT_DELAY_MS).toBe(400);
    expect(LONG_TURN_MS).toBe(20_000);
    expect(MAX_STACKED_FACES).toBe(3);
    expect(WORKING_FACES).toBe(3);
  });

  it("evaluates shouldStreamLiveTurn consistently", () => {
    expect(shouldStreamLiveTurn("Hello")).toBe(false);
    expect(shouldStreamLiveTurn("Hello", { streamLive: false })).toBe(false);
    expect(shouldStreamLiveTurn("   ", { streamLive: true })).toBe(false);
    expect(shouldStreamLiveTurn("Hello", { streamLive: true })).toBe(true);
  });

  it("keeps all turns buffered in group channels and streams non-empty turns in 1:1 direct chats", () => {
    const grouped = splitLiveTurns([{ text: "Here is" }, { text: "" }, { text: "   " }, { text: "Done." }]);
    expect(grouped.streaming).toEqual([]);
    expect(grouped.waiting).toHaveLength(4);

    const direct = splitLiveTurns([{ text: "Here is" }, { text: "" }, { text: "   " }, { text: "Done." }], {
      streamLive: true,
    });
    expect(direct.streaming.map((t) => t.text)).toEqual(["Here is", "Done."]);
    expect(direct.waiting.map((t) => t.text)).toEqual(["", "   "]);
  });

  it("preserves Desktop attributed splitting rules for group vs 1:1 direct chats", () => {
    const a = { id: "analyst", name: "Maya" };
    const b = { id: "release-ops", name: "Designer" };
    const grouped = splitAttributedLiveTurns([
      { live: { turn: 1, doing: null, text: "Three risks" }, agent: a, typingState: "composing" },
      { live: { turn: 2, doing: null, text: "  " }, agent: b },
      { live: { turn: 3, doing: null, text: "" }, agent: null },
    ]);
    expect(grouped.streaming.map((t) => t.agent?.id ?? null)).toEqual([null]);
    expect(grouped.working.map((t) => ({ id: t.agent.id, typingState: t.typingState }))).toEqual([
      { id: "analyst", typingState: "composing" },
      { id: "release-ops", typingState: null },
    ]);

    const direct = splitAttributedLiveTurns(
      [
        { live: { turn: 1, doing: null, text: "First token" }, agent: a },
        { live: { turn: 2, doing: "Reading files", text: "   " }, agent: b, typingState: "tooling" },
      ],
      { streamLive: true },
    );
    expect(direct.streaming.map((t) => t.agent?.id)).toEqual(["analyst"]);
    expect(direct.working.map((t) => ({ id: t.agent.id, typingState: t.typingState }))).toEqual([
      { id: "release-ops", typingState: "tooling" },
    ]);
  });
});

describe("workingTurns — labels, faces, phases, and counts", () => {
  it("stacks up to three faces for both Mobile and Desktop helpers", () => {
    expect(stackedFaces(["a", "b"])).toEqual({ shown: ["a", "b"], overflow: 0 });
    expect(stackedFaces(["a", "b", "c"])).toEqual({ shown: ["a", "b", "c"], overflow: 0 });
    expect(stackedFaces(["a", "b", "c", "d", "e"])).toEqual({ shown: ["a", "b", "c"], overflow: 2 });

    expect(stackFaces(["a", "b"])).toEqual({ shown: ["a", "b"], more: 0 });
    expect(stackFaces(["a", "b", "c", "d", "e"])).toEqual({ shown: ["a", "b", "c"], more: 2 });
  });

  it("formats WhatsApp-style typing captions and compact group/working names", () => {
    expect(typingCaption([])).toBe("Typing…");
    expect(typingCaption(["Maya"])).toBe("Maya is typing…");
    expect(typingCaption(["Maya", "Designer"])).toBe("Maya and Designer are typing…");
    expect(typingCaption(["Maya", "Designer", "Coder"])).toBe("Maya, Designer, and 1 other are typing…");
    expect(typingCaption(["Maya", "Designer", "Coder", "Guard"])).toBe("Maya, Designer, and 2 others are typing…");

    expect(groupNames([])).toBe("");
    expect(groupNames(["Research Analyst"])).toBe("Research Analyst");
    expect(groupNames(["Research Analyst", "Release Ops"])).toBe("Research Analyst & Release Ops");
    expect(groupNames(["Research Analyst", "Release Ops", "Scribe"])).toBe("Research Analyst, Release Ops +1");
    expect(groupNames(["Research Analyst", "Release Ops", "Scribe", "Critic"])).toBe("Research Analyst, Release Ops +2");
    expect(workingNames(["Research Analyst", "Release Ops", "Writer"])).toBe("Research Analyst, Release Ops +1");
  });

  it("resolves concrete phase words, tool hints, and group labels", () => {
    expect(turnPhase({ doing: "Thinking…" })).toBe("Thinking");
    expect(turnPhase({ doing: "Thinking", thinkingHeading: "Checking logs..." })).toBe("Checking logs");
    expect(
      turnPhase({
        doing: "Working",
        steps: [step("1", "Thinking", "done", "thinking"), step("2", "Reading package.json", "running")],
      }),
    ).toBe("Reading package.json");
    expect(
      turnPhase({
        doing: "Thinking",
        steps: [],
        groups: [{ summary: "Edited 3 files" }],
      }),
    ).toBe("Edited 3 files");

    expect(toolHintFor({ doing: "Checking calendar" })).toBe("checking calendar…");
    expect(toolHintFor({ doing: "Thinking" })).toBeNull();
    expect(toolHintFor({ doing: "Working…" })).toBeNull();

    expect(groupLabel([turn("Your assistant")])).toBe("Your assistant · Thinking");
    expect(groupLabel([turn("Research Analyst", "Reading files")])).toBe("Research Analyst · Reading files");
    expect(groupLabel([turn("Research Analyst", "Reading files"), turn("Release Ops", "Verifying build")])).toBe(
      "Research Analyst & Release Ops",
    );
  });

  it("filters thinking filler steps and preserves Mobile vs Desktop step counting semantics", () => {
    const steps = [step("1", "Thinking", "done", "thinking"), step("2", "Read a.md"), step("3", "Running tests", "running")];
    const groups = [{ id: "g1", kind: "read", summary: "Read 1 file", status: "done", count: 1 }];
    expect(visibleTrailSteps(steps).map((s) => s.id)).toEqual(["2", "3"]);

    // Mobile turnStepCount prefers non-thinking steps.length when present, else groups.length.
    expect(turnStepCount({ steps, groups })).toBe(2);
    expect(turnStepCount({ steps: [], groups })).toBe(1);
    expect(turnStepCount(turn("Scribe"))).toBe(0);
    expect(groupStepCount([turn("A", null, [step("1", "Read")]), turn("B", null, [step("2", "Run"), step("3", "Edit")])])).toBe(3);

    // Desktop liveDetails prefers groups.length first, else non-thinking steps.length.
    expect(liveDetails({ turn: 1, doing: null, text: "", steps, groups })).toMatchObject({ count: 1, hasDetails: true });
    expect(liveDetails({ turn: 1, doing: null, text: "", steps })).toMatchObject({ count: 2, hasDetails: true });
    expect(liveDetails({ turn: 1, doing: null, text: "", thinking: " hm " })).toMatchObject({ count: 0, thinking: "hm", hasDetails: true });
    expect(liveDetails({ turn: 1, doing: null, text: "" })).toMatchObject({ count: 0, hasDetails: false });
  });

  it("formats screen-reader descriptions for the working pill", () => {
    expect(groupSpoken(["Research Analyst", "Release Ops"], false)).toBe("Research Analyst and Release Ops typing, show steps");
    expect(groupSpoken(["Your assistant"], true)).toBe("Your assistant typing, hide steps");
    expect(groupSpoken(["A", "B", "C"], false)).toBe("A, B +1 typing, show steps");
    expect(groupSpoken([], false)).toBe("Your assistant typing, show steps");
  });
});
