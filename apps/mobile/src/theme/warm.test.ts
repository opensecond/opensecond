import { DARK_COLORS, LIGHT_COLORS } from "@opensecond/design-tokens/colors";
import { describe, expect, it } from "vitest";
import { builtInTheme } from "./builtIn";
import { typeFor } from "./tokens";
import { contrast, paletteFrom } from "./colors";
import { QUIET_TONES, quietThemeFor } from "./quiet";
import {
  CAST_COLORS,
  CAST_ROLES,
  EVENING,
  MORNING,
  SUN,
  SUN_INK,
  SUN_PRESSED,
  WARM_PRESET,
  appearanceForLight,
  toggledLight,
  warmChrome,
  warmType,
} from "./warm";

const mono = builtInTheme.tokens;

describe("the warm look", () => {
  it("lays Morning on warm paper with white cards, and Evening on dark neutral charcoal", () => {
    expect([MORNING.surface, MORNING.background]).toEqual(["#FFFFFF", "#F8F6F2"]);
    expect([EVENING.background, EVENING.surface, EVENING.surfaceL2]).toEqual(["#0D0D0D", "#141414", "#191919"]);
    expect(QUIET_TONES["warm-morning"]).toBe(MORNING);
    expect(QUIET_TONES["warm-evening"]).toBe(EVENING);
  });

  it("shows under its own preset in either light, whatever the server's tokens", () => {
    expect(quietThemeFor(WARM_PRESET, "light")).toBe("warm-morning");
    expect(quietThemeFor(WARM_PRESET, "dark")).toBe("warm-evening");
    const morning = paletteFrom(mono.light, "light", "standard", WARM_PRESET);
    const evening = paletteFrom(mono.dark, "dark", "standard", WARM_PRESET);
    expect([morning.background, morning.surface, morning.text]).toEqual(["#F8F6F2", "#FFFFFF", "#1B1712"]);
    expect([evening.background, evening.surface, evening.surfaceL2]).toEqual(["#0D0D0D", "#141414", "#191919"]);
    // Nothing of the server's cool greys leaks in: the raised card and the statuses are the warm look's own.
    expect(morning.surfaceRaised).toBe(MORNING.surfaceL3);
    expect(evening.done).toBe(EVENING.statusSuccess);
  });

  it("has no brown in the Evening's grounds, edges or glass: pure greys, each layer a step lighter than the last", () => {
    const dark = warmChrome("dark");
    const { background, insetBg, surface, surfaceL1, surfaceL2, surfaceL3, surfaceL4, borderLight, borderDefault, borderHeavy } = EVENING;
    const { brandAccentBg, focalSoft, controlFill, controlActive, controlEdge, controlOff, selectedBg, selectedBorder } = EVENING;
    const greys = [background, insetBg, surface, surfaceL1, surfaceL2, surfaceL3, surfaceL4, borderLight, borderDefault, borderHeavy]
      .concat(brandAccentBg, focalSoft, controlFill, controlActive, controlEdge, controlOff, selectedBg, selectedBorder)
      .concat(dark.paper, dark.userBubble, dark.sunFill, dark.glassSolid);
    for (const grey of greys) expect(grey).toMatch(/^#([0-9A-F]{2})\1\1$/);
    for (const glass of [dark.glassTint, dark.glassEdge, dark.glassHighlight, dark.track]) expect(glass).toMatch(/^rgba\((\d+), \1, \1, /);
    const steps = [insetBg, background, surface, surfaceL2, surfaceL3, surfaceL4].map((hex) => parseInt(hex.slice(1, 3), 16));
    for (let i = 1; i < steps.length; i++) expect(steps[i]! - steps[i - 1]!).toBeGreaterThanOrEqual(5);
  });

  it("keeps the Evening's status words and marks readable on their badges and on every ground", () => {
    const e = EVENING;
    const badges = [
      [e.statusSuccessText, e.statusSuccessBg],
      [e.statusWarningText, e.statusWarningBg],
      [e.statusErrorText, e.statusErrorBg],
      [e.statusInfoText, e.statusInfoBg],
    ] as const;
    for (const [ink, ground] of badges) expect(contrast(ink, ground)).toBeGreaterThanOrEqual(4.5);
    for (const mark of [e.statusSuccess, e.statusWarning, e.statusError, e.statusInfo]) {
      for (const ground of [e.background, e.surface, e.surfaceL2, e.surfaceL3, e.surfaceL4]) {
        expect(contrast(mark, ground)).toBeGreaterThanOrEqual(4.5);
      }
    }
    // The faintest ink reads even on the most raised layer.
    expect(contrast(e.textTertiary, e.surfaceL4)).toBeGreaterThanOrEqual(4.5);
    // Ink on glass, as solid as its tint gets over the page and where no glass is drawn.
    expect(contrast(e.textTertiary, warmChrome("dark").glassSolid)).toBeGreaterThanOrEqual(4.5);
    expect(contrast(e.text, "#1E1E1E")).toBeGreaterThanOrEqual(7);
  });

  it("keeps every ink tier readable on every warm ground", () => {
    for (const tones of [MORNING, EVENING]) {
      for (const ground of [tones.background, tones.surface, tones.surfaceL2, tones.surfaceL3]) {
        expect(contrast(tones.text, ground)).toBeGreaterThanOrEqual(7);
        expect(contrast(tones.textSecondary, ground)).toBeGreaterThanOrEqual(4.5);
        expect(contrast(tones.textTertiary, ground)).toBeGreaterThanOrEqual(4.5);
      }
    }
  });

  it("keeps the sun out of the palette: it means only yes, or that something waits on you", () => {
    for (const scheme of ["light", "dark"] as const) {
      const palette = paletteFrom(mono[scheme], scheme, "standard", WARM_PRESET);
      expect(Object.values(palette)).not.toContain(SUN);
      expect(warmChrome(scheme).sun).toBe("#FFB84D");
      expect(contrast(warmChrome(scheme).sunInk, SUN)).toBeGreaterThanOrEqual(7);
    }
  });

  it("casts five members in gold, sky blue, violet, coral and emerald, in both lights", () => {
    expect(CAST_ROLES).toEqual(["lead", "coder", "scout", "everyday", "guard"]);
    for (const scheme of ["light", "dark"] as const) {
      const cast = CAST_COLORS[scheme];
      expect(new Set(Object.values(cast)).size).toBe(5);
      for (const color of Object.values(cast)) expect(color).toMatch(/^#[0-9A-F]{6}$/);
    }
  });

  it("gives floating pills and the dock translucent Liquid Glass tokens, with a solid stand-in", () => {
    const light = warmChrome("light");
    const dark = warmChrome("dark");
    expect(light.glassTint).toMatch(/^rgba\(255, 255, 255, 0\.\d+\)$/);
    expect(dark.glassTint).toMatch(/^rgba\(30, 30, 30, 0\.\d+\)$/);
    expect([light.glassSolid, dark.glassSolid]).toEqual(["#FFFFFF", "#191919"]);
    expect([light.pillRadius, light.circle, light.capsule, light.dockHeight, light.sheetRadius]).toEqual([999, 44, 44, 54, 28]);
  });

  it("tints the Waiting pill with the sun only at its edge, and keeps its count readable in both lights", () => {
    const light = warmChrome("light");
    const dark = warmChrome("dark");
    expect([light.sunFill, dark.sunFill]).toEqual(["#FFF6E4", "#191919"]);
    expect(contrast(light.waitingInk, light.sunFill)).toBeGreaterThanOrEqual(7);
    expect(contrast(dark.waitingInk, dark.sunFill)).toBeGreaterThanOrEqual(7);
    expect(contrast(MORNING.text, light.userBubble)).toBeGreaterThanOrEqual(7);
    expect(contrast(EVENING.text, dark.userBubble)).toBeGreaterThanOrEqual(7);
    expect(contrast(light.mintInk, light.mintBg)).toBeGreaterThanOrEqual(4.5);
    expect(contrast(dark.mintInk, dark.mintBg)).toBeGreaterThanOrEqual(4.5);
  });

  it("follows the phone by default, and the switch goes to the other light", () => {
    expect(appearanceForLight("system")).toBe("system");
    expect(appearanceForLight("morning")).toBe("light");
    expect(appearanceForLight("evening")).toBe("dark");
    expect(toggledLight("light")).toBe("evening");
    expect(toggledLight("dark")).toBe("morning");
  });

  it("sets the chat at 16/22.5 in the warm look only", () => {
    const warm = warmType(typeFor("ios"), true);
    const other = warmType(typeFor("ios"), false);
    expect([warm.chat.fontSize, warm.chat.lineHeight]).toEqual([16, 22.5]);
    expect(other.chat.fontSize).toBe(14.5);
    expect(warm.body).toEqual(other.body);
  });

  it("sources shared sun, CTA, ink, Morning surface, and status tokens from @opensecond/design-tokens", () => {
    expect([SUN, SUN_PRESSED, SUN_INK]).toEqual([LIGHT_COLORS.sun, LIGHT_COLORS.sunHover, LIGHT_COLORS.sunInk]);
    expect(MORNING).toMatchObject({
      surface: LIGHT_COLORS.bgPrimary,
      text: LIGHT_COLORS.textPrimary,
      surfaceL1: LIGHT_COLORS.surfaceL1,
      surfaceL2: LIGHT_COLORS.surfaceL2,
      brand: LIGHT_COLORS.cta,
      brandFg: LIGHT_COLORS.ctaFg,
      focal: LIGHT_COLORS.cta,
      focalText: LIGHT_COLORS.cta,
      onFocal: LIGHT_COLORS.ctaFg,
      cta: LIGHT_COLORS.cta,
      ctaFg: LIGHT_COLORS.ctaFg,
      controlActive: LIGHT_COLORS.surfaceL1,
      statusSuccess: LIGHT_COLORS.statusSuccess,
      statusWarning: LIGHT_COLORS.statusWarning,
      statusError: LIGHT_COLORS.statusError,
      statusInfo: LIGHT_COLORS.statusInfo,
      statusSuccessBg: LIGHT_COLORS.statusSuccessBg,
      statusWarningBg: LIGHT_COLORS.statusWarningBg,
      statusErrorBg: LIGHT_COLORS.statusErrorBg,
      statusInfoBg: LIGHT_COLORS.statusInfoBg,
      statusSuccessText: LIGHT_COLORS.statusSuccessText,
      statusWarningText: LIGHT_COLORS.statusWarningText,
      statusErrorText: LIGHT_COLORS.statusErrorText,
      statusInfoText: LIGHT_COLORS.statusInfoText,
    });
    expect(EVENING).toMatchObject({
      text: DARK_COLORS.textPrimary,
      brand: DARK_COLORS.cta,
      brandHover: DARK_COLORS.ctaHover,
      focal: DARK_COLORS.cta,
      focalText: DARK_COLORS.cta,
      cta: DARK_COLORS.cta,
      ctaPressed: DARK_COLORS.ctaHover,
      statusSuccess: DARK_COLORS.statusSuccess,
      statusWarning: DARK_COLORS.statusWarning,
      statusError: DARK_COLORS.statusError,
      statusInfo: DARK_COLORS.statusInfo,
      statusSuccessBg: DARK_COLORS.statusSuccessBg,
      statusWarningBg: DARK_COLORS.statusWarningBg,
      statusErrorBg: DARK_COLORS.statusErrorBg,
      statusInfoBg: DARK_COLORS.statusInfoBg,
      statusSuccessText: DARK_COLORS.statusSuccessText,
      statusWarningText: DARK_COLORS.statusWarningText,
      statusErrorText: DARK_COLORS.statusErrorText,
      statusInfoText: DARK_COLORS.statusInfoText,
    });
  });
});
