import { describe, expect, it } from "vitest";
import {
  canSave,
  dayOf,
  dayTitle,
  editorTitle,
  emptyText,
  formatCount as count,
  MAX_NOTE_LEN,
  noteTime,
  notSaved,
  refusedMark,
  roomLeft,
  saveLabel,
  spokenNote,
  tooLong,
} from "@opensecond/ext-diary/model";

// Local times, so the checks hold in any time zone. Tuesday 24 November 2026.
const now = new Date(2026, 10, 24, 9, 0);
const at = (hours: number, minutes: number) => new Date(2026, 10, 24, hours, minutes).toISOString();

describe("a day's title", () => {
  it("reads as people say it", () => {
    expect(dayTitle("2026-11-24", now)).toBe("Today");
    expect(dayTitle("2026-11-23", now)).toBe("Yesterday");
    expect(dayTitle("2026-11-19", now)).toBe("Thursday");
    expect(dayTitle("2026-11-18", now)).toBe("Wednesday 18 November");
    expect(dayTitle("2026-01-01", now)).toBe("Thursday 1 January");
    expect(dayTitle("2025-03-03", now)).toBe("3 March 2025");
    expect(dayTitle("not a day", now)).toBe("not a day");
  });

  it("moves with the clock past midnight", () => {
    expect(dayTitle("2026-11-24", new Date(2026, 10, 25, 0, 5))).toBe("Yesterday");
  });

  it("is a phone's local day", () => {
    expect(dayOf(new Date(2026, 10, 24, 23, 59))).toBe("2026-11-24");
    expect(dayOf(new Date(2026, 0, 2, 0, 1))).toBe("2026-01-02");
  });
});

describe("a note's time", () => {
  it("is on this phone's clock, in hours and minutes", () => {
    expect(noteTime({ at: at(7, 15) })).toBe("7:15 AM");
    expect(noteTime({ at: at(0, 5) })).toBe("12:05 AM");
    expect(noteTime({ at: at(12, 0) })).toBe("12:00 PM");
    expect(noteTime({ at: at(19, 40) })).toBe("7:40 PM");
    expect(noteTime({ at: "whenever" })).toBe("");
  });
});

describe("the limit's words", () => {
  it("say by how much a note is too long", () => {
    expect(tooLong(1, MAX_NOTE_LEN)).toBe("Too long to save: take out 1 character (a note holds 20,000 at most).");
    expect(tooLong(1_234, MAX_NOTE_LEN)).toBe("Too long to save: take out 1,234 characters (a note holds 20,000 at most).");
  });

  it("say how much room is left only near the limit", () => {
    expect(roomLeft(0, MAX_NOTE_LEN)).toBeNull();
    expect(roomLeft(MAX_NOTE_LEN - 1_001, MAX_NOTE_LEN)).toBeNull();
    expect(roomLeft(MAX_NOTE_LEN - 1_000, MAX_NOTE_LEN)).toBe("1,000 characters left");
    expect(roomLeft(MAX_NOTE_LEN - 1, MAX_NOTE_LEN)).toBe("1 character left");
    expect(roomLeft(MAX_NOTE_LEN, MAX_NOTE_LEN)).toBe("0 characters left");
    expect(roomLeft(MAX_NOTE_LEN + 1, MAX_NOTE_LEN)).toBeNull();
    expect(count(1_234_567)).toBe("1,234,567");
  });
});

describe("the diary's other words", () => {
  it("say what a refusal was and what to do", () => {
    expect(notSaved("That note can't be saved")).toBe("A note wasn't saved: That note can't be saved");
    expect(refusedMark("Too long")).toBe("Not saved: Too long. Change it to try again.");
  });

  it("read a note as one line", () => {
    const note = { at: at(7, 15), text: "Buy the part" };
    expect(spokenNote(note, false, null)).toBe("7:15 AM, Buy the part");
    expect(spokenNote(note, true, null)).toBe("7:15 AM, Buy the part, not sent yet");
    expect(spokenNote(note, false, "Too long")).toBe("7:15 AM, Buy the part, Not saved: Too long. Change it to try again.");
  });

  it("name the ember in the empty diary", () => {
    expect(emptyText("Pip")).toContain("Pip reads them and adds a few lines each evening.");
  });
});

describe("the editor", () => {
  it("saves a new note with words, an edit even emptied, neither too long", () => {
    expect(canSave("", false)).toBe(false);
    expect(canSave(" \n ", false)).toBe(false);
    expect(canSave("Hi", false)).toBe(true);
    expect(canSave("", true)).toBe(true);
    expect(canSave("x".repeat(MAX_NOTE_LEN + 1), false)).toBe(false);
    expect(canSave("x".repeat(MAX_NOTE_LEN + 1), true)).toBe(false);
    expect(canSave(` ${"x".repeat(MAX_NOTE_LEN)} `, false)).toBe(true);
  });

  it("says Delete for an edit emptied", () => {
    expect(saveLabel("  ", true)).toBe("Delete");
    expect(saveLabel("  ", false)).toBe("Save");
    expect(saveLabel("Hi", true)).toBe("Save");
  });

  it("titles a quick note, or the edited note's day", () => {
    expect(editorTitle(null, now)).toBe("Quick note");
    expect(editorTitle("2026-11-23", now)).toBe("Yesterday");
  });
});
