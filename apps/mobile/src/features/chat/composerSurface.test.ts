import { describe, expect, it } from "vitest";
import { builtInTheme } from "@/theme/builtIn";
import { contrast, paletteFrom } from "@/theme/colors";
import { radius, spacing } from "@/theme/tokens";
import { WARM_PRESET, warmChrome } from "@/theme/warm";
import {
  composerFieldRadius,
  computeChatBottomInset,
  errorBannerSurfaceStyle,
  isOpaqueHexColor,
  quoteCardSurfaceStyle,
  replyBarSurfaceStyle,
  SCROLL_TO_BOTTOM_GAP,
  sendButtonTone,
  uploadStripSurfaceStyle,
} from "./composerSurface";

describe("composer dock opaque surfaces", () => {
  it("gives the reply bar an opaque, bordered elevated surface with readable contrast in every preset and appearance", () => {
    for (const preset of builtInTheme.presets) {
      for (const scheme of ["light", "dark"] as const) {
        const colors = paletteFrom(preset[scheme], scheme);
        const surface = replyBarSurfaceStyle(colors, radius, spacing);
        const label = `${preset.id} ${scheme}`;

        expect(isOpaqueHexColor(surface.backgroundColor), label).toBe(true);
        expect(surface.backgroundColor, label).not.toBe("transparent");
        expect(surface.backgroundColor, label).toBe(colors.surfaceRaised);
        expect(surface.borderColor, label).toBe(colors.border);
        expect(surface.borderWidth, label).toBeGreaterThan(0);
        expect(surface.borderRadius, label).toBe(composerFieldRadius(radius));
        expect(surface.paddingHorizontal, label).toBeGreaterThanOrEqual(spacing.md);
        expect(surface.paddingVertical, label).toBeGreaterThanOrEqual(spacing.sm);

        // Both the author header (`colors.text`) and excerpt (`colors.textSecondary`) meet WCAG AA on the reply card.
        expect(contrast(colors.text, surface.backgroundColor), label).toBeGreaterThanOrEqual(4.5);
        expect(contrast(colors.textSecondary, surface.backgroundColor), label).toBeGreaterThanOrEqual(4.5);
      }
    }
  });

  it("gives sibling upload strip and error banner surfaces solid opaque fills", () => {
    for (const preset of builtInTheme.presets) {
      for (const scheme of ["light", "dark"] as const) {
        const colors = paletteFrom(preset[scheme], scheme);
        const label = `${preset.id} ${scheme}`;

        const uploads = uploadStripSurfaceStyle(colors, radius, spacing);
        expect(isOpaqueHexColor(uploads.backgroundColor), label).toBe(true);
        expect(uploads.borderColor, label).toBe(colors.border);
        expect(uploads.borderWidth, label).toBeGreaterThan(0);

        const error = errorBannerSurfaceStyle(colors, radius, spacing);
        expect(isOpaqueHexColor(error.backgroundColor), label).toBe(true);
        expect(error.borderColor, label).toBe(colors.danger);
        expect(error.borderWidth, label).toBeGreaterThan(0);
        expect(contrast(colors.danger, error.backgroundColor), label).toBeGreaterThanOrEqual(4.5);
      }
    }
  });

  it("gives compact quote cards opaque bordered surfaces and AA contrast across all variants", () => {
    for (const preset of builtInTheme.presets) {
      for (const scheme of ["light", "dark"] as const) {
        const colors = paletteFrom(preset[scheme], scheme);
        for (const variant of ["composer", "user-bubble", "assistant"] as const) {
          const card = quoteCardSurfaceStyle(colors, radius, variant);
          const label = `${preset.id} ${scheme} ${variant}`;
          expect(isOpaqueHexColor(card.backgroundColor), label).toBe(true);
          expect(isOpaqueHexColor(card.pillBackgroundColor), label).toBe(true);
          expect(card.borderWidth, label).toBe(1);
          expect(contrast(card.textColor, card.backgroundColor), label).toBeGreaterThanOrEqual(4.5);
          expect(contrast(card.textColor, card.pillBackgroundColor), label).toBeGreaterThanOrEqual(4.5);
        }
      }
    }
  });
});

describe("computeChatBottomInset", () => {
  it("increases bottom inset and scroll-to-bottom offset cleanly when the reply bar adds dock height", () => {
    const base = computeChatBottomInset({ barsBottom: 34, dockHeight: 56 });
    expect(base).toEqual({
      bottomInset: 90,
      scrollButtonBottom: 90 + SCROLL_TO_BOTTOM_GAP,
    });

    const withReplyBar = computeChatBottomInset({ barsBottom: 34, dockHeight: 112.4 });
    expect(withReplyBar.bottomInset).toBe(147);
    expect(withReplyBar.scrollButtonBottom).toBe(147 + SCROLL_TO_BOTTOM_GAP);
    expect(withReplyBar.scrollButtonBottom).toBeGreaterThan(withReplyBar.bottomInset);
  });

  it("clamps negative inputs to zero", () => {
    expect(computeChatBottomInset({ barsBottom: -10, dockHeight: -5 })).toEqual({
      bottomInset: 0,
      scrollButtonBottom: SCROLL_TO_BOTTOM_GAP,
    });
  });
});

describe("the composer's round button", () => {
  const lights = (["light", "dark"] as const).map((scheme) => ({
    scheme,
    colors: paletteFrom(builtInTheme.tokens[scheme], scheme, "standard", WARM_PRESET),
    warm: warmChrome(scheme),
  }));

  it("draws a glyph that reads in Morning and Evening, whatever it is doing", () => {
    for (const { scheme, colors, warm } of lights) {
      for (const state of ["send", "busy", "rest"] as const) {
        const tone = sendButtonTone(state, colors, warm);
        expect(contrast(tone.glyph, tone.fill), `${state} ${scheme}`).toBeGreaterThanOrEqual(4.5);
      }
    }
  });

  it("looks at rest with nothing to send: neither the sun nor the solid ink of Stop", () => {
    for (const { scheme, colors, warm } of lights) {
      const rest = sendButtonTone("rest", colors, warm);
      expect([warm.sun, colors.primary], scheme).not.toContain(rest.fill);
      expect(rest.edge, scheme).not.toBe(rest.fill);
      expect(contrast(rest.fill, colors.primary), scheme).toBeGreaterThanOrEqual(7);
    }
  });
});
