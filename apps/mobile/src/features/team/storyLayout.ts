// Pure responsive layout and truncation helpers for the full-screen ring story.
// Mirrors the three-row geometry and font caps specified in the design notes.

export const STORY_HERO_LARGE = 204;
export const STORY_HERO_SMALL = 136;
export const STORY_TITLE_FONT_SIZE = 28;
export const STORY_TITLE_LINE_HEIGHT = 33;
export const STORY_BODY_FONT_SIZE = 17;
export const STORY_BODY_LINE_HEIGHT = 24;
export const STORY_TITLE_MAX_FONT_SCALE = 1.35;
export const STORY_BODY_MAX_FONT_SCALE = 1.6;
export const STORY_CHROME_MAX_FONT_SCALE = 1.3;
export const STORY_TITLE_BODY_GAP = 12;
export const STORY_BOTTOM_MIN_GAP = 16;
export const STORY_TOP_LARGE_MIN_GAP = 24;
export const STORY_TOP_SMALL_MAX_GAP = 32;
export const STORY_TOP_SMALL_MIN_GAP = 8;
export const STORY_TOP_NONE_MIN_GAP = 12;
export const STORY_LARGE_TITLE_GAP = 22;
export const STORY_SMALL_TITLE_GAP = 16;
export const STORY_DOCK_GAP = 10;
export const STORY_PILL_PAD_H = 16;
export const STORY_PILL_FONT_SIZE = 17;

export type StoryHeroTier = "large" | "small" | "none";

export interface StoryStageLayoutInput {
  stageHeight: number;
  fontScale: number;
  titleHeight: number;
  hasBody: boolean;
  bodyNaturalLines: number;
}

export interface StoryStageLayout {
  tier: StoryHeroTier;
  heroSize: number;
  topGap: number;
  titleGap: number;
  bodyLines: 1 | 2 | 3;
}

/** Clamps a raw OS fontScale into a safe positive multiplier capped at `maxScale`. */
export function clampedFontScale(fontScale: number, maxScale: number): number {
  const safe = Number.isFinite(fontScale) && fontScale > 0 ? fontScale : 1;
  return Math.min(Math.max(safe, 1), maxScale);
}

/** Computes character size, vertical spacing, and body line cap without overlap or scrolling. */
export function computeStoryStageLayout(input: StoryStageLayoutInput): StoryStageLayout {
  const titleScale = clampedFontScale(input.fontScale, STORY_TITLE_MAX_FONT_SCALE);
  const bodyScale = clampedFontScale(input.fontScale, STORY_BODY_MAX_FONT_SCALE);
  const lt = STORY_TITLE_LINE_HEIGHT * titleScale;
  const lb = STORY_BODY_LINE_HEIGHT * bodyScale;
  const most = 2 * lt + STORY_TITLE_BODY_GAP + 3 * lb;
  const big = STORY_HERO_LARGE + STORY_LARGE_TITLE_GAP + most + STORY_BOTTOM_MIN_GAP;
  const small = STORY_HERO_SMALL + STORY_SMALL_TITLE_GAP + STORY_BOTTOM_MIN_GAP;

  const H = Math.max(0, Number.isFinite(input.stageHeight) ? input.stageHeight : 0);
  const titleH = Math.max(lt, Number.isFinite(input.titleHeight) ? input.titleHeight : 2 * lt);
  const naturalLines = Math.max(1, Math.min(3, Math.ceil(input.bodyNaturalLines || 1)));
  const realFor = (lines: 1 | 2 | 3): number => titleH + (input.hasBody ? STORY_TITLE_BODY_GAP + Math.min(naturalLines, lines) * lb : 0);

  if (H >= big + STORY_TOP_LARGE_MIN_GAP) {
    return {
      tier: "large",
      heroSize: STORY_HERO_LARGE,
      topGap: STORY_TOP_LARGE_MIN_GAP + (H - big - STORY_TOP_LARGE_MIN_GAP) * 0.2,
      titleGap: STORY_LARGE_TITLE_GAP,
      bodyLines: 3,
    };
  }

  const real3 = realFor(3);
  if (H >= small + real3 + STORY_BOTTOM_MIN_GAP) {
    const rawGap = (H - small - real3) / 2;
    return {
      tier: "small",
      heroSize: STORY_HERO_SMALL,
      topGap: Math.min(STORY_TOP_SMALL_MAX_GAP, Math.max(STORY_TOP_SMALL_MIN_GAP, rawGap)),
      titleGap: STORY_SMALL_TITLE_GAP,
      bodyLines: 3,
    };
  }

  let bodyLines: 1 | 2 | 3 = 3;
  while (bodyLines > 1 && realFor(bodyLines) + 28 > H) {
    bodyLines = (bodyLines - 1) as 1 | 2;
  }
  const finalReal = realFor(bodyLines);
  return {
    tier: "none",
    heroSize: 0,
    topGap: Math.max(STORY_TOP_NONE_MIN_GAP, (H - finalReal) / 2),
    titleGap: 0,
    bodyLines,
  };
}

/**
 * Estimates whether two answer labels can share one horizontal row without wrapping or clipping.
 * Falls back conservatively to stacking whenever width is unknown or either label is close to the limit.
 */
export function twoAnswersFitSideBySide(labels: readonly string[], dockWidth: number, fontScale: number): boolean {
  if (labels.length !== 2) return false;
  const chromeScale = clampedFontScale(fontScale, STORY_CHROME_MAX_FONT_SCALE);
  const effectiveDock = dockWidth > 0 ? dockWidth : 343;
  const innerWidth = (effectiveDock - STORY_DOCK_GAP) / 2 - STORY_PILL_PAD_H * 2;
  if (innerWidth <= 0) return false;
  const approxCharWidth = 9.6 * chromeScale;
  return labels.every((label) => label.trim().length * approxCharWidth <= innerWidth);
}

/** Estimates initial middle-stage height before `onLayout` fires so frame 0 renders at the right tier. */
export function estimateInitialStageHeight(params: {
  windowHeight: number;
  insetTop: number;
  insetBottom: number;
  fontScale: number;
  hasDock: boolean;
  hasDraft: boolean;
  hasMoreLink: boolean;
  answerCount: number;
  stackedAnswers: boolean;
}): number {
  const chromeScale = clampedFontScale(params.fontScale, STORY_CHROME_MAX_FONT_SCALE);
  const headerTop = Math.max(params.insetTop + 8, 20);
  const headerHeight = headerTop + 3 + 14 + Math.max(44, 37 * chromeScale);
  if (!params.hasDock) {
    return Math.max(120, params.windowHeight - headerHeight - Math.max(params.insetBottom, 16));
  }
  const dockBottom = Math.max(params.insetBottom + 18, 32);
  const rows = params.answerCount <= 1 ? 1 : params.stackedAnswers ? params.answerCount : 1;
  const buttonsHeight = rows * 54 + Math.max(0, rows - 1) * STORY_DOCK_GAP;
  const draftHeight = params.hasDraft ? 20 + 60 * chromeScale + STORY_DOCK_GAP : 0;
  const moreHeight = params.hasMoreLink ? 44 + 2 : 0;
  return Math.max(120, params.windowHeight - headerHeight - dockBottom - buttonsHeight - draftHeight - moreHeight);
}

/** Detects truncation from `onTextLayout` across both iOS (extra lines reported) and Android (tail missing). */
export function isTextLayoutTruncated(lines: readonly { text: string }[], fullText: string, maxLines: number): boolean {
  if (lines.length > maxLines) return true;
  if (lines.length < maxLines) return false;
  const normalizedFull = fullText.replace(/\s+/g, " ").trim();
  const normalizedRendered = lines
    .map((line) => line.text)
    .join(" ")
    .replace(/\s+/g, " ")
    .trim();
  if (!normalizedFull || !normalizedRendered) return false;
  return normalizedRendered.length < normalizedFull.length;
}
