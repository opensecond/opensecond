import { describe, expect, it } from "vitest";
import type { ChatMsg } from "@/api/types.ts";
import { buildRows, eventLines, eventSummary, isRollup, noticedLine } from "./eventRows.ts";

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
});
