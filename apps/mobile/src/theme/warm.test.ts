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
  WARM_PRESET,
  appearanceForLight,
  toggledLight,
  warmChrome,
  warmType,
} from "./warm";

const mono = builtInTheme.tokens;

describe("the warm look", () => {
  it("lays Morning on warm paper with white cards, and Evening on warm charcoal", () => {
    expect([MORNING.surface, MORNING.background]).toEqual(["#FFFFFF", "#F8F6F2"]);
    expect([EVENING.background, EVENING.surface, EVENING.surfaceL2]).toEqual(["#121110", "#181715", "#1C1A18"]);
    expect(QUIET_TONES["warm-morning"]).toBe(MORNING);
    expect(QUIET_TONES["warm-evening"]).toBe(EVENING);
  });

  it("shows under its own preset in either light, whatever the server's tokens", () => {
    expect(quietThemeFor(WARM_PRESET, "light")).toBe("warm-morning");
    expect(quietThemeFor(WARM_PRESET, "dark")).toBe("warm-evening");
    const morning = paletteFrom(mono.light, "light", "standard", WARM_PRESET);
    const evening = paletteFrom(mono.dark, "dark", "standard", WARM_PRESET);
    expect([morning.background, morning.surface, morning.text]).toEqual(["#F8F6F2", "#FFFFFF", "#1B1712"]);
    expect([evening.background, evening.surface, evening.surfaceL2]).toEqual(["#121110", "#181715", "#1C1A18"]);
    // Nothing of the server's cool greys leaks in: the raised card and the statuses are the warm look's own.
    expect(morning.surfaceRaised).toBe(MORNING.surfaceL3);
    expect(evening.done).toBe(EVENING.statusSuccess);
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
    expect(dark.glassTint).toMatch(/^rgba\(36, 34, 31, 0\.\d+\)$/);
    expect([light.glassSolid, dark.glassSolid]).toEqual(["#FFFFFF", "#1C1A18"]);
    expect([light.pillRadius, light.circle, light.capsule, light.dockHeight, light.sheetRadius]).toEqual([999, 44, 44, 54, 28]);
  });

  it("tints the Waiting pill with the sun only at its edge, and keeps its count readable in both lights", () => {
    const light = warmChrome("light");
    const dark = warmChrome("dark");
    expect([light.sunFill, dark.sunFill]).toEqual(["#FFF6E4", "#1C1A18"]);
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
});
