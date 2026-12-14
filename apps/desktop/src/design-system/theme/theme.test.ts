import fs from "node:fs";
import path from "node:path";
import { describe, expect, it } from "vitest";
import {
  builtInPresets,
  builtInTheme,
  linearDark,
  linearLight,
  liquidGlassDark,
  monochromeDark,
  monochromeLight,
  paperDark,
  paperLight,
  pureBlackDark,
} from "./builtIn.ts";
import { QUIET_PALETTES, quietThemeFor, type QuietPalette, type QuietThemeId } from "./quietThemes.ts";
import {
  apcaContrast,
  applyHighContrastTokens,
  contrastRatio,
  normalizeHex,
  oklchLightness,
  readableOn,
  THEIRS_MIN_CONTRAST,
  theirsBubbleFill,
  tintedPillColors,
} from "./colorMath.ts";
import { tokensToCssVars } from "./cssTokens.ts";

/** An `hsl(h s% l% / a)` or `#RRGGBB` colour as linear-free sRGB channels 0..1 plus alpha. */
type Rgba = readonly [number, number, number, number];

function parseColor(value: string): Rgba {
  const hex = /^#([0-9a-f]{6})$/i.exec(value);
  if (hex) {
    const n = Number.parseInt(hex[1]!, 16);
    return [((n >> 16) & 255) / 255, ((n >> 8) & 255) / 255, (n & 255) / 255, 1];
  }
  const rgba = /^rgba\((\d+), (\d+), (\d+), ([\d.]+)\)$/.exec(value);
  if (rgba) return [Number(rgba[1]) / 255, Number(rgba[2]) / 255, Number(rgba[3]) / 255, Number(rgba[4])];
  const m = /^hsl\(([\d.]+) ([\d.]+)% ([\d.]+)%(?: \/ ([\d.]+))?\)$/.exec(value);
  if (!m) throw new Error(`unparsed colour ${value}`);
  const h = Number(m[1]) / 360;
  const sat = Number(m[2]) / 100;
  const l = Number(m[3]) / 100;
  const a = m[4] === undefined ? 1 : Number(m[4]);
  const q = l < 0.5 ? l * (1 + sat) : l + sat - l * sat;
  const p = 2 * l - q;
  const channel = (t0: number) => {
    const t = t0 < 0 ? t0 + 1 : t0 > 1 ? t0 - 1 : t0;
    if (t < 1 / 6) return p + (q - p) * 6 * t;
    if (t < 1 / 2) return q;
    if (t < 2 / 3) return p + (q - p) * (2 / 3 - t) * 6;
    return p;
  };
  return [channel(h + 1 / 3), channel(h), channel(h - 1 / 3), a];
}

/** Paints `fg` (with its alpha) over an opaque `ground`. */
function over(fg: string | Rgba, ground: Rgba): Rgba {
  const c = typeof fg === "string" ? parseColor(fg) : fg;
  const a = c[3];
  return [c[0] * a + ground[0] * (1 - a), c[1] * a + ground[1] * (1 - a), c[2] * a + ground[2] * (1 - a), 1];
}

function luminance(c: Rgba): number {
  const lin = (v: number) => (v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4);
  return 0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2]);
}

function ratio(a: Rgba, b: Rgba): number {
  const la = luminance(a);
  const lb = luminance(b);
  return (Math.max(la, lb) + 0.05) / (Math.min(la, lb) + 0.05);
}

/** An opaque composite as `#RRGGBB`, for the colorMath APCA and OKLCH helpers. */
function hex(c: Rgba): string {
  return `#${[c[0], c[1], c[2]]
    .map((v) =>
      Math.round(v * 255)
        .toString(16)
        .padStart(2, "0"),
    )
    .join("")}`;
}

/** APCA Lc magnitude of an ink painted on a composited ground. */
function lc(ink: string, ground: Rgba): number {
  return Math.abs(apcaContrast(hex(over(ink, ground)), hex(ground)));
}

/** The OKLab hue plane (a, b) of an opaque composite: where it sits around neutral grey. */
function hueAb(c: Rgba): readonly [number, number] {
  const lin = (v: number) => (v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4);
  const [r, g, b] = [lin(c[0]), lin(c[1]), lin(c[2])];
  const l = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b);
  const m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b);
  const s = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b);
  return [1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s, 0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s];
}

/**
 * The opaque grounds a quiet theme paints, composited as they stack: the window (Liquid Glass's ambient field, at
 * its darkest and at its brightest glow), the chrome and sidebar on it, the inset panel on it, and every ladder step,
 * popover and field on the panel.
 */
function quietGrounds(p: QuietPalette, windowGround: Rgba) {
  const panel = over(p.desktopContent, windowGround);
  return {
    text: {
      chrome: over(p.desktopChrome, windowGround),
      sidebar: over(p.desktopSidebar, windowGround),
      panel,
      bgPrimary: over(p.bgPrimary, windowGround),
      l1: over(p.surfaceL1, panel),
      l2: over(p.surfaceL2, panel),
      l3: over(p.surfaceL3, panel),
      popover: over(p.popoverBg, panel),
      input: over(p.inputBg, panel),
      raised: over(p.bgTertiary, panel),
    },
    selected: { l4: over(p.surfaceL4, panel), controlActive: over(p.controlActive, panel) },
  };
}

const OPAQUE_WHITE: Rgba = [1, 1, 1, 1];
const GLASS_DARK: Rgba = parseColor("#07070A");
const GLASS_GLOW: Rgba = over("hsl(238 50% 58% / 0.08)", over("hsl(232 60% 62% / 0.22)", GLASS_DARK));

function windowGroundsFor(id: QuietThemeId): Rgba[] {
  if (id === "liquid-glass") return [GLASS_DARK, GLASS_GLOW];
  return [id === "light" ? OPAQUE_WHITE : parseColor("#000000")];
}

describe("Theme tokens and WCAG AA contrast", () => {
  it("matches server v3 Monochrome default and preserves Linear and Paper tokens", () => {
    expect(builtInTheme.version).toBe(3);
    expect(builtInTheme.choice.preset).toBe("monochrome");
    expect(builtInTheme.choice.density).toBe("comfortable");
    expect(builtInTheme.choice.radius).toBe("balanced");
    expect(builtInTheme.choice.font).toBe("sans");
    expect(builtInTheme.choice.contrast).toBe("standard");
    expect(builtInTheme.choice.chatStyle).toBe("open");
    expect(builtInPresets).toHaveLength(17);
    expect(builtInPresets.slice(0, 3).map((p) => p.id)).toEqual(["monochrome", "pure-black", "liquid-glass"]);
    expect(builtInTheme.tokens.light.accent).toBe("#0A0A0A");
    expect(builtInTheme.tokens.dark.accent).toBe("#D6D2C7");
    expect(linearLight.background).toBe("#F9FAFB");
    expect(linearLight.accent).toBe("#4F46E5");
    expect(linearDark.background).toBe("#0B0C0E");
    expect(linearDark.accent).toBe("#818CF8");
    expect(paperLight.background).toBe("#F6F0E6");
    expect(paperLight.accent).toBe("#B83D0C");
    expect(paperDark.background).toBe("#15110E");
    expect(paperDark.accent).toBe("#FF9A5A");
  });

  it("maintains WCAG AA >= 4.5:1 across text, muted, faint, accent, and status tokens in standard and high contrast", () => {
    for (const preset of builtInPresets) {
      for (const baseTokens of [preset.light, preset.dark]) {
        for (const tokens of [baseTokens, applyHighContrastTokens(baseTokens)]) {
          expect(contrastRatio(tokens.text, tokens.surface)).toBeGreaterThanOrEqual(4.5);
          expect(contrastRatio(tokens.muted, tokens.surface)).toBeGreaterThanOrEqual(4.5);
          expect(contrastRatio(tokens.faint, tokens.surface)).toBeGreaterThanOrEqual(4.5);
          expect(contrastRatio(tokens.accent, tokens.surface)).toBeGreaterThanOrEqual(4.5);
          expect(contrastRatio(tokens.onAccent, tokens.accent)).toBeGreaterThanOrEqual(4.5);
          expect(contrastRatio(tokens.success, tokens.surface)).toBeGreaterThanOrEqual(4.5);
          expect(contrastRatio(tokens.warn, tokens.surface)).toBeGreaterThanOrEqual(4.5);
          expect(contrastRatio(tokens.danger, tokens.surface)).toBeGreaterThanOrEqual(4.5);
          expect(contrastRatio(tokens.info, tokens.surface)).toBeGreaterThanOrEqual(4.5);

          for (const statusHex of [tokens.success, tokens.warn, tokens.danger, tokens.info]) {
            const pill = tintedPillColors(statusHex, tokens.surface);
            expect(contrastRatio(pill.text, pill.fill)).toBeGreaterThanOrEqual(4.5);
          }

          for (const [scheme, vars] of [
            [baseTokens === preset.dark ? "dark" : "light", tokensToCssVars(tokens, baseTokens === preset.dark ? "dark" : "light")],
          ] as const) {
            expect(contrastRatio(tokens.muted, vars["--eh-quote-card-bg"] ?? ""), `${preset.id} ${scheme} card`).toBeGreaterThanOrEqual(
              4.5,
            );
            expect(contrastRatio(tokens.muted, vars["--eh-quote-bubble-bg"] ?? ""), `${preset.id} ${scheme} bubble`).toBeGreaterThanOrEqual(
              4.5,
            );
            expect(
              contrastRatio(tokens.muted, vars["--eh-quote-surface-bg"] ?? ""),
              `${preset.id} ${scheme} surface`,
            ).toBeGreaterThanOrEqual(4.5);
            expect(contrastRatio(tokens.muted, vars["--eh-quote-pill-bg"] ?? ""), `${preset.id} ${scheme} pill`).toBeGreaterThanOrEqual(
              4.5,
            );
          }
        }
      }
    }
  });

  it("separates assistant bubble from surface in dark mode", () => {
    for (const preset of builtInPresets) {
      const darkBubble = theirsBubbleFill(preset.dark, true);
      expect(contrastRatio(darkBubble, preset.dark.surface)).toBeGreaterThanOrEqual(THEIRS_MIN_CONTRAST);
      expect(contrastRatio(darkBubble, preset.dark.background)).toBeGreaterThanOrEqual(1.25);
    }
  });

  it("emits complete CSS variables for light, dark, and appearance options", () => {
    const vars = tokensToCssVars(linearDark, "dark");
    expect(vars["--eh-bg"]).toBe("#0B0C0E");
    expect(vars["--eh-surface"]).toBe("#111215");
    expect(vars["--eh-accent"]).toBe("#818CF8");
    expect(vars["--eh-goal-1"]).toBe("#FF9F0A");
    expect(vars["--eh-radius-sm"]).toBe("6px");
    expect(vars["--eh-radius-md"]).toBe("9px");
    expect(vars["--eh-radius-lg"]).toBe("12px");
    expect(vars["--eh-radius-row"]).toBe("8px");
    expect(vars["--eh-radius-bubble"]).toBe("18px");
    expect(vars["--eh-radius-composer"]).toBe("20px");
    expect(vars["--eh-control-h-sm"]).toBe("28px");
    expect(vars["--eh-control-h-md"]).toBe("32px");
    expect(vars["--eh-control-h-lg"]).toBe("36px");
    expect(vars["--eh-card-pad"]).toBe("14px");
    expect(vars["--eh-font-ui"]).toMatch(/^"Inter", /);
    expect(vars["--eh-font-size-base"]).toBe("14px");

    const compactSharpMono = tokensToCssVars(applyHighContrastTokens(linearLight), "light", {
      density: "compact",
      radius: "sharp",
      font: "mono",
      contrast: "high",
      chatStyle: "bubbles",
    });
    expect(compactSharpMono["--eh-radius-sm"]).toBe("4px");
    expect(compactSharpMono["--eh-radius-lg"]).toBe("8px");
    expect(compactSharpMono["--eh-font-size-base"]).toBe("13px");
    expect(compactSharpMono["--eh-control-h-md"]).toBe("30px");
    expect(compactSharpMono["--eh-font-ui"]).toContain("JetBrains Mono");
    expect(compactSharpMono["--eh-border"]).toBe(applyHighContrastTokens(linearLight).border);
    expect(compactSharpMono["--eh-border"]).not.toBe(tokensToCssVars(linearLight, "light")["--eh-border"]);

    const spaciousRoundedEditorial = tokensToCssVars(linearDark, "dark", {
      density: "spacious",
      radius: "rounded",
      font: "editorial",
      contrast: "standard",
      chatStyle: "open",
    });
    expect(spaciousRoundedEditorial["--eh-radius-lg"]).toBe("20px");
    expect(spaciousRoundedEditorial["--eh-font-size-base"]).toBe("14px");
    expect(spaciousRoundedEditorial["--eh-font-ui"]).toContain("Newsreader");
    expect(readableOn("#FFFDF9")).toBe("#0B0D10");
    expect(normalizeHex("#abc")).toBe("#AABBCC");
  });

  it("swaps in the quiet monochrome palettes for the four themes and leaves earlier presets alone", () => {
    const light = tokensToCssVars(monochromeLight, "light", { preset: "monochrome" });
    expect(light["--eh-brand"]).toBe("#1F2024");
    expect(light["--eh-border-default"]).toBe("rgba(31, 32, 36, 0.09)");
    expect(light["--eh-surface"]).toBe("#F5F4F0");
    expect(light["--eh-sidebar-bg"]).toBe("#EAE8E2");
    // Quiet themes lift cards, the composer and overlays on real elevation planes.
    expect(light["--eh-shadow-sm"]).not.toBe("none");
    expect(light["--eh-inner-highlight"]).not.toBe("transparent");
    expect(light["--eh-focus-ring"]).toBe(QUIET_PALETTES.light.focal);
    expect(light["--eh-cta"]).toBe("#4F46E5");
    expect(light["--eh-agent-hue-6"]).toBe("hsl(200 65% 48%)");

    const warm = tokensToCssVars(monochromeDark, "dark", { preset: "monochrome" });
    expect(warm["--eh-bg"]).toBe("#0B0C0F");
    expect(warm["--eh-sidebar-bg"]).toBe("#12141A");
    expect(warm["--eh-surface"]).toBe(warm["--eh-desktop-content"]);
    expect(warm["--eh-brand"]).toBe("#ECEEF2");
    expect(warm["--eh-surface-l4"]).toBe("#292F3E");
    // The earlier ink names follow the quiet tiers, and high contrast lifts tertiary to secondary.
    expect(warm["--eh-text"]).toBe(QUIET_PALETTES["warm-dark"].textPrimary);
    expect(warm["--eh-text-muted"]).toBe(QUIET_PALETTES["warm-dark"].textSecondary);
    expect(warm["--eh-text-faint"]).toBe(QUIET_PALETTES["warm-dark"].textTertiary);
    expect(tokensToCssVars(monochromeDark, "dark", { preset: "monochrome", contrast: "high" })["--eh-text-faint"]).toBe(
      QUIET_PALETTES["warm-dark"].textSecondary,
    );

    expect(tokensToCssVars(pureBlackDark, "dark", { preset: "pure-black" })["--eh-bg"]).toBe("#000000");
    const glass = tokensToCssVars(liquidGlassDark, "dark", { preset: "liquid-glass" });
    expect(glass["--eh-popover-bg"]).toBe("rgba(22, 25, 31, 0.66)");
    expect(glass["--eh-toast-bg"]).toBe("#16181E");
    expect(quietThemeFor("liquid-glass", "light")).toBe("light");
    expect(quietThemeFor("linear", "dark")).toBeNull();

    const linear = tokensToCssVars(linearDark, "dark", { preset: "linear" });
    expect(linear["--eh-accent"]).toBe("#818CF8");
    expect(linear["--eh-brand"]).toBe("#818CF8");
    expect(linear["--eh-shadow-sm"]).not.toBe("none");
  });

  it("computes APCA Lc and OKLCH lightness as the published references do", () => {
    expect(apcaContrast("#888888", "#FFFFFF")).toBeCloseTo(63.06, 1);
    expect(apcaContrast("#FFFFFF", "#000000")).toBeCloseTo(-107.88, 1);
    expect(apcaContrast("#000000", "#FFFFFF")).toBeCloseTo(106.04, 1);
    expect(apcaContrast("#777777", "#777777")).toBe(0);
    expect(oklchLightness("#FFFFFF")).toBeCloseTo(1, 3);
    expect(oklchLightness("#000000")).toBeCloseTo(0, 3);
    expect(oklchLightness("#808080")).toBeCloseTo(0.5999, 3);
  });

  it("holds the dark quiet themes to the APCA ink bands and OKLCH tier gaps on every ground", () => {
    for (const id of ["warm-dark", "pure-black", "liquid-glass"] as const) {
      const p = QUIET_PALETTES[id];
      for (const windowGround of windowGroundsFor(id)) {
        const { text, selected } = quietGrounds(p, windowGround);
        for (const [name, ground] of [...Object.entries(text), ...Object.entries(selected)]) {
          const primary = lc(p.textPrimary, ground);
          expect(primary, `${id} primary on ${name}`).toBeGreaterThanOrEqual(90);
          expect(primary, `${id} primary halation on ${name}`).toBeLessThanOrEqual(102);
          expect(lc(p.textSecondary, ground), `${id} secondary on ${name}`).toBeGreaterThanOrEqual(48);
          expect(lc(p.textSecondary, ground), `${id} secondary on ${name}`).toBeLessThanOrEqual(66);
          expect(lc(p.textTertiary, ground), `${id} tertiary on ${name}`).toBeGreaterThanOrEqual(35);
          expect(lc(p.textTertiary, ground), `${id} tertiary on ${name}`).toBeLessThanOrEqual(48);
          expect(lc(p.textTertiary, ground), `${id} tertiary quieter than secondary on ${name}`).toBeLessThan(lc(p.textSecondary, ground));
        }
        // Each tier sits clearly darker than the one above it.
        expect(oklchLightness(p.textPrimary) - oklchLightness(p.textSecondary), `${id} primary to secondary`).toBeGreaterThanOrEqual(0.21);
        expect(oklchLightness(p.textSecondary) - oklchLightness(p.textTertiary), `${id} secondary to tertiary`).toBeGreaterThanOrEqual(
          0.07,
        );
        // Focus polarity: the reading canvas is the deepest ground, framed by a lighter sidebar, and the ladder climbs
        // from it in order.
        const steps = [text.panel, text.l1, text.l2, text.l3, selected.l4].map((g) => oklchLightness(hex(g)));
        expect(oklchLightness(hex(text.sidebar)) - steps[0]!, `${id} canvas below sidebar`).toBeGreaterThanOrEqual(0.025);
        for (let i = 1; i < steps.length; i += 1) {
          expect(steps[i]! - steps[i - 1]!, `${id} ladder step ${i}`).toBeGreaterThanOrEqual(0.02);
        }
        // Glass takes on its ambient glow, so under the brightest spot its canvas may sit a little higher.
        const stageCap = windowGround === GLASS_GLOW ? 0.24 : 0.215;
        expect(steps[0]!, `${id} canvas stays a deep stage`).toBeLessThanOrEqual(stageCap);
        expect(lc(p.brandFg, over(p.brand, text.panel)), `${id} brand action`).toBeGreaterThanOrEqual(90);
      }
    }
  });

  it("holds Light to its anti-glare bounds, APCA ink bands and OKLCH tier gaps on every ground", () => {
    const p = QUIET_PALETTES.light;
    const { text, selected } = quietGrounds(p, OPAQUE_WHITE);
    const canvasL = oklchLightness(hex(text.panel));
    // A calm paper canvas, never peak white, framed by a darker stone sidebar, with cards lifted just above it.
    expect(canvasL).toBeGreaterThanOrEqual(0.955);
    expect(canvasL).toBeLessThanOrEqual(0.976);
    expect(canvasL - oklchLightness(hex(text.sidebar))).toBeGreaterThanOrEqual(0.025);
    expect(oklchLightness(hex(text.chrome))).toBeLessThanOrEqual(oklchLightness(hex(text.sidebar)));
    const cardL = oklchLightness(hex(text.raised));
    expect(cardL).toBeGreaterThan(canvasL);
    expect(cardL).toBeLessThan(0.992);
    for (const [name, ground] of [...Object.entries(text), ...Object.entries(selected)]) {
      expect(lc(p.textPrimary, ground), `light primary on ${name}`).toBeGreaterThanOrEqual(85);
      expect(lc(p.textPrimary, ground), `light primary on ${name}`).toBeLessThanOrEqual(102);
      expect(lc(p.textSecondary, ground), `light secondary on ${name}`).toBeGreaterThanOrEqual(55);
      expect(lc(p.textSecondary, ground), `light secondary on ${name}`).toBeLessThanOrEqual(74);
      expect(lc(p.textTertiary, ground), `light tertiary on ${name}`).toBeGreaterThanOrEqual(38);
      expect(lc(p.textTertiary, ground), `light tertiary on ${name}`).toBeLessThanOrEqual(54);
    }
    expect(oklchLightness(p.textSecondary) - oklchLightness(p.textPrimary)).toBeGreaterThanOrEqual(0.22);
    expect(oklchLightness(p.textTertiary) - oklchLightness(p.textSecondary)).toBeGreaterThanOrEqual(0.07);
    expect(lc(p.ctaFg, over(p.cta, text.panel))).toBeGreaterThanOrEqual(75);
  });

  it("keeps the one focal accent legible at its four landmarks in every quiet theme", () => {
    for (const id of Object.keys(QUIET_PALETTES) as QuietThemeId[]) {
      const p = QUIET_PALETTES[id];
      const ctaFloor = id === "light" ? 75 : 60;
      for (const windowGround of windowGroundsFor(id)) {
        const { text } = quietGrounds(p, windowGround);
        // Primary action: the label on the fill and on its hover.
        expect(lc(p.ctaFg, over(p.cta, text.panel)), `${id} cta label`).toBeGreaterThanOrEqual(ctaFloor);
        expect(lc(p.ctaFg, over(p.ctaHover, text.panel)), `${id} cta hover label`).toBeGreaterThanOrEqual(ctaFloor);
        // Active nav row: primary ink stays fluent on the soft fill; the accent bar and icon read as spot marks.
        const activeRow = over(p.focalSoft, text.sidebar);
        // Light's soft indigo wash keeps the label fluent (75+); the dark rows stay at 90+.
        expect(lc(p.textPrimary, activeRow), `${id} active nav label`).toBeGreaterThanOrEqual(id === "light" ? 75 : 90);
        expect(lc(p.focal, activeRow), `${id} active nav icon`).toBeGreaterThanOrEqual(40);
        // Counts that wait on you: accent ink on the soft pill.
        expect(lc(p.focalText, over(p.focalSoft, text.sidebar)), `${id} count pill`).toBeGreaterThanOrEqual(60);
        // Focus ring and selected option edge stand off the canvas.
        expect(lc(p.focal, text.panel), `${id} focus ring`).toBeGreaterThanOrEqual(40);
      }
    }
  });

  it("never lets adjacent panes share a ground: rail, stage, card and inset well step apart in every quiet theme", () => {
    for (const id of Object.keys(QUIET_PALETTES) as QuietThemeId[]) {
      const p = QUIET_PALETTES[id];
      for (const windowGround of windowGroundsFor(id)) {
        const stage = over(p.desktopContent, windowGround);
        const rail = over(p.paneRail, windowGround);
        const card = over(p.desktopRaised, stage);
        const inset = over(p.insetBg, card);
        const L = (c: Rgba) => oklchLightness(hex(c));
        expect(Math.abs(L(rail) - L(stage)), `${id} pane rail vs stage`).toBeGreaterThanOrEqual(0.025);
        expect(Math.abs(L(card) - L(stage)), `${id} card vs stage`).toBeGreaterThanOrEqual(0.02);
        expect(L(card) - L(inset), `${id} inset well below its card`).toBeGreaterThanOrEqual(0.02);
        // Every ink stays in band on the rail and in the well.
        for (const [name, ground] of [
          ["rail", rail],
          ["inset", inset],
        ] as const) {
          expect(lc(p.textPrimary, ground), `${id} primary on ${name}`).toBeGreaterThanOrEqual(85);
          expect(lc(p.textTertiary, ground), `${id} tertiary on ${name}`).toBeGreaterThanOrEqual(35);
        }
      }
    }
  });

  it("lifts raised fills, the selection and the active segment clearly off the grounds they sit on", () => {
    const L = (c: Rgba) => oklchLightness(hex(c));
    for (const id of Object.keys(QUIET_PALETTES) as QuietThemeId[]) {
      const p = QUIET_PALETTES[id];
      const vars = tokensToCssVars(id === "light" ? monochromeLight : monochromeDark, id === "light" ? "light" : "dark", {
        preset: id === "pure-black" ? "pure-black" : id === "liquid-glass" ? "liquid-glass" : "monochrome",
      });
      // The CSS names the pages paint with carry the palette's values.
      expect(vars["--eh-surface-raised"], `${id} surface-raised`).toBe(p.bgTertiary);
      expect(vars["--eh-pane-rail"], `${id} pane-rail`).toBe(p.paneRail);
      expect(vars["--eh-selected-bg"], `${id} selected-bg`).toBe(p.selectedBg);
      expect(vars["--eh-selected-border"], `${id} selected-border`).toBe(p.selectedBorder);
      expect(vars["--eh-selected-bar"], `${id} selected-bar`).toBe(p.focal);
      for (const windowGround of windowGroundsFor(id)) {
        const stage = over(p.desktopContent, windowGround);
        const rail = over(p.paneRail, windowGround);
        // A raised fill (a card, a chip, a picked pill) never melts into the pane rail.
        expect(Math.abs(L(over(p.bgTertiary, rail)) - L(rail)), `${id} surface-raised vs pane rail`).toBeGreaterThanOrEqual(0.03);
        // The selection reads on the rail and on the stage, by lightness and by its focal hue.
        for (const [name, ground] of [
          ["rail", rail],
          ["stage", stage],
        ] as const) {
          const picked = over(p.selectedBg, ground);
          expect(Math.abs(L(picked) - L(ground)), `${id} selected vs ${name}`).toBeGreaterThanOrEqual(0.025);
          const [pa, pb] = hueAb(picked);
          const [ga, gb] = hueAb(ground);
          // The wash turns the ground toward the focal indigo (b falls), a clear hue/chroma step off a neutral or warm ground.
          expect(Math.hypot(pa - ga, pb - gb), `${id} selected carries the focal hue on ${name}`).toBeGreaterThanOrEqual(0.015);
          expect(pb, `${id} selected leans indigo on ${name}`).toBeLessThan(gb);
          expect(lc(p.textPrimary, picked), `${id} title on the selection (${name})`).toBeGreaterThanOrEqual(id === "light" ? 75 : 90);
          expect(lc(p.textSecondary, picked), `${id} meta on the selection (${name})`).toBeGreaterThanOrEqual(48);
          // The selected edge and the 2.5px bar stand off the wash.
          expect(Math.abs(L(over(p.selectedBorder, ground)) - L(picked)), `${id} selected edge on ${name}`).toBeGreaterThanOrEqual(0.06);
          expect(lc(p.focal, picked), `${id} selected bar on ${name}`).toBeGreaterThanOrEqual(30);
        }
        // SegmentedControl: the active segment pops out of its recessed trough.
        const trough = over(p.insetBg, stage);
        expect(Math.abs(L(over(p.controlActive, trough)) - L(trough)), `${id} active segment vs trough`).toBeGreaterThanOrEqual(0.04);
      }
    }
  });

  it("keeps Light's quote chip in your bubble on warm card paper, never peak white", () => {
    const vars = tokensToCssVars(monochromeLight, "light", { preset: "monochrome" });
    const quote = vars["--eh-quote-bubble-bg"] ?? "";
    expect(quote).toBe(QUIET_PALETTES.light.desktopRaised);
    expect(oklchLightness(quote)).toBeLessThan(0.992);
    // An earlier preset keeps its own quote chip.
    expect(tokensToCssVars(linearLight, "light", { preset: "linear" })["--eh-quote-bubble-bg"]).toBe(linearLight.surface);
  });

  it("keeps every quiet status pill readable and the hairlines and user bubble visible", () => {
    for (const id of Object.keys(QUIET_PALETTES) as QuietThemeId[]) {
      const p = QUIET_PALETTES[id];
      for (const windowGround of windowGroundsFor(id)) {
        const { text } = quietGrounds(p, windowGround);
        for (const [ink, fill] of [
          [p.statusSuccessText, p.statusSuccessBg],
          [p.statusWarningText, p.statusWarningBg],
          [p.statusErrorText, p.statusErrorBg],
          [p.statusInfoText, p.statusInfoBg],
        ] as const) {
          expect(lc(ink, over(fill, text.panel)), `${id} pill ${ink} on ${fill}`).toBeGreaterThanOrEqual(60);
        }
        expect(ratio(text.l3, text.panel), `${id} user bubble vs panel`).toBeGreaterThanOrEqual(1.1);
        // Light's paper hairlines are deliberately soft; the dark themes keep crisper edges.
        const [hairline, heavy] = id === "light" ? [1.15, 1.28] : [1.25, 1.5];
        expect(ratio(over(p.borderDefault, text.panel), text.panel), `${id} hairline on panel`).toBeGreaterThanOrEqual(hairline);
        expect(ratio(over(p.borderHeavy, text.panel), text.panel), `${id} heavy edge on panel`).toBeGreaterThanOrEqual(heavy);
      }
    }
  });

  it("contains zero hardcoded hex color literals in UI primitives, gallery, shell, settings, chat, or app views", () => {
    const root = path.resolve(import.meta.dirname, "../..");
    const dirs = [
      path.join(root, "design-system/primitives"),
      path.join(root, "features/gallery"),
      path.join(root, "features/shell"),
      path.join(root, "features/settings"),
      path.join(root, "features/chat"),
      path.join(root, "app"),
    ];
    const hexRegex = /#[0-9a-fA-F]{3,8}\b/g;

    for (const dir of dirs) {
      for (const file of fs.readdirSync(dir)) {
        if (!file.endsWith(".tsx") || file.endsWith(".test.tsx")) continue;
        const content = fs.readFileSync(path.join(dir, file), "utf8");
        const matches = content.match(hexRegex);
        expect(matches, `Unexpected hardcoded hex literal in ${file}: ${String(matches)}`).toBeNull();
      }
    }
  });
});
