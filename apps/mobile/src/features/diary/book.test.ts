import { describe, expect, it } from "vitest";
import { ASSISTANT, OWNER, type Note } from "@/api";
import {
  days,
  emptyDiaryBook as emptyBook,
  hasUnsent,
  isUnsent,
  markDiaryNoteRefused as refused,
  markDiaryNoteSent as sent,
  MAX_NOTE_LEN,
  noteLength,
  noteOf,
  overLimit,
  ownNotesOf,
  refusal,
  saveDiaryNote as save,
  setDraft,
  shownDiaryNotes as shown,
  takeDiaryNotes as takeNotes,
  toSend,
  trimNote,
  type DiaryBook as Book,
} from "@opensecond/ext-diary/model";

function note(uid: string, who: Note["who"], day: string, at: string, text: string): Note {
  return { uid, who, day, at, text, created: at, updated: at };
}

/** The server's notes, newest first, as GET /api/notes answers them. */
const serverNotes = (): Note[] => [
  note("assistant:2026-11-24", ASSISTANT, "2026-11-24", "2026-11-24T18:00:00.000Z", "A day."),
  note("bbbbbbbb", OWNER, "2026-11-24", "2026-11-24T09:00:00.000Z", "Second"),
  note("aaaaaaaa", OWNER, "2026-11-24", "2026-11-24T07:00:00.000Z", "First"),
  note("cccccccc", OWNER, "2026-11-22", "2026-11-22T07:00:00.000Z", "Older"),
];

const withServer = (): Book => takeNotes(emptyBook, serverNotes()) ?? emptyBook;
// A new note written at a local time, so its day is the same in any time zone the tests run in.
const fresh = (uid: string, now = new Date(2026, 10, 25, 8, 0, 0, 250)) => ({ uid, now });
const unused = () => fresh("eeeeeeee");
const must = (book: Book | null): Book => {
  expect(book).not.toBeNull();
  return book as Book;
};

describe("the diary's days", () => {
  it("are newest first with the assistant's entry last", () => {
    const list = days(withServer());
    expect(list.map((d) => d.day)).toEqual(["2026-11-24", "2026-11-22"]);
    expect(list[0]?.notes.map((n) => n.text)).toEqual(["First", "Second", "A day."]);
    expect(list[1]?.notes.map((n) => n.text)).toEqual(["Older"]);
  });

  it("list your own notes of a day, newest first", () => {
    expect(ownNotesOf(withServer(), "2026-11-24").map((n) => n.text)).toEqual(["Second", "First"]);
    expect(ownNotesOf(withServer(), "2026-11-23")).toEqual([]);
  });
});

describe("a new note", () => {
  it("shows at once, unsent until the server takes it", () => {
    expect(save(emptyBook, "   ", null, fresh("dddddddd"))).toBeNull();
    const book = must(save(emptyBook, " Late thought \n", null, fresh("dddddddd", new Date(2026, 10, 24, 23, 30, 0, 250))));
    const written = noteOf(book, "dddddddd");
    expect(written?.text).toBe("Late thought");
    expect(written?.who).toBe(OWNER);
    expect(written?.day).toBe("2026-11-24");
    expect(written?.at).toBe(new Date(2026, 10, 24, 23, 30, 0, 250).toISOString());
    expect(isUnsent(book, "dddddddd")).toBe(true);
    const [send] = toSend(book);
    expect(send).toEqual({ uid: "dddddddd", text: "Late thought", at: written?.at });
    const after = must(sent(book, send!, null));
    expect(hasUnsent(after)).toBe(false);
    expect(noteOf(after, "dddddddd")?.text).toBe("Late thought");
  });

  it("goes out oldest first", () => {
    let book = must(save(emptyBook, "Later", null, fresh("b", new Date(2026, 10, 24, 9))));
    book = must(save(book, "Sooner", null, fresh("a", new Date(2026, 10, 24, 8))));
    expect(toSend(book).map((s) => s.text)).toEqual(["Sooner", "Later"]);
  });
});

describe("an edit", () => {
  it("keeps its time and day, and empty text deletes", () => {
    const book = withServer();
    expect(save(book, "First", "aaaaaaaa", unused())).toBeNull();
    const edited = must(save(book, "First, edited", "aaaaaaaa", unused()));
    expect(noteOf(edited, "aaaaaaaa")).toMatchObject({ at: "2026-11-24T07:00:00.000Z", day: "2026-11-24", text: "First, edited" });
    const gone = must(save(edited, "", "aaaaaaaa", unused()));
    expect(noteOf(gone, "aaaaaaaa")).toBeUndefined();
    expect(toSend(gone)[0]?.text).toBe("");
  });

  it("can't change the assistant's entry, or a note that isn't there", () => {
    expect(save(withServer(), "Mine now", "assistant:2026-11-24", unused())).toBeNull();
    expect(save(withServer(), "Hello", "nope", unused())).toBeNull();
  });

  it("takes the server's copy at once, with the day it filed it under", () => {
    const book = must(save(withServer(), "First, edited", "aaaaaaaa", unused()));
    const send = toSend(book)[0]!;
    const filed = { ...noteOf(book, "aaaaaaaa")!, day: "2026-11-23" };
    const after = must(sent(book, send, filed));
    expect(noteOf(after, "aaaaaaaa")).toMatchObject({ text: "First, edited", day: "2026-11-23" });
    const deleted = must(save(after, "", "bbbbbbbb", unused()));
    const gone = must(sent(deleted, toSend(deleted)[0]!, null));
    expect(noteOf(gone, "bbbbbbbb")).toBeUndefined();
    expect(gone.notes.some((n) => n.uid === "bbbbbbbb")).toBe(false);
  });

  it("made while sending stays to be sent", () => {
    const book = must(save(emptyBook, "One", null, fresh("ffffffff")));
    const sending = toSend(book)[0]!;
    const again = must(save(book, "One, again", "ffffffff", unused()));
    expect(sent(again, sending, null)).toBeNull();
    expect(refused(again, sending, "No")).toBeNull();
    expect(hasUnsent(again)).toBe(true);
  });
});

describe("a refused note", () => {
  it("keeps its words with why, isn't sent again as it is, and goes again once changed", () => {
    const book = must(save(withServer(), "Refused", null, fresh("ffffffff")));
    const after = must(refused(book, toSend(book)[0]!, "Too long"));
    expect(noteOf(after, "ffffffff")?.text).toBe("Refused");
    expect(refusal(after, "ffffffff")).toBe("Too long");
    expect(hasUnsent(after)).toBe(false);
    const read = must(takeNotes(after, serverNotes().slice(1)));
    expect(noteOf(read, "ffffffff")).toBeDefined();
    const changed = must(save(read, "Shorter", "ffffffff", unused()));
    expect(refusal(changed, "ffffffff")).toBeNull();
    expect(isUnsent(changed, "ffffffff")).toBe(true);
    expect(changed.refused).toEqual({});
  });

  it("deletion leaves the note as the server has it", () => {
    const book = must(save(withServer(), "", "aaaaaaaa", unused()));
    const after = must(refused(book, toSend(book)[0]!, "No"));
    expect(noteOf(after, "aaaaaaaa")?.text).toBe("First");
    expect(refusal(after, "aaaaaaaa")).toBeNull();
  });
});

describe("the limit", () => {
  it("counts UTF-16 units once trimmed, as the server does", () => {
    const most = "é".repeat(MAX_NOTE_LEN);
    expect(overLimit(`  ${most}\n`)).toBeNull();
    expect(overLimit(`${most}ab`)).toBe(2);
    // An emoji is two UTF-16 units.
    expect(overLimit(`${"x".repeat(MAX_NOTE_LEN - 1)}😀`)).toBe(1);
    expect(noteLength("  hi 　")).toBe(2);
    expect(trimNote("  hi\u0085")).toBe("hi");
  });

  it("keeps a note too long from being saved", () => {
    expect(save(emptyBook, "x".repeat(MAX_NOTE_LEN + 1), null, unused())).toBeNull();
    expect(save(emptyBook, `  ${"x".repeat(MAX_NOTE_LEN)}  `, null, unused())).not.toBeNull();
    expect(save(withServer(), "x".repeat(MAX_NOTE_LEN + 1), "aaaaaaaa", unused())).toBeNull();
  });
});

describe("the book", () => {
  it("keeps its draft, and lasts as JSON", () => {
    const book = must(setDraft(must(save(withServer(), "Offline", null, fresh("hhhhhhhh"))), "Half a tho"));
    expect(setDraft(book, "Half a tho")).toBeNull();
    const kept = JSON.parse(JSON.stringify(book)) as Book;
    expect(kept).toEqual(book);
    expect(kept.draft).toBe("Half a tho");
    expect(shown(kept).map((n) => n.text)).toEqual(["Offline", "A day.", "Second", "First", "Older"]);
  });

  it("knows when the server's notes are the same", () => {
    expect(takeNotes(withServer(), serverNotes())).toBeNull();
    expect(takeNotes(withServer(), [])).toEqual({ ...withServer(), notes: [] });
  });
});
