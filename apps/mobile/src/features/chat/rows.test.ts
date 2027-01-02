import { describe, expect, it } from "vitest";
import { taskKey, type ChatMsg } from "@/api";
import { buildRows, eventLines, eventSummary, isRollup, noticedLine, quoteOf } from "./rows";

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
