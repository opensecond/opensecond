import { describe, expect, it } from "vitest";
import { DARK_COLORS, LIGHT_COLORS, getSemanticColors, type SemanticColors } from "./colors.js";
import * as barrel from "./index.js";
import { MOTION_DURATION_MS, MOTION_EASING } from "./motion.js";
import { RADII, SPACING } from "./spacing.js";
import { TYPOGRAPHY, type TypographyRole } from "./typography.js";

const COLOR_VALUE_RE = /^(?:#[0-9A-Fa-f]{6}|rgba\(\s*\d{1,3}\s*,\s*\d{1,3}\s*,\s*\d{1,3}\s*,\s*(?:0|1|0?\.\d+)\s*\))$/;
const CUBIC_BEZIER_RE = /^cubic-bezier\(\s*-?\d*\.?\d+\s*,\s*-?\d*\.?\d+\s*,\s*-?\d*\.?\d+\s*,\s*-?\d*\.?\d+\s*\)$/;

const EXPECTED_COLOR_KEYS: readonly (keyof SemanticColors)[] = [
  "bgPrimary",
  "bgSecondary",
  "bgTertiary",
  "bgScrim",
  "surfaceL1",
  "surfaceL2",
  "surfaceL3",
  "surfaceL4",
  "borderLight",
  "borderDefault",
  "borderHeavy",
  "textPrimary",
  "textSecondary",
  "textTertiary",
  "cta",
  "ctaHover",
  "ctaFg",
  "sun",
  "sunHover",
  "sunInk",
  "sunSoft",
  "sunText",
  "statusSuccess",
  "statusWarning",
  "statusError",
  "statusInfo",
  "statusSuccessBg",
  "statusWarningBg",
  "statusErrorBg",
  "statusInfoBg",
  "statusSuccessText",
  "statusWarningText",
  "statusErrorText",
  "statusInfoText",
  "selectedBg",
  "insetBg",
];

describe("semantic colors", () => {
  it("keeps exact 36-key parity between light and dark palettes", () => {
    const expectedSorted = [...EXPECTED_COLOR_KEYS].sort();
    expect(Object.keys(LIGHT_COLORS).sort()).toEqual(expectedSorted);
    expect(Object.keys(DARK_COLORS).sort()).toEqual(expectedSorted);
    expect(expectedSorted).toHaveLength(36);
  });

  it("uses non-empty trimmed #RRGGBB or rgba(...) values for every color token", () => {
    for (const palette of [LIGHT_COLORS, DARK_COLORS]) {
      for (const value of Object.values(palette) as string[]) {
        expect(value.length).toBeGreaterThan(0);
        expect(value.trim()).toBe(value);
        expect(value).toMatch(COLOR_VALUE_RE);
      }
    }
  });

  it("returns the matching palette from getSemanticColors", () => {
    expect(getSemanticColors("light")).toBe(LIGHT_COLORS);
    expect(getSemanticColors("dark")).toBe(DARK_COLORS);
  });

  it("matches OpenSecond Morning and Evening palette anchors", () => {
    expect(LIGHT_COLORS.bgPrimary).toBe("#FFFFFF");
    expect(LIGHT_COLORS.bgSecondary).toBe("#FBF8F2");
    expect(LIGHT_COLORS.textPrimary).toBe("#1B1712");
    expect(LIGHT_COLORS.sun).toBe("#FFB84D");
    expect(LIGHT_COLORS.cta).toBe("#1B1712");
    expect(LIGHT_COLORS.statusSuccess).toBe("#1F7A4D");
    expect(LIGHT_COLORS.statusInfo).toBe("#2F72C4");

    expect(DARK_COLORS.bgPrimary).toBe("#121110");
    expect(DARK_COLORS.bgSecondary).toBe("#181715");
    expect(DARK_COLORS.textPrimary).toBe("#F5F2EC");
    expect(DARK_COLORS.sun).toBe("#FFB84D");
    expect(DARK_COLORS.cta).toBe("#F5F2EC");
    expect(DARK_COLORS.statusSuccess).toBe("#7FD3A3");
    expect(DARK_COLORS.statusInfo).toBe("#7DB2F0");
  });

  it("freezes LIGHT_COLORS and DARK_COLORS against mutation", () => {
    expect(Object.isFrozen(LIGHT_COLORS)).toBe(true);
    expect(Object.isFrozen(DARK_COLORS)).toBe(true);
    expect(() => {
      (LIGHT_COLORS as { bgPrimary: string }).bgPrimary = "#000000";
    }).toThrow(TypeError);
    expect(() => {
      (DARK_COLORS as { bgPrimary: string }).bgPrimary = "#FFFFFF";
    }).toThrow(TypeError);
  });
});

describe("spacing and radii", () => {
  it("keeps strictly monotonic SPACING and RADII scales", () => {
    const spacingOrder = [SPACING.none, SPACING.xxs, SPACING.xs, SPACING.sm, SPACING.md, SPACING.lg, SPACING.xl, SPACING.xxl];
    for (let i = 1; i < spacingOrder.length; i++) {
      expect(spacingOrder[i]!).toBeGreaterThan(spacingOrder[i - 1]!);
    }

    const radiiOrder = [RADII.none, RADII.xs, RADII.sm, RADII.md, RADII.lg, RADII.xl, RADII.full];
    for (let i = 1; i < radiiOrder.length; i++) {
      expect(radiiOrder[i]!).toBeGreaterThan(radiiOrder[i - 1]!);
    }
  });

  it("freezes SPACING and RADII against mutation", () => {
    expect(Object.isFrozen(SPACING)).toBe(true);
    expect(Object.isFrozen(RADII)).toBe(true);
    expect(() => {
      (SPACING as { md: number }).md = 999;
    }).toThrow(TypeError);
    expect(() => {
      (RADII as { md: number }).md = 999;
    }).toThrow(TypeError);
  });
});

describe("typography", () => {
  it("keeps a monotonic typography scale with valid metrics", () => {
    const fullOrder: readonly TypographyRole[] = ["micro", "caption", "body", "bodyStrong", "title", "heading"];
    for (let i = 0; i < fullOrder.length; i++) {
      const style = TYPOGRAPHY[fullOrder[i]!];
      expect(style.lineHeight).toBeGreaterThanOrEqual(style.fontSize);
      expect(Number.isFinite(style.letterSpacing)).toBe(true);
      if (i > 0) {
        const prev = TYPOGRAPHY[fullOrder[i - 1]!];
        expect(style.fontSize).toBeGreaterThanOrEqual(prev.fontSize);
        expect(style.lineHeight).toBeGreaterThanOrEqual(prev.lineHeight);
      }
    }

    const strictOrder: readonly TypographyRole[] = ["micro", "caption", "body", "title", "heading"];
    for (let i = 1; i < strictOrder.length; i++) {
      const curr = TYPOGRAPHY[strictOrder[i]!];
      const prev = TYPOGRAPHY[strictOrder[i - 1]!];
      expect(curr.fontSize).toBeGreaterThan(prev.fontSize);
      expect(curr.lineHeight).toBeGreaterThan(prev.lineHeight);
    }

    expect(Number(TYPOGRAPHY.bodyStrong.fontWeight)).toBeGreaterThan(Number(TYPOGRAPHY.body.fontWeight));
  });

  it("deeply freezes TYPOGRAPHY and every role style object", () => {
    expect(Object.isFrozen(TYPOGRAPHY)).toBe(true);
    expect(() => {
      (TYPOGRAPHY as { body: typeof TYPOGRAPHY.body }).body = TYPOGRAPHY.title;
    }).toThrow(TypeError);

    for (const style of Object.values(TYPOGRAPHY)) {
      expect(Object.isFrozen(style)).toBe(true);
      expect(() => {
        (style as { fontSize: number }).fontSize = 999;
      }).toThrow(TypeError);
    }
  });
});

describe("motion", () => {
  it("keeps strictly monotonic durations and valid cubic-bezier easings", () => {
    const durationOrder = [MOTION_DURATION_MS.instant, MOTION_DURATION_MS.fast, MOTION_DURATION_MS.normal, MOTION_DURATION_MS.slow];
    for (let i = 1; i < durationOrder.length; i++) {
      expect(durationOrder[i]!).toBeGreaterThan(durationOrder[i - 1]!);
    }

    for (const easing of Object.values(MOTION_EASING) as string[]) {
      expect(easing.length).toBeGreaterThan(0);
      expect(easing.trim()).toBe(easing);
      expect(easing).toMatch(CUBIC_BEZIER_RE);
    }
  });

  it("freezes MOTION_DURATION_MS and MOTION_EASING against mutation", () => {
    expect(Object.isFrozen(MOTION_DURATION_MS)).toBe(true);
    expect(Object.isFrozen(MOTION_EASING)).toBe(true);
    expect(() => {
      (MOTION_DURATION_MS as { fast: number }).fast = 999;
    }).toThrow(TypeError);
    expect(() => {
      (MOTION_EASING as { standard: string }).standard = "linear";
    }).toThrow(TypeError);
  });
});

describe("barrel exports", () => {
  it("re-exports exact references from all subpath modules", () => {
    expect(barrel.LIGHT_COLORS).toBe(LIGHT_COLORS);
    expect(barrel.DARK_COLORS).toBe(DARK_COLORS);
    expect(barrel.getSemanticColors).toBe(getSemanticColors);
    expect(barrel.SPACING).toBe(SPACING);
    expect(barrel.RADII).toBe(RADII);
    expect(barrel.TYPOGRAPHY).toBe(TYPOGRAPHY);
    expect(barrel.MOTION_DURATION_MS).toBe(MOTION_DURATION_MS);
    expect(barrel.MOTION_EASING).toBe(MOTION_EASING);
  });
});
