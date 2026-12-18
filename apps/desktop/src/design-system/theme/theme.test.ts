import fs from "node:fs";
import path from "node:path";
import { describe, expect, it } from "vitest";
import { builtInTheme } from "./builtIn.ts";
import { contrastRatio } from "./colorMath.ts";
import { tokensToCssVars } from "./cssTokens.ts";
import { PALETTES } from "./palette.ts";

/** The design canvas tokens (Doop canvas 9LMVLypjIq), dark default and light theme. */
const CANVAS = {
  dark: {
    paper: "#121212",
    card: "#171717",
    card2: "#212121",
    raised: "#262626",
    sidebar: "#0D0D0D",
    ink: "#ECECEC",
    muted: "#B4B4B4",
    faint: "#8F8F8F",
    ctaFg: "#0D0D0D",
  },
  light: {
    paper: "#FFFFFF",
    card: "#FFFFFF",
    card2: "#F3F3F3",
    raised: "#FFFFFF",
    sidebar: "#F9F9F9",
    ink: "#0D0D0D",
    muted: "#5D5D5D",
    faint: "#8F8F8F",
    ctaFg: "#FFFFFF",
  },
} as const;

/** True when a #RRGGBB colour has no hue: all three channels equal. */
function isGrey(hex: string): boolean {
  return hex.slice(1, 3) === hex.slice(3, 5) && hex.slice(3, 5) === hex.slice(5, 7);
}

describe("Theme tokens", () => {
  it("defaults to following the system appearance with the canvas layout", () => {
    expect(builtInTheme.choice).toMatchObject({ appearance: "system", density: "comfortable", radius: "balanced", contrast: "standard" });
  });

  for (const scheme of ["dark", "light"] as const) {
    it(`emits the canvas ${scheme} palette exactly`, () => {
      const c = CANVAS[scheme];
      const vars = tokensToCssVars(scheme);
      expect(vars["--eh-bg"]).toBe(c.paper);
      expect(vars["--eh-card-bg"]).toBe(c.card);
      expect(vars["--eh-surface-raised"]).toBe(c.card2);
      expect(vars["--eh-surface-popover"]).toBe(c.raised);
      expect(vars["--eh-sidebar-bg"]).toBe(c.sidebar);
      expect(vars["--eh-text"]).toBe(c.ink);
      expect(vars["--eh-text-muted"]).toBe(c.muted);
      expect(vars["--eh-text-faint"]).toBe(c.faint);
      expect(vars["--eh-cta"]).toBe(c.ink);
      expect(vars["--eh-cta-fg"]).toBe(c.ctaFg);
      expect(vars["--eh-radius-sm"]).toBe("8px");
      expect(vars["--eh-radius-md"]).toBe("12px");
      expect(vars["--eh-radius-card"]).toBe("18px");
    });

    it(`keeps every ${scheme} ground, ink and action free of hue`, () => {
      const p = PALETTES[scheme];
      for (const hex of [
        p.bgPrimary,
        p.desktopSidebar,
        p.desktopRaised,
        p.bgTertiary,
        p.popoverBg,
        p.textPrimary,
        p.textSecondary,
        p.textTertiary,
        p.cta,
        p.ctaFg,
      ]) {
        expect(isGrey(hex), hex).toBe(true);
      }
      const vars = tokensToCssVars(scheme);
      expect(vars["--eh-focus-ring"]).toBe(p.textPrimary);
      expect(vars["--eh-selected-bg"]).toBe(p.selectedBg);
    });

    it(`reads ink and muted text at WCAG AA on every ${scheme} ground, and faint at 3:1 where it sits`, () => {
      const p = PALETTES[scheme];
      for (const ground of [p.bgPrimary, p.desktopSidebar, p.desktopRaised, p.bgTertiary, p.popoverBg]) {
        expect(contrastRatio(p.textPrimary, ground)).toBeGreaterThanOrEqual(4.5);
        expect(contrastRatio(p.textSecondary, ground)).toBeGreaterThanOrEqual(4.5);
      }
      // Faint text (canvas #8F8F8F) holds 3:1 on the paper, sidebar and cards; on Light's #F3F3F3 well it is 2.9:1,
      // so faint text does not go on that well.
      for (const ground of [p.bgPrimary, p.desktopSidebar, p.desktopRaised, p.popoverBg]) {
        expect(contrastRatio(p.textTertiary, ground)).toBeGreaterThanOrEqual(3);
      }
      expect(contrastRatio(p.ctaFg, p.cta)).toBeGreaterThanOrEqual(4.5);
    });
  }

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
