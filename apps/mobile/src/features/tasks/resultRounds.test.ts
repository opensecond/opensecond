import { describe, expect, it } from "vitest";
import type { TaskArtifact } from "@/api";
import {
  compareRounds,
  groupResultRounds,
  humanizeFileName,
  pairRounds,
  roundCount,
  roundOfMoment,
  roundState,
  shownRound,
} from "./resultRounds";

const T0 = Date.UTC(2026, 11, 16, 9, 0, 0);
const at = (seconds: number) => new Date(T0 + seconds * 1000).toISOString();

function img(id: number, name: string, seconds: number, extra: Partial<TaskArtifact> = {}): TaskArtifact {
  return { id, kind: "image", name, url: `/api/artifacts/${id}`, thumb: `/api/artifacts/${id}/thumb`, at: at(seconds), ...extra };
}

describe("humanizeFileName", () => {
  it("drops the number and extension and names the theme", () => {
    expect(humanizeFileName("01-grouped-working-dark.png")).toBe("Grouped working · Dark");
    expect(humanizeFileName("02-grouped-working-light.png")).toBe("Grouped working · Warm Light");
    expect(humanizeFileName("05_streaming_plus_thinking_dark.webp")).toBe("Streaming + thinking · Dark");
    expect(humanizeFileName("/tmp/shots/roster.png")).toBe("Roster");
  });

  it("keeps a lone word, and a name with nothing left", () => {
    expect(humanizeFileName("dark.png")).toBe("Dark");
    expect(humanizeFileName("01.png")).toBe("01.png");
  });
});

describe("groupResultRounds", () => {
  it("groups by the server's round, each round 01 → N by position then id (never reversed)", () => {
    const media = [
      // The server lists the latest round first; within it, in order.
      img(21, "01-grouped-working-dark.png", 600, { round: 2, position: 0, roundLabel: "Grouped pill" }),
      img(22, "02-grouped-working-light.png", 600, { round: 2, position: 1 }),
      img(24, "04-single-agent-dark.png", 600, { round: 2, position: 3 }),
      img(23, "03-expanded-dark.png", 600, { round: 2, position: 2 }),
      img(11, "01-rows-dark.png", 0, { round: 1, position: 0 }),
      img(12, "02-rows-light.png", 0, { round: 1, position: 1 }),
    ];
    const rounds = groupResultRounds(media);
    expect(rounds.map((r) => r.n)).toEqual([1, 2]);
    expect(rounds[1]!.frames.map((f) => [f.no, f.art.id])).toEqual([
      ["01", 21],
      ["02", 22],
      ["03", 23],
      ["04", 24],
    ]);
    expect(rounds[1]!.label).toBe("Grouped pill");
    expect(rounds[1]!.latest).toBe(true);
    expect(rounds[0]!.latest).toBe(false);
    expect(roundState(rounds[0]!)).toBe("Superseded");
    expect(roundState(rounds[1]!)).toBe("Latest");
  });

  it("groups an older task without rounds into batches by time (60 s apart)", () => {
    // Newest first, as an older server sent them.
    const media = [
      img(7, "03-new-dark.png", 3605),
      img(6, "02-grouped-light.png", 3601),
      img(5, "01-grouped-dark.png", 3600),
      img(2, "02-rows-light.png", 20),
      img(1, "01-rows-dark.png", 0),
    ];
    const rounds = groupResultRounds(media);
    expect(rounds).toHaveLength(2);
    expect(rounds[0]!.frames.map((f) => f.art.id)).toEqual([1, 2]);
    expect(rounds[1]!.frames.map((f) => f.art.id)).toEqual([5, 6, 7]);
    expect(rounds.every((r) => r.serverRound === null)).toBe(true);
  });

  it("puts batches grouped by time before the server's rounds", () => {
    const rounds = groupResultRounds([img(9, "b.png", 9000, { round: 1, position: 0 }), img(1, "a.png", 0)]);
    expect(rounds.map((r) => [r.n, r.serverRound, r.frames[0]!.art.id])).toEqual([
      [1, null, 1],
      [2, 1, 9],
    ]);
  });

  it("uses the caption first and the readable file name otherwise", () => {
    const [round] = groupResultRounds([img(1, "01-grouped-working-dark.png", 0), img(2, "02-x.png", 1, { caption: "Roster popover" })]);
    expect(round!.frames.map((f) => [f.title, f.file])).toEqual([
      ["Grouped working · Dark", "01-grouped-working-dark.png"],
      ["Roster popover", "02-x.png"],
    ]);
  });

  it("is empty with nothing to show", () => {
    expect(groupResultRounds([])).toEqual([]);
    expect(shownRound([], null)).toBeNull();
  });

  it("starts a new legacy round only past a 60 s gap, measured from the previous result", () => {
    // 0, 50, 100 s: each within 60 s of the one before, so one batch; 161 s is 61 s after 100 s.
    const rounds = groupResultRounds([img(1, "a.png", 0), img(2, "b.png", 50), img(3, "c.png", 100), img(4, "d.png", 161)]);
    expect(rounds.map((r) => r.frames.map((f) => f.art.id))).toEqual([[1, 2, 3], [4]]);
    expect(groupResultRounds([img(1, "a.png", 0), img(2, "b.png", 60)])).toHaveLength(1);
  });

  it("shows the latest round unless one is picked, and the latest again when the picked one is gone", () => {
    const rounds = groupResultRounds([img(1, "a.png", 0, { round: 1 }), img(2, "b.png", 900, { round: 2 })]);
    expect(shownRound(rounds, null)?.n).toBe(2);
    expect(shownRound(rounds, 1)?.n).toBe(1);
    expect(shownRound(rounds, 9)?.n).toBe(2);
  });
});

describe("pairRounds and compareRounds", () => {
  const rounds = groupResultRounds([
    ...[0, 1, 2, 3].map((i) => img(10 + i, `0${i + 1}-r1.png`, 0, { round: 1, position: i })),
    ...[0, 1, 2, 3, 4].map((i) => img(20 + i, `0${i + 1}-r2.png`, 900, { round: 2, position: i })),
  ]);

  it("pairs frames by their place, and tags the extra ones new", () => {
    const { pairs, added } = pairRounds(rounds[0]!, rounds[1]!);
    expect(pairs.map((p) => [p.before.art.id, p.after.art.id])).toEqual([
      [10, 20],
      [11, 21],
      [12, 22],
      [13, 23],
    ]);
    expect(added.map((f) => f.no)).toEqual(["05"]);
  });

  it("compares the shown round with the one before it, or the first with the next", () => {
    expect(compareRounds(rounds, 2)).toMatchObject({ before: { n: 1 }, after: { n: 2 } });
    expect(compareRounds(rounds, 1)).toMatchObject({ before: { n: 1 }, after: { n: 2 } });
    expect(compareRounds(rounds.slice(0, 1), 1)).toBeNull();
  });

  it("counts a round's images and videos", () => {
    expect(roundCount(rounds[1]!)).toBe("5 images");
    const [mixed] = groupResultRounds([img(1, "a.png", 0), { ...img(2, "b.mp4", 1), kind: "video" }]);
    expect(roundCount(mixed!)).toBe("1 image · 1 video");
  });
});

describe("roundOfMoment", () => {
  it("finds the server's round, or a batch grouped by time beside an older line", () => {
    const numbered = groupResultRounds([img(1, "a.png", 0, { round: 1, position: 0 }), img(2, "b.png", 900, { round: 2, position: 0 })]);
    expect(roundOfMoment({ round: 2, at: at(0) }, numbered)?.n).toBe(2);
    expect(roundOfMoment({ round: 7, at: at(0) }, numbered)).toBeNull();

    const loose = groupResultRounds([img(1, "a.png", 0), img(2, "b.png", 900)]);
    expect(roundOfMoment({ at: at(905) }, loose)?.n).toBe(2);
    expect(roundOfMoment({ at: at(400) }, loose)).toBeNull();
  });
});
