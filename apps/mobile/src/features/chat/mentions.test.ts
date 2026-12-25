import { describe, expect, it } from "vitest";
import type { ChatMsg } from "@/api";
import {
  FSI,
  NBSP,
  PDI,
  applyMentionTextChange,
  findMentionSpans,
  formatMentionToken,
  handleOf,
  insertMention,
  mentionAt,
  mentionCandidates,
  mentionDirection,
  prepareMentionTextForSend,
  replyingTo,
  snapSelectionOutsideMentions,
  stripMentionMarks,
  tidyMentionText,
  type MentionCandidate,
} from "./mentions";

const agents = [
  { id: "scribe", name: "Scribe", principal: "", room: 5, enabled: true, pendingApprovals: 0 },
  { id: "client-a", name: "Client Desk", principal: "", room: 6, enabled: true, pendingApprovals: 0 },
  { id: "off", name: "Off Agent", principal: "", room: 7, enabled: false, pendingApprovals: 0 },
];

const rosterCandidates: MentionCandidate[] = [
  { id: "designer", name: "Product Designer", kind: "agent", here: true, handle: "Product-Designer" },
  { id: "theo", name: "Theo", kind: "agent", here: true, handle: "Theo" },
  { id: "main", name: "Your assistant", kind: "agent", here: true, handle: "main" },
  {
    id: "research",
    name: "Customer Research and Insights Lead",
    kind: "agent",
    here: true,
    handle: "Customer-Research-and-Insights-Lead",
  },
];

describe("mentions", () => {
  it("finds the @ being typed, not one inside an address, and supports spaces when a candidate matches", () => {
    expect(mentionAt("hey @scr")).toEqual({ start: 4, query: "scr" });
    expect(mentionAt("@")).toEqual({ start: 0, query: "" });
    expect(mentionAt("mail dana@exa")).toBeNull();
    expect(mentionAt("@scribe done")).toBeNull();
    expect(mentionAt("hey @Product Des", 16, rosterCandidates)).toEqual({ start: 4, query: "Product Des" });
    expect(mentionAt("hey @Product Designer ", 22, rosterCandidates)).toBeNull();
    expect(mentionAt("hey @unknown word", 17, rosterCandidates)).toBeNull();
  });

  it("offers the Scope's own first, then the Space's other enabled Agents", () => {
    const all = mentionCandidates(
      "",
      [{ agent: "scribe", mode: "active", lanePolicy: "per_channel", role: "member" }],
      [{ id: 1, room: 3, address: "dana@example.com", name: "Dana Lee", role: "thread_guest", createdAt: "" }],
      agents,
      "Your assistant",
    );
    expect(all.map((c) => [c.name, c.here, c.handle])).toEqual([
      ["Scribe", true, "Scribe"],
      ["Dana Lee", true, "Dana-Lee"],
      ["Your assistant", false, "main"],
      ["Client Desk", false, "Client-Desk"],
    ]);
    expect(mentionCandidates("desk", [], [], agents, "Juniper").map((c) => c.id)).toEqual(["client-a"]);
  });

  it("writes the picked handle or formatted token in place of what was typed", () => {
    expect(insertMention("ask @cl", 4, "Client-Desk")).toBe("ask @Client-Desk ");
    expect(insertMention("ask @pr later", 7, formatMentionToken("Product Designer", { keepTogether: true, rtl: false }), 7)).toBe(
      `ask @pr@Product${NBSP}Designer later`,
    );
    expect(insertMention("ask @pr later", 4, `@Product${NBSP}Designer`, 7)).toBe(`ask @Product${NBSP}Designer later`);
    expect(handleOf(" Client  Desk ")).toBe("Client-Desk");
  });

  it("parses spaced, hyphenated, and bidi-isolated mentions longest-first", () => {
    const spans = findMentionSpans(`@Product-Designer and ${FSI}@Product${NBSP}Designer${PDI} and @Theo`, rosterCandidates);
    expect(spans.map((s) => s.candidate.id)).toEqual(["designer", "designer", "theo"]);
    expect(tidyMentionText("@Product-Designer hi", rosterCandidates).text).toBe(`@Product${NBSP}Designer hi`);
    // Names >= 25 chars keep regular spaces so they can wrap between words.
    expect(tidyMentionText("@Customer-Research-and-Insights-Lead hi", rosterCandidates).text).toBe(
      "@Customer Research and Insights Lead hi",
    );
    // Breaking a tag strips orphaned NBSP and bidi isolate marks.
    expect(tidyMentionText(`${FSI}@Product${NBSP}Designers${PDI} hi`, rosterCandidates).text).toBe("@Product Designers hi");
    expect(tidyMentionText(`${FSI}@Product${NBSP}Designers${PDI} hi`, rosterCandidates, 18).caret).toBe(17);
  });

  it("isolates tags in RTL text and computes direction after stripping tags", () => {
    const tidied = tidyMentionText("@Product Designer مرحبا", rosterCandidates);
    expect(tidied.text).toBe(`${FSI}@Product${NBSP}Designer${PDI} مرحبا`);
    const spans = findMentionSpans(tidied.text, rosterCandidates);
    expect(mentionDirection(tidied.text, spans)).toBe("rtl");

    const ltrTidied = tidyMentionText("@Product Designer hello", rosterCandidates);
    expect(ltrTidied.text).toBe(`@Product${NBSP}Designer hello`);
    expect(mentionDirection(ltrTidied.text, findMentionSpans(ltrTidied.text, rosterCandidates))).toBe("ltr");
    expect(stripMentionMarks(tidied.text)).toBe("@Product Designer مرحبا");
  });

  it("removes a whole tag with one backspace, collapses spaces, and handles auto-punctuation", () => {
    const draft = `@Product${NBSP}Designer `;
    const deleted = applyMentionTextChange(draft, `@Product${NBSP}Designer`, rosterCandidates, draft.length);
    expect(deleted.text).toBe("");
    expect(deleted.selection).toBe(0);
    expect(deleted.changedOutOfBand).toBe(true);
    expect(deleted.removedNames).toEqual(["Product Designer"]);

    const mid = `hi @Product${NBSP}Designer and @Theo`;
    const withoutLastChar = `hi @Product${NBSP}Designer and @The`;
    const deletedSecond = applyMentionTextChange(mid, withoutLastChar, rosterCandidates, null);
    expect(deletedSecond.text).toBe(`hi @Product${NBSP}Designer and `);

    for (const p of [",", ".", "?", "!", ":", ";", ")"]) {
      const punct = applyMentionTextChange(draft, `${draft}${p}`, rosterCandidates, draft.length);
      expect(punct).toEqual({
        text: `@Product${NBSP}Designer${p}`,
        selection: 18,
        changedOutOfBand: true,
        autoSpacePos: null,
        removedNames: [],
      });
      const typedNext = applyMentionTextChange(punct.text, `${punct.text}x`, rosterCandidates, punct.autoSpacePos);
      expect(typedNext).toEqual({
        text: `@Product${NBSP}Designer${p}x`,
        selection: 19,
        changedOutOfBand: false,
        autoSpacePos: null,
        removedNames: [],
      });
      const backspaced = applyMentionTextChange(punct.text, punct.text.slice(0, -1), rosterCandidates, punct.autoSpacePos);
      expect(backspaced).toEqual({
        text: `@Product${NBSP}Designer`,
        selection: 17,
        changedOutOfBand: false,
        autoSpacePos: null,
        removedNames: [],
      });
    }

    const midDraft = `@Product${NBSP}Designer hello`;
    const midPunct = applyMentionTextChange(
      midDraft,
      `@Product${NBSP}Designer ,hello`,
      rosterCandidates,
      `@Product${NBSP}Designer `.length,
    );
    expect(midPunct).toEqual({
      text: `@Product${NBSP}Designer,hello`,
      selection: 18,
      changedOutOfBand: true,
      autoSpacePos: null,
      removedNames: [],
    });
  });

  it("snaps caret out of tag interiors and prepares clean wire text for send", () => {
    const draft = `@Product${NBSP}Designer hello`;
    const spans = findMentionSpans(draft, rosterCandidates);
    // Boundary step from edge jumps across the whole tag.
    expect(snapSelectionOutsideMentions(1, 1, [0, 0], spans)).toEqual({ start: spans[0]!.end, end: spans[0]!.end, snapped: true });
    expect(snapSelectionOutsideMentions(spans[0]!.end - 1, spans[0]!.end - 1, [spans[0]!.end, spans[0]!.end], spans)).toEqual({
      start: 0,
      end: 0,
      snapped: true,
    });
    // Tap inside jumps to the nearest edge.
    expect(snapSelectionOutsideMentions(4, 4, [draft.length, draft.length], spans)).toEqual({ start: 0, end: 0, snapped: true });
    expect(snapSelectionOutsideMentions(13, 13, [0, 0], spans)).toEqual({ start: spans[0]!.end, end: spans[0]!.end, snapped: true });

    const withAda: MentionCandidate[] = [
      ...rosterCandidates,
      { id: "product", name: "Product", kind: "agent", here: true, handle: "Product" },
      { id: "dr-ada", name: "Dr. Ada", kind: "agent", here: true, handle: "Dr.-Ada" },
    ];
    expect(prepareMentionTextForSend(`${FSI}@Product${NBSP}Designer${PDI} مرحبا`, withAda)).toBe("@Product-Designer مرحبا");
    expect(prepareMentionTextForSend(`@Dr.${NBSP}Ada check`, withAda)).toBe("@Dr. Ada check");
    expect(prepareMentionTextForSend("@Your assistant help", withAda)).toBe("@main help");
  });

  it("ignores mentions inside backtick code spans", () => {
    const text = "run `@Product Designer` then @Product Designer";
    const spans = findMentionSpans(text, rosterCandidates);
    expect(spans).toHaveLength(1);
    expect(spans[0]!.start).toBe(text.lastIndexOf("@Product Designer"));
    expect(spans[0]!.raw).toBe("@Product Designer");
  });

  it("says an Agent's reply answers you when your message just before mentioned it (spaced or hyphenated)", () => {
    const chat: ChatMsg[] = [
      { id: 1, mine: true, text: "@Scribe can you summarise?", time: "", at: "2026-01-01T00:00:00Z" },
      { id: 2, mine: false, text: "Sure.", time: "", at: "2026-01-01T00:01:00Z" },
      { id: 3, mine: true, text: "thanks", time: "", at: "2026-01-01T00:02:00Z" },
      { id: 4, mine: false, text: "Welcome.", time: "", at: "2026-01-01T00:03:00Z" },
      { id: 5, mine: true, text: "@Product Designer please check", time: "", at: "2026-01-01T00:04:00Z" },
      { id: 6, mine: false, text: "On it.", time: "", at: "2026-01-01T00:05:00Z" },
      { id: 7, mine: true, text: "`@Product-Designer` is in code", time: "", at: "2026-01-01T00:06:00Z" },
      { id: 8, mine: false, text: "Noted.", time: "", at: "2026-01-01T00:07:00Z" },
    ];
    expect(replyingTo(chat, 1, ["Scribe", "scribe"])).toBe("you");
    expect(replyingTo(chat, 3, ["Scribe"])).toBeNull();
    expect(replyingTo(chat, 0, ["Scribe"])).toBeNull();
    expect(replyingTo(chat, 5, ["Product-Designer"])).toBe("you");
    expect(replyingTo(chat, 7, ["Product-Designer"])).toBeNull();
  });
});
