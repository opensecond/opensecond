import { describe, expect, it } from "vitest";
import {
  STORY_BODY_LINE_HEIGHT,
  STORY_HERO_LARGE,
  STORY_HERO_SMALL,
  STORY_TITLE_LINE_HEIGHT,
  clampedFontScale,
  computeStoryStageLayout,
  estimateInitialStageHeight,
  isTextLayoutTruncated,
  twoAnswersFitSideBySide,
} from "./storyLayout";

function blockHeight(titleLines: number, hasBody: boolean, bodyLines: number, fontScale: number): number {
  const lt = STORY_TITLE_LINE_HEIGHT * clampedFontScale(fontScale, 1.35);
  const lb = STORY_BODY_LINE_HEIGHT * clampedFontScale(fontScale, 1.6);
  return titleLines * lt + (hasBody ? 12 + bodyLines * lb : 0);
}

describe("storyLayout", () => {
  it("keeps the large character at the exact same top offset across short, empty, and max-text stories", () => {
    const H = estimateInitialStageHeight({
      windowHeight: 852,
      insetTop: 59,
      insetBottom: 34,
      fontScale: 1,
      hasDock: true,
      hasDraft: false,
      hasMoreLink: false,
      answerCount: 1,
      stackedAnswers: false,
    });
    const empty = computeStoryStageLayout({ stageHeight: H, fontScale: 1, titleHeight: 33, hasBody: false, bodyNaturalLines: 0 });
    const full = computeStoryStageLayout({ stageHeight: H, fontScale: 1, titleHeight: 66, hasBody: true, bodyNaturalLines: 3 });

    expect(empty.tier).toBe("large");
    expect(full.tier).toBe("large");
    expect(empty.heroSize).toBe(STORY_HERO_LARGE);
    expect(empty.topGap).toBeCloseTo(full.topGap, 5);
    expect(full.topGap + full.heroSize + full.titleGap + blockHeight(2, true, full.bodyLines, 1)).toBeLessThanOrEqual(H);
  });

  it("fits small phone, standard phone, and large phone across font scales without overlapping", () => {
    const phones = [
      { w: 375, h: 667, top: 20, bot: 0 },
      { w: 393, h: 852, top: 59, bot: 34 },
      { w: 430, h: 932, top: 59, bot: 34 },
    ];
    const scales = [1, 1.35, 1.6, 2.35];

    for (const phone of phones) {
      for (const fontScale of scales) {
        const H = estimateInitialStageHeight({
          windowHeight: phone.h,
          insetTop: phone.top,
          insetBottom: phone.bot,
          fontScale,
          hasDock: true,
          hasDraft: false,
          hasMoreLink: false,
          answerCount: 2,
          stackedAnswers: false,
        });
        const lt = STORY_TITLE_LINE_HEIGHT * clampedFontScale(fontScale, 1.35);
        const layout = computeStoryStageLayout({
          stageHeight: H,
          fontScale,
          titleHeight: 2 * lt,
          hasBody: true,
          bodyNaturalLines: 3,
        });
        const total = layout.topGap + layout.heroSize + layout.titleGap + blockHeight(2, true, layout.bodyLines, fontScale);
        if (layout.tier !== "none") {
          expect(total).toBeLessThanOrEqual(H);
        } else {
          expect(layout.bodyLines).toBeGreaterThanOrEqual(1);
          expect(layout.bodyLines).toBeLessThanOrEqual(3);
        }
      }
    }
  });

  it("drops to small hero or hides the hero on 375x667 with four answers and largest text", () => {
    const H = estimateInitialStageHeight({
      windowHeight: 667,
      insetTop: 20,
      insetBottom: 0,
      fontScale: 2.35,
      hasDock: true,
      hasDraft: true,
      hasMoreLink: true,
      answerCount: 4,
      stackedAnswers: true,
    });
    const lt = STORY_TITLE_LINE_HEIGHT * clampedFontScale(2.35, 1.35);
    const layout = computeStoryStageLayout({
      stageHeight: H,
      fontScale: 2.35,
      titleHeight: 2 * lt,
      hasBody: true,
      bodyNaturalLines: 3,
    });
    expect(layout.tier).toBe("none");
    expect(layout.heroSize).toBe(0);
    expect(layout.bodyLines).toBe(1);

    const smallCase = computeStoryStageLayout({
      stageHeight: 360,
      fontScale: 1,
      titleHeight: 66,
      hasBody: true,
      bodyNaturalLines: 3,
    });
    expect(smallCase.tier).toBe("small");
    expect(smallCase.heroSize).toBe(STORY_HERO_SMALL);
  });

  it("keeps two answers side by side only when both fit comfortably on one line", () => {
    expect(twoAnswersFitSideBySide(["Sign it", "Not yet"], 361, 1)).toBe(true);
    expect(twoAnswersFitSideBySide(["Sign it with the assistant", "Ask for the old rate"], 343, 1)).toBe(false);
    expect(twoAnswersFitSideBySide(["North Print", "Harbor Press"], 343, 1.35)).toBe(false);
    expect(twoAnswersFitSideBySide(["One", "Two", "Three", "Four"], 400, 1)).toBe(false);
  });

  it("detects truncation for both iOS extra-line reports and Android clamped lines", () => {
    expect(isTextLayoutTruncated([{ text: "a" }, { text: "b" }, { text: "c" }, { text: "d" }], "a b c d", 3)).toBe(true);
    expect(isTextLayoutTruncated([{ text: "one two" }, { text: "three four" }, { text: "five" }], "one two three four five six", 3)).toBe(
      true,
    );
    expect(
      isTextLayoutTruncated([{ text: "one two" }, { text: "three four" }, { text: "five six" }], "one two three four five six", 3),
    ).toBe(false);
    expect(isTextLayoutTruncated([{ text: "one" }, { text: "two" }], "one two", 3)).toBe(false);
  });
});
