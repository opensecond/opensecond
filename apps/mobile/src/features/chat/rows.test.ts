import { describe, expect, it } from "vitest";
import { taskKey, type ChatMsg } from "@/api";
import { buildRows, eventLines, eventSummary, isRollup, noticedLine, quoteOf } from "./rows";
import { isFoldableFinishedUpdate } from "./threadUpdates";

const at = (minutes: number) => new Date(Date.UTC(2026, 10, 24, 9, minutes)).toISOString();
const m = (id: number, minutes: number | null, extra: Partial<ChatMsg> = {}): ChatMsg => ({
  id,
  mine: false,
  text: `m${id}`,
  time: "",
  at: (minutes === null ? null : at(minutes)) as ChatMsg["at"],
  ...extra,
});

describe("buildRows", () => {
  it("folds a run of events into one row keyed by its first", () => {
    const rows = buildRows([m(1, 0), m(2, 1, { event: true, text: "a" }), m(3, 2, { event: true, text: "b" }), m(4, 3)]);
    expect(rows.map((r) => r.key)).toEqual(["1", "2", "4"]);
    expect(rows[1]).toMatchObject({ kind: "events", text: "a\nb", ids: [2, 3] });
  });

  it("stamps the first row and any after a 15-minute gap", () => {
    const rows = buildRows([m(1, 0), m(2, 10), m(3, 26), m(4, null), m(5, 30)]);
    expect(rows.map((r) => r.stamp !== null)).toEqual([true, false, true, false, false]);
  });

  it("keeps roll-up messages as standalone message rows outside event batches", () => {
    const key = taskKey(12);
    const rollup = m(2, 1, {
      event: true,
      text: `${key} done: Migrated schema.`,
      rollup: { room: 42, task: 12, key, title: "Refactor storage", trigger: "done" },
      refs: [{ kind: "thread", label: key, task: 12, title: "Refactor storage", room: 42, trigger: "done" }],
    });
    expect(isRollup(rollup)).toBe(true);
    const rows = buildRows([m(1, 0, { event: true, text: "- [checkin] am" }), rollup, m(3, 2, { event: true, text: "- [note] pm" })]);
    expect(rows.map((r) => r.kind)).toEqual(["events", "message", "events"]);
  });

  it("hides historical legacy Re-checked bubbles without dropping real messages or decision cards", () => {
    const rows = buildRows([
      m(1, 0, { text: "Benchmarked both options." }),
      m(2, 1, { text: "Re-checked: still waiting on your pick" }),
      m(3, 2, {
        text: "Re-checked: pick one",
        blocks: [{ kind: "decision", payload: { question: "Pick one", options: ["A", "B"] } }],
      }),
      m(4, 3, { text: "Follow-up summary." }),
    ]);
    expect(rows.map((r) => r.key)).toEqual(["1", "3", "4"]);
  });

  it("drops rollup and link events while keeping other event kinds", () => {
    const lines = eventLines(
      '- [rollup] Thread "Fix cards" finished: Done\n- [link] From thread "Fix cards"\n- [checkin] look at build\n- [note] keep this',
    );
    expect(lines).toEqual([
      { kind: "checkin", text: "look at build" },
      { kind: "note", text: "keep this" },
    ]);
    const rows = buildRows([
      m(1, 0, { event: true, text: "- [rollup] done" }),
      m(2, 1, { event: true, text: "- [link] cross-link" }),
      m(3, 2, { event: true, text: "- [checkin] am" }),
    ]);
    expect(rows.map((r) => r.key)).toEqual(["3"]);
    expect(rows[0]).toMatchObject({ kind: "events", text: "- [checkin] am" });
  });

  it("folds 3+ consecutive bare finished thread updates, keeps 2 separate, and never folds asks/stuck/stopped/results/files", () => {
    const done = (id: number, title: string, extra: Partial<ChatMsg> = {}) =>
      m(id, id, {
        event: true,
        text: `Thread "${title}" finished: Done`,
        rollup: { room: 100 + id, task: id, key: `K-${id}`, title, trigger: "done" },
        refs: [{ kind: "thread", label: title, task: id, title, room: 100 + id, trigger: "done" }],
        ...extra,
      });

    const threeWithIgnoredRollupEvent = buildRows([
      done(1, "One"),
      m(90, 2, { event: true, text: "- [rollup] ignored" }),
      done(2, "Two"),
      done(3, "Three"),
    ]);
    expect(threeWithIgnoredRollupEvent).toHaveLength(1);
    expect(threeWithIgnoredRollupEvent[0]).toMatchObject({ kind: "threadUpdateFold", ids: [1, 2, 3] });

    const two = buildRows([done(1, "One"), done(2, "Two")]);
    expect(two.map((r) => r.kind)).toEqual(["message", "message"]);

    const neverFolded = buildRows([
      done(1, "One"),
      done(2, "Two"),
      done(3, "Three", { text: 'Thread "Three" finished: Real summary note.' }),
      done(4, "Four", { files: [{ name: "report.pdf", url: "/u/report.pdf", kind: "file" }] }),
      done(5, "Five", {
        text: 'Thread "Five" needs your decision: Which option?',
        rollup: { room: 105, task: 5, key: "K-5", title: "Five", trigger: "ask" },
      }),
      done(6, "Six", {
        text: 'Thread "Six" is blocked: Sign-in expired.',
        rollup: { room: 106, task: 6, key: "K-6", title: "Six", trigger: "blocked" },
      }),
      done(7, "Seven", {
        text: 'Thread "Seven" was stopped',
        rollup: { room: 107, task: 7, key: "K-7", title: "Seven", trigger: "stopped" },
      }),
    ]);
    expect(neverFolded.every((r) => r.kind === "message")).toBe(true);
  });

  it("marks superseded ask rollups for the same thread as not latest while keeping separate threads active", () => {
    const ask = (id: number, task: number, room: number, title: string) =>
      m(id, id, {
        event: true,
        text: `Thread "${title}" needs your decision`,
        rollup: { room, task, key: `K-${task}`, title, trigger: "ask" },
        refs: [{ kind: "thread", label: title, task, title, room, trigger: "ask" }],
      });

    const rows = buildRows([ask(1, 13, 43, "Pick vendor"), ask(2, 14, 44, "Pick region"), ask(3, 13, 43, "Pick vendor")]);
    expect(rows.map((r) => r.kind)).toEqual(["message", "message", "message"]);
    expect(rows[0]).toMatchObject({ kind: "message", isLatestAskForThread: false });
    expect((rows[1] as Extract<(typeof rows)[number], { kind: "message" }>).isLatestAskForThread).toBeUndefined();
    expect((rows[2] as Extract<(typeof rows)[number], { kind: "message" }>).isLatestAskForThread).toBeUndefined();
  });

  it("matches attachment emptiness rules when deciding whether a finished update folds", () => {
    const bare = m(1, 1, {
      event: true,
      text: 'Thread "Empty" finished: Done',
      rollup: { room: 42, task: 12, key: "K-12", title: "Empty", trigger: "done" },
    });
    expect(isFoldableFinishedUpdate({ ...bare, files: [{ name: "  ", url: "   ", kind: "file" }] })).toBe(true);
    expect(
      isFoldableFinishedUpdate({
        ...bare,
        refs: [
          { kind: "thread", label: "Empty", task: 12, title: "Empty", room: 42, trigger: "done" },
          { kind: "file", label: "  ", url: "" },
        ],
      }),
    ).toBe(true);
    expect(isFoldableFinishedUpdate({ ...bare, files: [{ name: "spec.pdf", url: "/u/spec.pdf", kind: "file" }] })).toBe(false);
    expect(
      isFoldableFinishedUpdate({
        ...bare,
        refs: [
          { kind: "thread", label: "Empty", task: 12, title: "Empty", room: 42, trigger: "done" },
          { kind: "link", label: "PR", url: "https://example.com/pr/1" },
        ],
      }),
    ).toBe(false);
    expect(
      isFoldableFinishedUpdate(bare, [
        {
          id: 12,
          key: "K-12",
          title: "Empty",
          owner: "owner",
          priority: 2,
          status: "done",
          today: false,
          updated: "",
          artifacts: [{ id: 1, kind: "file", name: "  ", url: "  ", at: "" }],
        },
      ]),
    ).toBe(true);
    expect(
      isFoldableFinishedUpdate(bare, [
        {
          id: 12,
          key: "K-12",
          title: "Empty",
          owner: "owner",
          priority: 2,
          status: "done",
          today: false,
          updated: "",
          artifacts: [{ id: 1, kind: "file", name: "out.pdf", url: "/api/artifacts/1", at: "" }],
        },
      ]),
    ).toBe(false);
  });
});

describe("events", () => {
  it("reads the server's lines and counts their kinds", () => {
    const lines = eventLines("- [checkin] look at the build\n- [note] a\nnot a line\n- [note] b\n- [new_mail] c\n- [body] d\n- [body] e");
    expect(lines).toHaveLength(6);
    expect(eventSummary(lines)).toBe("1 check-in · 2 notes · 1 new mail · 2 bodies");
    expect(noticedLine("Juniper", eventSummary(lines))).toBe("Juniper noticed · 1 check-in · 2 notes · 1 new mail · 2 bodies");
    expect(noticedLine("Your ember", "1 check-in")).toBe("Your ember noticed · 1 check-in");
  });
});

describe("quoteOf", () => {
  it("keeps a short preview and the first picture", () => {
    const pic = { name: "a.png", url: "/uploads/a.png", kind: "image" as const };
    const q = quoteOf(m(9, 0, { text: "x".repeat(300), mine: true, files: [{ name: "f.pdf", url: "/u/f.pdf", kind: "file" }, pic] }));
    expect(q).toMatchObject({ id: 9, mine: true, file: pic });
    expect(q.text).toHaveLength(160);
  });
});
