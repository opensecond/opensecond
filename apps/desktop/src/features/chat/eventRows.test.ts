import { describe, expect, it } from "vitest";
import type { ChatMsg } from "@/api/types.ts";
import { buildRows, eventLines, eventSummary, isRollup, noticedLine } from "./eventRows.ts";
import { isFoldableFinishedUpdate } from "./threadUpdateDetect.ts";

const at = (minutes: number) => new Date(Date.UTC(2026, 11, 3, 9, minutes)).toISOString();

const msg = (id: number, minutes: number | null, extra: Partial<ChatMsg> = {}): ChatMsg => ({
  id,
  mine: false,
  text: `m${id}`,
  time: "09:00",
  at: minutes === null ? "" : at(minutes),
  ...extra,
});

describe("eventRows", () => {
  it("parses multi-line server event dumps and ignores continuation lines", () => {
    const raw = [
      "- [messages] Incoming WhatsApp message in Family group",
      "From: Sam (+15550101234)",
      "Body: Dinner is at 7pm tonight.",
      "System note: Do not reply unless asked directly.",
    ].join("\n");

    const lines = eventLines(raw);
    expect(lines).toEqual([{ kind: "messages", text: "Incoming WhatsApp message in Family group" }]);
    expect(eventSummary(lines)).toBe("1 messages");
    expect(noticedLine("Ember", eventSummary(lines))).toBe("Ember noticed · 1 messages");
  });

  it("counts multiple event kinds in appearance order with proper pluralization", () => {
    const lines = eventLines(
      "- [checkin] look at the build\n- [note] a\ncontinuation line\n- [note] b\n- [new_mail] c\n- [body] d\n- [body] e",
    );
    expect(lines).toHaveLength(6);
    expect(eventSummary(lines)).toBe("1 check-in · 2 notes · 1 new mail · 2 bodies");
    expect(noticedLine("Ember", eventSummary(lines))).toBe("Ember noticed · 1 check-in · 2 notes · 1 new mail · 2 bodies");
  });

  it("folds consecutive non-rollup event entries into one row keyed by the first id", () => {
    const rows = buildRows([
      msg(1, 0),
      msg(2, 1, { event: true, text: "- [checkin] morning check" }),
      msg(3, 2, { event: true, text: "- [note] saved snippet" }),
      msg(4, 3),
    ]);
    expect(rows.map((r) => r.key)).toEqual(["1", "2", "4"]);
    expect(rows[1]).toMatchObject({
      kind: "events",
      text: "- [checkin] morning check\n- [note] saved snippet",
      ids: [2, 3],
    });
  });

  it("excludes structured thread rollups from event batching", () => {
    const rollupWithMeta = msg(2, 1, {
      event: true,
      text: "E-12 done: Migrated storage.",
      rollup: { room: 42, task: 12, key: "E-12", title: "Refactor storage", trigger: "done" },
    });
    const rollupWithThreadRef = msg(4, 3, {
      event: true,
      text: "E-13 blocked: Waiting on review.",
      refs: [{ kind: "thread", label: "E-13", task: 13, title: "Review change", room: 43, trigger: "blocked" }],
    });

    expect(isRollup(rollupWithMeta)).toBe(true);
    expect(isRollup(rollupWithThreadRef)).toBe(true);
    expect(isRollup(msg(1, 0, { event: true, text: "- [checkin] am" }))).toBe(false);

    const rows = buildRows([
      msg(1, 0, { event: true, text: "- [checkin] am" }),
      rollupWithMeta,
      msg(3, 2, { event: true, text: "- [note] pm" }),
      rollupWithThreadRef,
      msg(5, 4, { event: true, text: "- [messages] ping" }),
    ]);

    expect(rows.map((r) => r.kind)).toEqual(["events", "message", "events", "message", "events"]);
  });

  it("adds timestamps on the first row and after a 15-minute gap", () => {
    const rows = buildRows([msg(1, 0), msg(2, 10), msg(3, 26), msg(4, null), msg(5, 30)]);
    expect(rows.map((r) => r.stamp !== null)).toEqual([true, false, true, false, false]);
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
      msg(1, 0, { event: true, text: "- [rollup] done" }),
      msg(2, 1, { event: true, text: "- [link] cross-link" }),
      msg(3, 2, { event: true, text: "- [checkin] am" }),
    ]);
    expect(rows.map((r) => r.key)).toEqual(["3"]);
    expect(rows[0]).toMatchObject({ kind: "events", text: "- [checkin] am" });
  });

  it("folds 3+ consecutive bare finished thread updates, keeps 2 separate, and never folds asks/stuck/stopped/results/files", () => {
    const done = (id: number, title: string, extra: Partial<ChatMsg> = {}) =>
      msg(id, id, {
        event: true,
        text: `Thread "${title}" finished: Done`,
        rollup: { room: 100 + id, task: id, key: `K-${id}`, title, trigger: "done" },
        refs: [{ kind: "thread", label: title, task: id, title, room: 100 + id, trigger: "done" }],
        ...extra,
      });

    const threeWithIgnoredRollupEvent = buildRows([
      done(1, "One"),
      msg(90, 2, { event: true, text: "- [rollup] ignored" }),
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
      msg(id, id, {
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
    const bare = msg(1, 1, {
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
