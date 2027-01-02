import { createMemoryHostStorage } from "@opensecond/client-kernel/host";
import { describe, expect, it } from "vitest";
import { ApiError, ASSISTANT, OWNER, type Note, type NoteSave } from "@/api";
import { fakeApi, json, type Sent } from "@/test/fakes";
import { hasUnsent, isUnsent, MAX_NOTE_LEN, noteOf, refusal, shownDiaryNotes as shown } from "@opensecond/ext-diary/model";
import {
  adaptHostStorageToDiaryPersistStorage,
  createDiaryStore,
  DIARY_OFFLINE_STORAGE_KEY,
  isOlderServer,
  outcomeOf,
  RETRY_MS,
  type DiaryPersistStorage,
} from "@opensecond/ext-diary/store";

/** A storage kept in memory, as the phone's is across launches. */
function memoryStorage(saved = new Map<string, string>()): DiaryPersistStorage & { saved: Map<string, string> } {
  return {
    saved,
    getItem: (k) => saved.get(k) ?? null,
    setItem: (k, v) => void saved.set(k, v),
    removeItem: (k) => void saved.delete(k),
  };
}

/** Timers the test runs by hand. */
function handTimers() {
  const waiting = new Map<number, { run: () => void; ms: number }>();
  let next = 0;
  return {
    waiting,
    setTimer: (run: () => void, ms: number) => (waiting.set(++next, { run, ms }), next),
    clearTimer: (handle: unknown) => void waiting.delete(handle as number),
    /** Runs every timer set, as if their time had come. */
    fire() {
      const due = [...waiting.values()];
      waiting.clear();
      due.forEach((t) => t.run());
    },
  };
}

/** The server's copy of a note sent, as POST /api/notes answers it. */
const kept = (send: NoteSave, day = "2026-11-24"): Note => ({
  uid: send.uid,
  who: OWNER,
  day,
  at: send.at ?? "2026-11-24T10:00:00.000Z",
  text: send.text,
  created: send.at ?? "",
  updated: send.at ?? "",
});

const entry: Note = {
  uid: "assistant:2026-11-24",
  who: ASSISTANT,
  day: "2026-11-24",
  at: "2026-11-24T18:00:00.000Z",
  text: "A quiet day.",
  created: "2026-11-24T18:00:00.000Z",
  updated: "2026-11-24T18:00:00.000Z",
};

/** A diary on a fake server that keeps what it's sent; `answer` overrides a save's answer. */
function setup(storage = memoryStorage()) {
  const { server, api } = fakeApi();
  const held = new Map<string, Note>([[entry.uid, entry]]);
  let answer: ((send: NoteSave) => Response) | null = null;
  server.on("POST", "/api/notes", (request: Sent) => {
    const send = request.body as NoteSave;
    if (answer) return answer(send);
    if (send.text === "") {
      held.delete(send.uid);
      return json(200, { ok: true, note: null });
    }
    const note = kept(send);
    held.set(send.uid, note);
    return json(200, { ok: true, note });
  });
  server.on("GET", "/api/notes", () => json(200, { notes: [...held.values()].sort((a, b) => (a.at < b.at ? 1 : -1)) }));
  const timers = handTimers();
  let ids = 0;
  const store = createDiaryStore({
    notes: api.notes,
    storage,
    newId: () => `uid-${++ids}`,
    now: () => new Date("2026-11-24T10:00:00.000Z"),
    setTimer: timers.setTimer,
    clearTimer: timers.clearTimer,
  });
  return {
    server,
    store,
    timers,
    storage,
    held,
    answerWith: (next: ((send: NoteSave) => Response) | null) => void (answer = next),
    saves: () => server.to("/api/notes").filter((r) => r.method === "POST"),
  };
}

describe("what a failed send means", () => {
  it("refuses for good on a 4xx, tries again on the rest", () => {
    for (const status of [400, 403, 413, 422]) expect(outcomeOf(new ApiError(status, "No")).kind, `${status}`).toBe("refused");
    for (const status of [0, 401, 408, 429, 500, 503])
      expect(outcomeOf(new ApiError(status, "Later")), `${status}`).toEqual({ kind: "later", older: false });
    expect(outcomeOf(new ApiError(200, "Refused"))).toEqual({ kind: "refused", why: "Refused" });
    expect(outcomeOf(new ApiError(400, ""))).toEqual({ kind: "refused", why: "HTTP 400" });
    expect(outcomeOf(new Error("aborted"))).toEqual({ kind: "later", older: false });
  });

  it("reads a 404 as a server on older code, its notes kept to send", () => {
    expect(outcomeOf(new ApiError(404, "not found"))).toEqual({ kind: "later", older: true });
    expect(isOlderServer(new ApiError(404, "not found"))).toBe(true);
    expect(isOlderServer(new ApiError(500, "down"))).toBe(false);
  });
});

describe("the diary store", () => {
  it("shows a note at once, sends it with its time, then reads the diary", async () => {
    const t = setup();
    expect(t.store.getState().save("  Buy the part  ")).toBe(true);
    const [note] = shown(t.store.getState().book);
    expect(note).toMatchObject({ uid: "uid-1", text: "Buy the part", at: "2026-11-24T10:00:00.000Z" });
    const page = await t.store.getState().sync();
    expect(t.saves().map((r) => r.body)).toEqual([{ uid: "uid-1", text: "Buy the part", at: "2026-11-24T10:00:00.000Z" }]);
    expect(page.notes.map((n) => n.uid)).toEqual([entry.uid, "uid-1"]);
    const { book } = t.store.getState();
    expect(hasUnsent(book)).toBe(false);
    expect(shown(book).map((n) => n.text)).toEqual(["A quiet day.", "Buy the part"]);
    expect(t.timers.waiting.size).toBe(0);
  });

  it("keeps a note written offline and sends it again every 30 s until the server takes it", async () => {
    const t = setup();
    t.answerWith(() => {
      throw new TypeError("Network request failed");
    });
    t.store.getState().save("Offline thought");
    await expect(t.store.getState().sync()).rejects.toMatchObject({ status: 0 });
    expect(isUnsent(t.store.getState().book, "uid-1")).toBe(true);
    expect(t.server.to("/api/notes").filter((r) => r.method === "GET")).toHaveLength(0);
    expect([...t.timers.waiting.values()].map((w) => w.ms)).toEqual([RETRY_MS]);

    t.answerWith(null);
    t.timers.fire();
    await t.store.getState().sync();
    expect(hasUnsent(t.store.getState().book)).toBe(false);
    expect(t.held.get("uid-1")?.text).toBe("Offline thought");
    expect(t.timers.waiting.size).toBe(0);
  });

  it("keeps a note the server refuses readable, with why, and sends it again once changed", async () => {
    const t = setup();
    t.answerWith(() => json(400, { ok: false, error: "That note can't be saved" }));
    t.store.getState().save("Keep these words");
    await t.store.getState().sync();
    const { book, problem } = t.store.getState();
    expect(noteOf(book, "uid-1")?.text).toBe("Keep these words");
    expect(hasUnsent(book)).toBe(false);
    expect(refusal(book, "uid-1")).toBe("That note can't be saved");
    expect(problem).toBe("A note wasn't saved: That note can't be saved");

    t.answerWith(null);
    t.store.getState().save("Fewer words", "uid-1");
    expect(t.store.getState().problem).toBeNull();
    expect(refusal(t.store.getState().book, "uid-1")).toBeNull();
    await t.store.getState().sync();
    expect(t.held.get("uid-1")?.text).toBe("Fewer words");
  });

  it("waits on a server without the diary, losing nothing", async () => {
    const t = setup();
    t.server.on("POST", "/api/notes", () => json(404, { error: "not found" }));
    t.server.on("GET", "/api/notes", () => json(404, { error: "not found" }));
    t.store.getState().save("Written on older code");
    const failure = await t.store
      .getState()
      .sync()
      .catch((cause: unknown) => cause);
    expect(isOlderServer(failure)).toBe(true);
    expect(t.store.getState().older).toBe(true);
    expect(t.store.getState().problem).toBeNull();
    expect(isUnsent(t.store.getState().book, "uid-1")).toBe(true);
    expect(refusal(t.store.getState().book, "uid-1")).toBeNull();

    // Nothing waiting, the read says so too.
    const empty = setup();
    empty.server.on("GET", "/api/notes", () => json(404, { error: "not found" }));
    await expect(empty.store.getState().sync()).rejects.toMatchObject({ status: 404 });
    expect(empty.store.getState().older).toBe(true);
  });

  it("reads the diary even when a save failed on the server's side", async () => {
    const t = setup();
    t.answerWith(() => json(500, { error: "busy" }));
    t.store.getState().save("Try later");
    const page = await t.store.getState().sync();
    expect(page.notes.map((n) => n.uid)).toEqual([entry.uid]);
    expect(shown(t.store.getState().book).map((n) => n.text)).toEqual(["A quiet day.", "Try later"]);
    expect(isUnsent(t.store.getState().book, "uid-1")).toBe(true);
  });

  it("deletes at once, and the deletion stays gone once sent", async () => {
    const t = setup();
    t.store.getState().save("Gone soon");
    await t.store.getState().sync();
    t.store.getState().remove("uid-1");
    expect(noteOf(t.store.getState().book, "uid-1")).toBeUndefined();
    await t.store.getState().sync();
    expect(t.saves().at(-1)?.body).toMatchObject({ uid: "uid-1", text: "" });
    expect(t.held.has("uid-1")).toBe(false);
    expect(noteOf(t.store.getState().book, "uid-1")).toBeUndefined();
  });

  it("won't change the assistant's entry or keep a note too long", () => {
    const t = setup();
    t.store.setState({ book: { ...t.store.getState().book, notes: [entry] } });
    expect(t.store.getState().save("Mine now", entry.uid)).toBe(false);
    expect(t.store.getState().save("x".repeat(MAX_NOTE_LEN + 1))).toBe(false);
    expect(hasUnsent(t.store.getState().book)).toBe(false);
  });

  it("sends a change made while sending in another pass", async () => {
    const t = setup();
    t.store.getState().save("One");
    const first = t.store.getState().sync();
    t.store.getState().save("One, again", "uid-1");
    await first;
    expect(t.saves().map((r) => (r.body as NoteSave).text)).toEqual(["One", "One, again"]);
    expect(t.held.get("uid-1")?.text).toBe("One, again");
    expect(hasUnsent(t.store.getState().book)).toBe(false);
  });

  it("keeps the diary, what waits and the draft across launches", async () => {
    const storage = memoryStorage();
    const first = setup(storage);
    first.answerWith(() => json(503, { error: "down" }));
    first.store.getState().save("Offline");
    first.store.getState().keepDraft("Half a tho");
    expect(storage.saved.get("opensecond.diary")).toContain("Half a tho");

    const again = setup(storage);
    await again.store.persist.rehydrate();
    expect(again.store.getState().book.draft).toBe("Half a tho");
    expect(isUnsent(again.store.getState().book, "uid-1")).toBe(true);
    await again.store.getState().sync();
    expect(again.held.get("uid-1")?.text).toBe("Offline");

    // A save from before a field was kept still reads.
    const older = setup(memoryStorage(new Map([["opensecond.diary", JSON.stringify({ state: { book: { draft: "Old" } }, version: 1 })]])));
    await older.store.persist.rehydrate();
    expect(older.store.getState().book).toEqual({ notes: [], outbox: {}, draft: "Old", refused: {} });
  });

  it("persists under the canonical opensecond.diary key through adaptHostStorageToDiaryPersistStorage", async () => {
    expect(DIARY_OFFLINE_STORAGE_KEY).toBe("opensecond.diary");
    const hostStorage = createMemoryHostStorage();
    const persisted = adaptHostStorageToDiaryPersistStorage(hostStorage);
    const { api } = fakeApi();
    const first = createDiaryStore({
      notes: api.notes,
      storage: persisted,
      newId: () => "uid-host-1",
      now: () => new Date("2026-11-24T10:00:00.000Z"),
      setTimer: () => 0,
      clearTimer: () => undefined,
    });
    first.getState().save("Stored via HostStorage");
    first.getState().keepDraft("Draft via HostStorage");
    expect(hostStorage.get("opensecond.diary")).toContain("Stored via HostStorage");

    const restored = createDiaryStore({
      notes: api.notes,
      storage: adaptHostStorageToDiaryPersistStorage(hostStorage),
      newId: () => "uid-host-2",
      now: () => new Date("2026-11-24T10:00:00.000Z"),
      setTimer: () => 0,
      clearTimer: () => undefined,
    });
    await restored.persist.rehydrate();
    expect(restored.getState().book.draft).toBe("Draft via HostStorage");
    expect(isUnsent(restored.getState().book, "uid-host-1")).toBe(true);
    expect(noteOf(restored.getState().book, "uid-host-1")?.text).toBe("Stored via HostStorage");
  });

  it("keeps the draft until a note is saved", () => {
    const t = setup();
    t.store.getState().keepDraft("Half a thought");
    expect(t.store.getState().book.draft).toBe("Half a thought");
    t.store.getState().keepDraft("");
    expect(t.store.getState().book.draft).toBe("");
  });

  it("forgets the server's notes when signed out, keeping your unsent ones and the draft", async () => {
    const t = setup();
    await t.store.getState().sync();
    t.answerWith(() => json(503, { error: "down" }));
    t.store.getState().save("Mine");
    t.store.getState().keepDraft("Half");
    t.store.getState().forgetServer();
    const { book } = t.store.getState();
    expect(book.notes).toEqual([]);
    expect(shown(book).map((n) => n.text)).toEqual(["Mine"]);
    expect(book.draft).toBe("Half");
  });
});
