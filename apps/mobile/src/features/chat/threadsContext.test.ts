import { describe, expect, it } from "vitest";
import type { ChatMsg } from "@/api";
import { TAB_LABEL, chatFiles, contextFacts, discussion, otherTab, pinnedChips } from "./threadsContext";

describe("Threads | Context", () => {
  it("has the two sides the desktop's right pane has, and the title goes back and forth between them", () => {
    expect(TAB_LABEL[otherTab("threads")]).toBe("Context");
    expect(TAB_LABEL[otherTab("context")]).toBe("Threads");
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

describe("the Context side", () => {
  it("turns pinned messages into short chips", () => {
    const chips = pinnedChips([
      { id: 1, mine: true, at: "", pinnedAt: "", text: "Budget cap $14k" },
      { id: 2, mine: false, at: "", pinnedAt: "", text: "The kickoff with Maya Patel moves to Tuesday at 2 PM in Toronto" },
      { id: 3, mine: false, at: "", pinnedAt: "", text: "", file: { name: "quote.pdf", url: "/uploads/quote.pdf", kind: "file" } },
    ]);
    expect(chips[0]).toEqual({ id: 1, label: "Budget cap $14k" });
    expect(chips[1]!.label.endsWith("…")).toBe(true);
    expect(chips[1]!.label.length).toBeLessThanOrEqual(32);
    expect(chips[2]!.label).toBe("quote.pdf");
    expect(pinnedChips(undefined)).toEqual([]);
  });

  it("lists the files sent in the conversation, newest first and each once, with who sent it", () => {
    const quote = { name: "northstar-quote.pdf", url: "/uploads/a.pdf", kind: "file" as const };
    const photo = { name: "kitchen.jpg", url: "/uploads/b.jpg", kind: "image" as const };
    const chat = [
      { id: 1, mine: true, text: "", files: [quote] },
      { id: 2, mine: false, text: "", files: [photo, quote] },
    ] as unknown as ChatMsg[];
    const files = chatFiles(chat, "Scout");
    expect(files.map((f) => f.file.name)).toEqual(["kitchen.jpg", "northstar-quote.pdf"]);
    expect(files[0]!.line).toBe("Picture · from Scout");
    expect(chatFiles(chat, "Scout", 1)).toHaveLength(1);
  });

  it("shows a discussion only while two or more Agents talk at once, each with its last words", () => {
    const name = (t: { agentId?: string | null }) => ({ id: t.agentId ?? "main", name: t.agentId === "scout" ? "Scout" : "Guard" });
    expect(discussion([{ agentId: "scout", text: "Northwind is cheaper.", doing: null }], name)).toEqual([]);
    const lines = discussion(
      [
        { agentId: "scout", text: "Both quotes are in. Northwind is $3k cheaper.", doing: null },
        { agentId: "guard", text: "", doing: "Checking the insurance" },
      ],
      name,
    );
    expect(lines).toEqual([
      { id: "scout", name: "Scout", line: "Northwind is $3k cheaper." },
      { id: "guard", name: "Guard", line: "Checking the insurance" },
    ]);
  });
});
