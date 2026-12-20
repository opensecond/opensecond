import { describe, expect, it } from "vitest";
import { builtInTheme } from "@/theme/builtIn";
import { contrast, paletteFrom } from "@/theme/colors";
import { dividerWidthFor, radiusFor, spacingFor } from "@/theme/tokens";
import { WARM_TAIL, assistantSurfaceStyle, bubbleRadii, warmAssistantSurface, warmUserBubble } from "./chatSurface";

describe("chat surface layout", () => {
  it("renders assistant replies as an open editorial canvas when chatStyle is open", () => {
    const colors = paletteFrom(builtInTheme.tokens.light, "light");
    const spacing = spacingFor("comfortable");
    const radius = radiusFor("balanced");

    const open = assistantSurfaceStyle({ colors, spacing, radius, chatStyle: "open", borderWidth: dividerWidthFor("standard") }, false);
    expect(open.container.width).toBe("100%");
    expect(open.container.maxWidth).toBe("100%");
    expect(open.surface.backgroundColor).toBe("transparent");
    expect(open.surface.borderColor).toBe("transparent");
    expect(open.surface.borderWidth).toBe(0);
    expect(open.surface.borderRadius).toBe(0);
    expect(open.surface.paddingHorizontal).toBe(spacing.xs);
  });

  it("frames assistant replies as subtle bubbles when chatStyle is bubbles and scales with radius & density", () => {
    for (const scheme of ["light", "dark"] as const) {
      const colors = paletteFrom(builtInTheme.tokens[scheme], scheme);
      const compact = spacingFor("compact");
      const spacious = spacingFor("spacious");
      const sharp = radiusFor("sharp");
      const rounded = radiusFor("rounded");

      const compactSharp = assistantSurfaceStyle(
        { colors, spacing: compact, radius: sharp, chatStyle: "bubbles", borderWidth: 0.5 },
        false,
      );
      const spaciousRounded = assistantSurfaceStyle(
        { colors, spacing: spacious, radius: rounded, chatStyle: "bubbles", borderWidth: 1 },
        true,
      );

      expect(compactSharp.surface.backgroundColor).toBe(colors.bubbleTheirs);
      expect(compactSharp.surface.borderColor).toBe(colors.bubbleTheirsEdge);
      expect(compactSharp.surface.borderWidth).toBe(0.5);
      expect(compactSharp.surface.borderRadius).toBe(bubbleRadii(sharp).outer);
      expect(compactSharp.surface.borderBottomLeftRadius).toBe(bubbleRadii(sharp).tail);

      expect(spaciousRounded.container.width).toBe("88%");
      expect(spaciousRounded.surface.borderWidth).toBe(1);
      expect(spaciousRounded.surface.borderRadius).toBeGreaterThan(compactSharp.surface.borderRadius as number);
      expect(spaciousRounded.surface.paddingHorizontal).toBeGreaterThan(compactSharp.surface.paddingHorizontal as number);
      expect(contrast(colors.text, colors.bubbleTheirs)).toBeGreaterThanOrEqual(4.5);
    }
  });
});

describe("the warm look's bubbles", () => {
  it("draws yours in warm sand with its tail at the bottom right, and the assistant's as a hairline card tailed left", () => {
    const mine = warmUserBubble("#EFE7D9");
    expect(mine).toMatchObject({ backgroundColor: "#EFE7D9", borderRadius: 22, borderBottomRightRadius: WARM_TAIL });
    expect(WARM_TAIL).toBe(8);
    const theirs = warmAssistantSurface({ card: "#FFFFFF", line: "rgba(40, 28, 12, 0.10)" }, false);
    expect(theirs.surface).toMatchObject({
      backgroundColor: "#FFFFFF",
      borderColor: "rgba(40, 28, 12, 0.10)",
      borderWidth: 1,
      borderRadius: 22,
      borderBottomLeftRadius: WARM_TAIL,
    });
    expect(warmAssistantSurface({ card: "#1C1A18", line: "x" }, true).container.width).toBe("88%");
  });
});
