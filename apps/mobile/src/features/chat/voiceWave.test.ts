import { describe, expect, it } from "vitest";
import { WAVE_SLOTS, levelHeight, pushLevel, recordingClock, waveBars } from "./voiceWave";

describe("the recording composer's waveform", () => {
  it("turns the microphone's level into a bar 4 to 28 points tall", () => {
    expect(levelHeight(-160)).toBe(4);
    expect(levelHeight(0)).toBe(28);
    expect(levelHeight(-30)).toBe(16);
    expect(levelHeight(undefined)).toBe(4);
    expect(levelHeight(Number.NaN)).toBe(4);
  });

  it("keeps the newest levels, as many as it has bars", () => {
    let levels: number[] = [];
    for (let i = 0; i < WAVE_SLOTS + 5; i += 1) levels = pushLevel(levels, -60 + i);
    expect(levels).toHaveLength(WAVE_SLOTS);
    expect(levels.at(-1)).toBe(levelHeight(-60 + WAVE_SLOTS + 4));
  });

  it("draws what was heard, then faint ticks for the room still to fill", () => {
    const bars = waveBars([10, 20], 5);
    expect(bars).toHaveLength(5);
    expect(bars.slice(0, 2)).toEqual([
      { height: 10, heard: true },
      { height: 20, heard: true },
    ]);
    expect(bars.slice(2).every((b) => !b.heard && b.height <= 5)).toBe(true);
  });

  it("says how long it has run", () => {
    expect(recordingClock(14_200)).toBe("0:14");
    expect(recordingClock(125_000)).toBe("2:05");
    expect(recordingClock(-5)).toBe("0:00");
  });
});
