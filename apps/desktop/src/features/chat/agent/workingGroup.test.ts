import { describe, expect, it } from "vitest";
import { agentInitials } from "./liveAgents.ts";
import { liveDetails, splitLiveTurns, stackFaces, workingNames } from "./workingGroup.ts";

describe("agentInitials", () => {
  it("takes two initials from a multi-word name and one from a single word", () => {
    expect(agentInitials("Research Analyst")).toBe("RA");
    expect(agentInitials("Release Ops")).toBe("RO");
    expect(agentInitials("  design   lead team ")).toBe("DL");
    expect(agentInitials("release-ops")).toBe("RO");
    expect(agentInitials("Researcher")).toBe("R");
    expect(agentInitials("")).toBe("A");
  });
});

describe("grouped working row helpers", () => {
  it("names one, two, or two and a count", () => {
    expect(workingNames(["Your assistant"])).toBe("Your assistant");
    expect(workingNames(["Research Analyst", "Release Ops"])).toBe("Research Analyst & Release Ops");
    expect(workingNames(["Research Analyst", "Release Ops", "Writer"])).toBe("Research Analyst, Release Ops +1");
    expect(workingNames([])).toBe("");
  });

  it("stacks up to three faces and counts the rest", () => {
    expect(stackFaces(["a", "b"])).toEqual({ shown: ["a", "b"], more: 0 });
    expect(stackFaces(["a", "b", "c"])).toEqual({ shown: ["a", "b", "c"], more: 0 });
    expect(stackFaces(["a", "b", "c", "d", "e"])).toEqual({ shown: ["a", "b", "c"], more: 2 });
  });

  it("moves an Agent out of the group once its reply starts streaming", () => {
    const a = { id: "analyst", name: "Research Analyst" };
    const b = { id: "release-ops", name: "Release Ops" };
    const { streaming, working } = splitLiveTurns([
      { live: { turn: 1, doing: null, text: "Three risks" }, agent: a },
      { live: { turn: 2, doing: null, text: "  " }, agent: b },
      { live: { turn: 3, doing: null, text: "" }, agent: null },
    ]);
    expect(streaming.map((t) => t.agent?.id ?? null)).toEqual(["analyst", null]);
    expect(working.map((t) => t.agent.id)).toEqual(["release-ops"]);
  });

  it("counts activity groups first, else steps, and never thinking steps", () => {
    const steps = [
      { id: "1", kind: "thinking", label: "Thinking", status: "done" },
      { id: "2", kind: "tool", label: "Read a.md", status: "done" },
    ];
    expect(liveDetails({ turn: 1, doing: null, text: "", steps })).toMatchObject({ count: 1, hasDetails: true });
    expect(liveDetails({ turn: 1, doing: null, text: "", thinking: " hm " })).toMatchObject({ count: 0, thinking: "hm", hasDetails: true });
    expect(liveDetails({ turn: 1, doing: null, text: "" })).toMatchObject({ count: 0, hasDetails: false });
  });
});
