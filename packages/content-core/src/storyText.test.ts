import { describe, expect, it } from "vitest";
import {
  cleanStoryText,
  cutAfterWholeWord,
  fitStoryLine,
  isSystemStoryLine,
  selectStoryTextSource,
  splitStorySentences,
  storyLine,
  storyTitle,
} from "./storyText";

const LONG_BRIEF = `Backlog item, the brief is still thin, so leave it unclaimed for now. One calendar should show events for both New York and San Francisco in each team's own time zone.

Where the code stands:
- The server stores events with an offset, not a zone name.
- Check the **draft notes** and [handoff doc](https://example.com/notes) first.`;

describe("storyText", () => {
  it("never surfaces a raw worker brief for assistant tasks, but allows personal notes", () => {
    expect(
      storyLine("waiting", {
        body: LONG_BRIEF,
        statusSummary: null,
        last: null,
      }),
    ).toEqual({ text: "", cut: false });

    expect(
      storyLine("needs", {
        body: LONG_BRIEF,
        question: null,
        action: null,
      }),
    ).toEqual({ text: "", cut: false });

    expect(
      storyLine("moving", {
        body: LONG_BRIEF,
        planCurrentTitle: null,
        waitingOn: null,
        last: null,
      }),
    ).toEqual({ text: "", cut: false });

    expect(
      storyLine("waiting", {
        body: "Call the Toronto studio about the **spring dates**.",
        isPersonal: true,
      }),
    ).toEqual({ text: "Call the Toronto studio about the spring dates.", cut: false });
  });

  it("follows exact source order per story kind and skips filler and system messages", () => {
    expect(
      selectStoryTextSource("needs", {
        question: "Shall we book Pier Hall?",
        action: "Pick a room",
        body: LONG_BRIEF,
      }),
    ).toBe("Shall we book Pier Hall?");

    expect(
      selectStoryTextSource("needs", {
        question: "Waiting for your reply",
        action: "Pick a room",
      }),
    ).toBe("Pick a room");

    expect(
      selectStoryTextSource("moving", {
        planCurrentTitle: "Checking Toronto prices",
        waitingOn: "Sam",
        last: "New York is done.",
      }),
    ).toBe("Checking Toronto prices");

    expect(
      selectStoryTextSource("moving", {
        planCurrentTitle: "Working",
        waitingOn: "Theo's list",
        last: "New York is done.",
      }),
    ).toBe("Waiting on Theo's list");

    expect(
      selectStoryTextSource("moving", {
        planCurrentTitle: null,
        waitingOn: null,
        last: "Moved to working",
      }),
    ).toBe("");

    expect(
      selectStoryTextSource("waiting", {
        statusSummary: "Not started",
        last: "Plan set: 4 steps",
      }),
    ).toBe("");

    expect(
      selectStoryTextSource("waiting", {
        statusSummary: "Waiting for Theo's list of meetings.",
        last: "Earlier comment.",
      }),
    ).toBe("Waiting for Theo's list of meetings.");

    expect(
      selectStoryTextSource("done", {
        statusSummary: "Done",
        last: "All 3 refunds went out.",
      }),
    ).toBe("All 3 refunds went out.");

    expect(selectStoryTextSource("waiting", { statusSummary: "3 replies" })).toBe("");
    expect(selectStoryTextSource("waiting", { statusSummary: "1 reply" })).toBe("");
    expect(selectStoryTextSource("waiting", { statusSummary: "New thread" })).toBe("");
  });

  it("detects system bookkeeping lines accurately", () => {
    expect(isSystemStoryLine("Started")).toBe(true);
    expect(isSystemStoryLine("Plan set: 5 steps")).toBe(true);
    expect(isSystemStoryLine("Moved to working")).toBe(true);
    expect(isSystemStoryLine("A worker started on it")).toBe(true);
    expect(isSystemStoryLine("Re-checked: still waiting")).toBe(true);
    expect(isSystemStoryLine("Draft is ready for review.")).toBe(false);
  });

  it("cleans markdown links, emphasis, code, headings, and list prefixes", () => {
    const raw = `## Notes\n- Check **draft notes** and __timing__\n- Run \`check\` via [this guide](https://example.com/guide)\n2. Send **unmatched`;
    expect(cleanStoryText(raw)).toBe("Notes Check draft notes and timing Run check via this guide Send unmatched");
  });

  it("cleans italic, strikethrough, and images while keeping snake_case and multiplication intact", () => {
    const raw = "Keep *italic*, _subtle_, ~~old~~, ![chart](https://example.com/c.png), my_var_name, and 2 * 3.";
    expect(cleanStoryText(raw)).toBe("Keep italic, subtle, old, chart, my_var_name, and 2 * 3.");
  });

  it("splits sentences without breaking versions or currency amounts", () => {
    expect(splitStorySentences("Release v0.1.0 is ready. Total is $1,450.50! Shall I send it?")).toEqual([
      "Release v0.1.0 is ready.",
      "Total is $1,450.50!",
      "Shall I send it?",
    ]);
  });

  it("picks the last question on long needs-you stories and whole sentences on others", () => {
    const longAsk =
      "The studio sent the contract. The rate went from $1,450 to $1,600. Pictures belong to us. Shall I sign it today for $3,200?";
    expect(storyLine("needs", { question: longAsk })).toEqual({
      text: "Shall I sign it today for $3,200?",
      cut: true,
    });

    const longSummary = "Waiting for Theo's list of meetings. I start as soon as it is here, and the first version takes about two days.";
    expect(storyLine("waiting", { statusSummary: longSummary })).toEqual({
      text: "Waiting for Theo's list of meetings.",
      cut: true,
    });

    const scaled = fitStoryLine("waiting", "One short line. Second sentence takes us well over the tighter budget.", 1.6);
    expect(scaled).toEqual({ text: "One short line.", cut: true });
  });

  it("cuts after a whole word and leaves a single unbroken long word intact", () => {
    expect(cutAfterWholeWord("alpha beta gamma delta", 12)).toBe("alpha beta…");
    expect(cutAfterWholeWord("Kraftfahrzeughaftpflichtversicherung", 20)).toBe("Kraftfahrzeughaftpflichtversicherung");
  });

  it("drops a closing (aside) from titles longer than 48 characters", () => {
    expect(storyTitle("Shared calendar for both offices (two teams, one calendar, each in their own time zone)")).toBe(
      "Shared calendar for both offices",
    );
    expect(storyTitle("Short title (keep)")).toBe("Short title (keep)");
    expect(storyTitle("(This entire very long title is inside parentheses only)")).toBe(
      "(This entire very long title is inside parentheses only)",
    );
  });

  it("formats paused stories calmly without raw briefs or live.doing noise", () => {
    expect(storyLine("paused", { waitingOn: "Theo's **notes**", body: LONG_BRIEF })).toEqual({
      text: "Paused · waiting on Theo's notes",
      cut: false,
    });
    expect(storyLine("paused", { last: "Waiting for CI.", body: LONG_BRIEF })).toEqual({
      text: "Paused · Waiting for CI.",
      cut: false,
    });
    expect(storyLine("paused", { last: "Moved to working", idleMessage: "Worker exited cleanly." })).toEqual({
      text: "Paused · Worker exited cleanly.",
      cut: false,
    });
    expect(storyLine("paused", { body: LONG_BRIEF })).toEqual({
      text: "Paused · no active run",
      cut: false,
    });
    const longPaused = storyLine("paused", {
      last: "First update stopped cleanly. Second sentence pushes the paused summary well past the standard budget for one story line.",
    });
    expect(longPaused.text).toBe("Paused · First update stopped cleanly.");
    expect(longPaused.cut).toBe(true);
  });
});
