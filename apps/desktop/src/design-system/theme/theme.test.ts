import fs from "node:fs";
import path from "node:path";
import { DARK_COLORS, LIGHT_COLORS } from "@opensecond/design-tokens/colors";
import { describe, expect, it } from "vitest";
import { APPEARANCE_LABELS, APPEARANCE_STORAGE_KEY, builtInTheme, readSavedAppearance, saveAppearance } from "./builtIn.ts";
import { contrastRatio } from "./colorMath.ts";
import { tokensToCssVars } from "./cssTokens.ts";
import { PALETTES } from "./palette.ts";

/** Morning and Evening, the website's warm canvas: Evening is the dark default, Morning the light. */
const CANVAS = {
  dark: {
    paper: "#121110",
    card: "#1A1917",
    sidebar: "#181715",
    ink: "#F5F2EC",
    muted: "#B2ABA1",
    ctaFg: "#121110",
    border: "rgba(255, 248, 238, 0.1)",
  },
  light: {
    paper: "#FFFFFF",
    card: "#FFFFFF",
    sidebar: "#FBF8F2",
    ink: "#1B1712",
    muted: "#5F564B",
    ctaFg: "#FFFFFF",
    border: "rgba(40, 28, 12, 0.11)",
  },
} as const;

/** True when a #RRGGBB colour leans warm: red at or above green, green at or above blue, and not pure grey. */
function isWarm(hex: string): boolean {
  const [r, g, b] = [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16)) as [number, number, number];
  return r >= g && g >= b && r > b;
}

describe("Theme tokens", () => {
  it("defaults to following the sun (the system appearance) with the canvas layout", () => {
    expect(builtInTheme.choice).toMatchObject({ appearance: "system", density: "comfortable", radius: "balanced", contrast: "standard" });
    expect(APPEARANCE_LABELS).toEqual({ light: "Morning", dark: "Evening", system: "Follow the sun" });
  });

  for (const scheme of ["dark", "light"] as const) {
    it(`emits the warm ${scheme === "dark" ? "Evening" : "Morning"} palette exactly`, () => {
      const c = CANVAS[scheme];
      const vars = tokensToCssVars(scheme);
      expect(vars["--eh-bg"]).toBe(c.paper);
      expect(vars["--eh-card-bg"]).toBe(c.card);
      expect(vars["--eh-sidebar-bg"]).toBe(c.sidebar);
      expect(vars["--eh-text"]).toBe(c.ink);
      expect(vars["--eh-text-muted"]).toBe(c.muted);
      expect(vars["--eh-border-subtle"]).toBe(c.border);
      expect(vars["--eh-cta"]).toBe(c.ink);
      expect(vars["--eh-cta-fg"]).toBe(c.ctaFg);
      expect(vars["--eh-radius-sm"]).toBe("8px");
      expect(vars["--eh-radius-md"]).toBe("12px");
      expect(vars["--eh-radius-card"]).toBe("18px");
    });

    it(`keeps the sun for "yes" and waiting in ${scheme}, and the primary action in ink`, () => {
      const p = PALETTES[scheme];
      const vars = tokensToCssVars(scheme);
      expect(vars["--eh-sun"]).toBe("#FFB84D");
      expect(vars["--eh-sun-ink"]).toBe(p.sunInk);
      expect(vars["--eh-sun-soft"]).toBe(p.sunSoft);
      expect(contrastRatio(p.sunInk, p.sun)).toBeGreaterThanOrEqual(4.5);
      for (const ground of [p.bgPrimary, p.desktopSidebar, p.desktopRaised]) {
        expect(contrastRatio(p.sunText, ground)).toBeGreaterThanOrEqual(4.5);
      }
      // Selection, focus and the primary action stay ink: the sun never becomes chrome.
      expect(vars["--eh-cta"]).toBe(p.textPrimary);
      expect(vars["--eh-focus-ring"]).toBe(p.textPrimary);
      expect(vars["--eh-selected-bg"]).toBe(p.selectedBg);
    });

    it(`keeps every ${scheme} tinted ground and ink warm, never a cold grey`, () => {
      const p = PALETTES[scheme];
      const tinted = [p.desktopSidebar, p.bgTertiary, p.textPrimary, p.textSecondary, p.textTertiary, p.surfaceL3, p.surfaceL4];
      if (scheme === "dark") tinted.push(p.bgPrimary, p.desktopRaised, p.popoverBg);
      for (const hex of tinted) expect(isWarm(hex), hex).toBe(true);
    });

    it(`reads ink and muted text at WCAG AA on every ${scheme} reading ground, and faint at 3:1`, () => {
      const p = PALETTES[scheme];
      for (const ground of [p.bgPrimary, p.desktopSidebar, p.desktopRaised, p.popoverBg]) {
        expect(contrastRatio(p.textPrimary, ground)).toBeGreaterThanOrEqual(4.5);
        expect(contrastRatio(p.textSecondary, ground)).toBeGreaterThanOrEqual(4.5);
        expect(contrastRatio(p.textTertiary, ground)).toBeGreaterThanOrEqual(3);
      }
      // The raised well (selected and hovered rows) carries ink; muted text there still clears 4:1.
      expect(contrastRatio(p.textPrimary, p.bgTertiary)).toBeGreaterThanOrEqual(4.5);
      expect(contrastRatio(p.textSecondary, p.bgTertiary)).toBeGreaterThanOrEqual(4);
      expect(contrastRatio(p.ctaFg, p.cta)).toBeGreaterThanOrEqual(4.5);
    });
  }

  it("aligns shared semantic palette tokens with @opensecond/design-tokens/colors", () => {
    const sharedCases = [
      ["light", LIGHT_COLORS],
      ["dark", DARK_COLORS],
    ] as const;
    for (const [scheme, tokens] of sharedCases) {
      expect(PALETTES[scheme]).toMatchObject({
        bgPrimary: tokens.bgPrimary,
        bgSecondary: tokens.bgSecondary,
        bgTertiary: tokens.bgTertiary,
        bgScrim: tokens.bgScrim,
        surfaceL1: tokens.surfaceL1,
        surfaceL2: tokens.surfaceL2,
        surfaceL3: tokens.surfaceL3,
        surfaceL4: tokens.surfaceL4,
        borderLight: tokens.borderLight,
        borderDefault: tokens.borderDefault,
        borderHeavy: tokens.borderHeavy,
        textPrimary: tokens.textPrimary,
        textSecondary: tokens.textSecondary,
        textTertiary: tokens.textTertiary,
        cta: tokens.cta,
        ctaHover: tokens.ctaHover,
        ctaFg: tokens.ctaFg,
        selectedBg: tokens.selectedBg,
        insetBg: tokens.insetBg,
        desktopSidebar: tokens.bgSecondary,
        desktopContent: tokens.bgPrimary,
        desktopRaised: tokens.surfaceL1,
        desktopRaisedHigh: tokens.surfaceL2,
        sun: tokens.sun,
        sunHover: tokens.sunHover,
        sunInk: tokens.sunInk,
        sunSoft: tokens.sunSoft,
        sunText: tokens.sunText,
        statusSuccess: tokens.statusSuccess,
        statusSuccessText: tokens.statusSuccess,
      });
    }
  });

  it("keeps the appearance someone picks on this device and ignores anything else stored there", () => {
    localStorage.removeItem(APPEARANCE_STORAGE_KEY);
    expect(readSavedAppearance()).toBeNull();
    saveAppearance("dark");
    expect(readSavedAppearance()).toBe("dark");
    localStorage.setItem(APPEARANCE_STORAGE_KEY, "sepia");
    expect(readSavedAppearance()).toBeNull();
    localStorage.removeItem(APPEARANCE_STORAGE_KEY);
  });

  it("lifts faint text and lines in high contrast", () => {
    const vars = tokensToCssVars("dark", { contrast: "high" });
    expect(vars["--eh-text-faint"]).toBe(PALETTES.dark.textSecondary);
    expect(vars["--eh-border"]).toBe(PALETTES.dark.borderHeavy);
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
