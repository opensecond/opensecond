import { describe, expect, it } from "vitest";
import { agentInitials } from "./liveAgents.ts";
import { TOOL_HINT_DELAY_MS, liveDetails, splitLiveTurns, stackFaces, toolHintFor, typingCaption, workingNames } from "./workingGroup.ts";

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

  it("keeps attributed turns buffered in the typing group in group channels even after text deltas arrive", () => {
    const a = { id: "analyst", name: "Maya" };
    const b = { id: "release-ops", name: "Designer" };
    const { streaming, working } = splitLiveTurns([
      { live: { turn: 1, doing: null, text: "Three risks" }, agent: a },
      { live: { turn: 2, doing: null, text: "  " }, agent: b },
      { live: { turn: 3, doing: null, text: "" }, agent: null },
    ]);
    expect(streaming.map((t) => t.agent?.id ?? null)).toEqual([null]);
    expect(working.map((t) => t.agent.id)).toEqual(["analyst", "release-ops"]);
  });

  it("streams non-empty replies live in 1:1 direct chats while keeping waiting turns in the typing group", () => {
    const main = { id: "main", name: "Maya" };
    const architect = { id: "architect", name: "Architect" };
    const { streaming, working } = splitLiveTurns(
      [
        { live: { turn: 1, doing: null, text: "First token" }, agent: main },
        { live: { turn: 2, doing: "Reading files", text: "   " }, agent: architect },
      ],
      { streamLive: true },
    );
    expect(streaming.map((t) => t.agent?.id)).toEqual(["main"]);
    expect(working.map((t) => t.agent.id)).toEqual(["architect"]);
    expect(TOOL_HINT_DELAY_MS).toBe(400);
  });

  it("formats WhatsApp-style typing captions and plain tool hints", () => {
    expect(typingCaption(["Maya"])).toBe("Maya is typing…");
    expect(typingCaption(["Maya", "Designer"])).toBe("Maya and Designer are typing…");
    expect(typingCaption(["Maya", "Designer", "Coder"])).toBe("Maya, Designer, and 1 other are typing…");
    expect(typingCaption(["Maya", "Designer", "Coder", "Guard"])).toBe("Maya, Designer, and 2 others are typing…");
    expect(toolHintFor({ doing: "Checking calendar", text: "" })).toBe("checking calendar…");
    expect(toolHintFor({ doing: "Thinking", text: "" })).toBeNull();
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
