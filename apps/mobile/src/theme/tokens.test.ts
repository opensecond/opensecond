import { SPACING } from "@opensecond/design-tokens/spacing";
import { describe, expect, it } from "vitest";
import { DEFAULT_APPEARANCE_OPTIONS, resolveThemeOptions } from "./builtIn";
import {
  dividerWidthFor,
  drawerWidthFor,
  fontFamilyFor,
  radiusFor,
  shellChrome,
  spacing,
  spacingByDensity,
  spacingFor,
  type,
  typeFor,
} from "./tokens";

describe("type scale", () => {
  it("sets body at iOS's 17 on iOS and Material's 16 on Android, the rest alike", () => {
    expect(typeFor("ios").body.fontSize).toBe(17);
    expect(typeFor("android").body.fontSize).toBe(16);
    expect(typeFor("android").body.lineHeight).toBe(type.body.lineHeight);
    expect(typeFor("android").headline).toEqual(type.headline);
  });

  it("applies font choices across iOS and Android", () => {
    expect(fontFamilyFor("sans", "ios")).toBeUndefined();
    expect(fontFamilyFor("sans", "android")).toBeUndefined();
    expect(fontFamilyFor("geometric", "ios")).toBe("Avenir Next");
    expect(fontFamilyFor("geometric", "android")).toBe("sans-serif-condensed");
    expect(fontFamilyFor("editorial", "ios")).toBe("Georgia");
    expect(fontFamilyFor("editorial", "android")).toBe("serif");
    expect(fontFamilyFor("mono", "ios")).toBe("Menlo");
    expect(fontFamilyFor("mono", "android")).toBe("monospace");

    expect(typeFor("ios", "editorial").body.fontFamily).toBe("Georgia");
    expect(typeFor("android", "geometric").headline.fontFamily).toBe("sans-serif-condensed");
    expect(typeFor("ios", "mono").caption.fontFamily).toBe("Menlo");
  });
});

describe("spacing, radius, contrast, and option normalization", () => {
  it("scales spacing monotonically from compact to comfortable to spacious", () => {
    const compact = spacingFor("compact");
    const comfortable = spacingFor("comfortable");
    const spacious = spacingFor("spacious");
    expect(compact.md).toBeLessThan(comfortable.md);
    expect(comfortable.md).toBeLessThan(spacious.md);
    expect(compact.lg).toBeLessThan(comfortable.lg);
    expect(comfortable.lg).toBeLessThan(spacious.lg);
  });

  it("sources comfortable spacing directly from @opensecond/design-tokens", () => {
    const expected = {
      xs: SPACING.xs,
      sm: SPACING.sm,
      md: SPACING.md,
      lg: SPACING.lg,
      xl: SPACING.xl,
      xxl: SPACING.xxl,
    };
    expect(spacingByDensity.comfortable).toEqual(expected);
    expect(spacing).toEqual(expected);
  });

  it("scales corner radii cleanly across sharp, balanced, and rounded", () => {
    const sharp = radiusFor("sharp");
    const balanced = radiusFor("balanced");
    const rounded = radiusFor("rounded");
    expect(sharp.md).toBeLessThan(balanced.md);
    expect(balanced.md).toBeLessThan(rounded.md);
    expect(sharp.pill).toBeLessThan(balanced.pill);
    expect(balanced.pill).toBe(999);
    expect(rounded.pill).toBe(999);
  });

  it("sharpens divider width when high contrast is active", () => {
    expect(dividerWidthFor("standard", 0.5)).toBe(0.5);
    expect(dividerWidthFor("high", 0.5)).toBe(1);
  });

  it("fills safe v2 defaults when server choice omits or sends unknown option values", () => {
    expect(resolveThemeOptions(undefined)).toEqual(DEFAULT_APPEARANCE_OPTIONS);
    expect(resolveThemeOptions({ preset: "paper", appearance: "dark", accent: null, at: null })).toEqual(DEFAULT_APPEARANCE_OPTIONS);
    expect(
      resolveThemeOptions({
        density: "compact",
        radius: "rounded",
        font: "editorial",
        contrast: "high",
        chatStyle: "bubbles",
      }),
    ).toEqual({
      density: "compact",
      radius: "rounded",
      font: "editorial",
      contrast: "high",
      chatStyle: "bubbles",
    });
    expect(
      resolveThemeOptions({
        // Test runtime resilience against future/unknown server enum strings.
        density: "ultra" as never,
        font: "comic" as never,
        chatStyle: "bubbles",
      }),
    ).toEqual({
      ...DEFAULT_APPEARANCE_OPTIONS,
      chatStyle: "bubbles",
    });
  });
});

describe("phone shell chrome", () => {
  it("matches the desktop shell: a 48px top bar, a 288px drawer over a black/80 scrim, 500ms in and 300ms out", () => {
    expect(shellChrome.topBarHeight).toBe(48);
    expect(shellChrome.drawerWidth).toBe(288);
    expect(shellChrome.drawerScrim).toBe("rgba(0, 0, 0, 0.8)");
    expect(shellChrome.drawerInMs).toBe(500);
    expect(shellChrome.drawerOutMs).toBe(300);
    expect(shellChrome.contentColumn).toBe(768);
  });

  it("keeps the drawer at 288px and leaves a sliver of a very narrow screen to tap closed", () => {
    expect(drawerWidthFor(390)).toBe(288);
    expect(drawerWidthFor(320)).toBe(272);
    expect(drawerWidthFor(0)).toBe(288);
    expect(drawerWidthFor(Number.NaN)).toBe(288);
  });
});
