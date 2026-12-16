import { describe, expect, it } from "vitest";
import type { LiveStep } from "@/api";
import { groupLabel, groupNames, groupSpoken, groupStepCount, splitLiveTurns, stackedFaces, turnStepCount } from "./workingTurns";

const step = (id: string, label: string, status: LiveStep["status"] = "done"): LiveStep => ({ id, kind: "tool", label, status });
const turn = (name: string, doing: string | null = null, steps: LiveStep[] = []) => ({
  agent: { id: name.toLowerCase().replace(/\s+/g, "-"), name },
  doing,
  thinkingHeading: null,
  steps,
  groups: [],
});

describe("the grouped working pill", () => {
  it("keeps streaming turns apart from those still working before a word", () => {
    const { streaming, waiting } = splitLiveTurns([{ text: "Here is" }, { text: "" }, { text: "   " }, { text: "Done." }]);
    expect(streaming.map((t) => t.text)).toEqual(["Here is", "Done."]);
    expect(waiting).toHaveLength(2);
  });

  it("stacks up to three faces and folds the rest into +N", () => {
    expect(stackedFaces(["a", "b"])).toEqual({ shown: ["a", "b"], overflow: 0 });
    expect(stackedFaces(["a", "b", "c"])).toEqual({ shown: ["a", "b", "c"], overflow: 0 });
    expect(stackedFaces(["a", "b", "c", "d", "e"])).toEqual({ shown: ["a", "b", "c"], overflow: 2 });
  });

  it("says who works: one name, two joined, three or more as two and a count", () => {
    expect(groupNames(["Research Analyst"])).toBe("Research Analyst");
    expect(groupNames(["Research Analyst", "Release Ops"])).toBe("Research Analyst & Release Ops");
    expect(groupNames(["Research Analyst", "Release Ops", "Scribe"])).toBe("Research Analyst, Release Ops +1");
    expect(groupNames(["Research Analyst", "Release Ops", "Scribe", "Critic"])).toBe("Research Analyst, Release Ops +2");
  });

  it("lets one Agent say what it does, and several say who they are", () => {
    expect(groupLabel([turn("Your assistant")])).toBe("Your assistant · Thinking");
    expect(groupLabel([turn("Research Analyst", "Reading files")])).toBe("Research Analyst · Reading files");
    expect(groupLabel([turn("Research Analyst", "Reading files"), turn("Release Ops", "Verifying build")])).toBe(
      "Research Analyst & Release Ops",
    );
  });

  it("counts every working Agent's steps together", () => {
    const a = turn("Research Analyst", null, [step("1", "Reading notes.md"), step("2", "Running: pnpm test", "running")]);
    const b = turn("Release Ops", null, [step("3", "Running: cargo build", "running")]);
    expect(turnStepCount(a)).toBe(2);
    expect(turnStepCount(turn("Scribe"))).toBe(0);
    expect(groupStepCount([a, b])).toBe(3);
  });

  it("tells a screen reader who works and what a tap does", () => {
    expect(groupSpoken(["Research Analyst", "Release Ops"], false)).toBe("Research Analyst and Release Ops working, show steps");
    expect(groupSpoken(["Your assistant"], true)).toBe("Your assistant working, hide steps");
    expect(groupSpoken(["A", "B", "C"], false)).toBe("A, B +1 working, show steps");
  });
});
