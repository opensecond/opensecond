import type { ViewStyle } from "react-native";
import type { Theme } from "@/theme/ThemeProvider";
import type { RadiusScale } from "@/theme/tokens";

/** Derived chat bubble outer radius and corner-tail radius from the active corner style. */
export function bubbleRadii(radius: Pick<RadiusScale, "sm" | "lg">): { outer: number; tail: number } {
  return {
    outer: radius.lg + 3,
    tail: Math.max(2, Math.round(radius.sm * 0.75)),
  };
}

/** Container and surface styles for assistant responses under `open` editorial canvas vs `bubbles` framing. */
export function assistantSurfaceStyle(
  theme: Pick<Theme, "colors" | "spacing" | "radius" | "chatStyle" | "borderWidth">,
  rich: boolean,
): { container: ViewStyle; surface: ViewStyle } {
  if (theme.chatStyle === "open") {
    return {
      container: { alignSelf: "stretch", alignItems: "stretch", maxWidth: "100%", width: "100%" },
      surface: {
        backgroundColor: "transparent",
        borderColor: "transparent",
        borderWidth: 0,
        borderRadius: 0,
        paddingHorizontal: theme.spacing.xs,
        paddingVertical: theme.spacing.xs,
      },
    };
  }
  const { outer, tail } = bubbleRadii(theme.radius);
  return {
    container: rich
      ? { alignSelf: "flex-start", alignItems: "stretch", width: "88%", maxWidth: "88%" }
      : { alignSelf: "flex-start", alignItems: "flex-start", maxWidth: "88%" },
    surface: {
      alignSelf: rich ? "stretch" : "flex-start",
      backgroundColor: theme.colors.bubbleTheirs,
      borderColor: theme.colors.bubbleTheirsEdge,
      borderWidth: theme.borderWidth,
      borderRadius: outer,
      borderBottomLeftRadius: tail,
      paddingHorizontal: theme.spacing.md + 2,
      paddingVertical: theme.spacing.sm + 1,
    },
  };
}

/** The frames' tail corner: the one corner of a bubble that points at who said it (8, against the 22 of the rest). */
export const WARM_TAIL = 8;

/** Your bubble in the warm look: warm sand, r22 with its tail at the bottom right, 12/17 of air around the words. */
export function warmUserBubble(userBubble: string): ViewStyle {
  return {
    backgroundColor: userBubble,
    borderRadius: 22,
    borderBottomRightRadius: WARM_TAIL,
    paddingHorizontal: 17,
    paddingVertical: 12,
  };
}

/**
 * The assistant's reply in the warm look, always framed: a card with a 1px hairline, r22 with its tail at the bottom
 * left, as wide as its words up to 88% of the column (the full 88% when it holds a list, a quote or code).
 */
export function warmAssistantSurface(ink: { card: string; line: string }, rich: boolean): { container: ViewStyle; surface: ViewStyle } {
  return {
    container: rich
      ? { alignSelf: "flex-start", alignItems: "stretch", width: "88%", maxWidth: "88%" }
      : { alignSelf: "flex-start", alignItems: "flex-start", maxWidth: "88%" },
    surface: {
      alignSelf: rich ? "stretch" : "flex-start",
      backgroundColor: ink.card,
      borderColor: ink.line,
      borderWidth: 1,
      borderRadius: 22,
      borderBottomLeftRadius: WARM_TAIL,
      paddingHorizontal: 17,
      paddingVertical: 12,
    },
  };
}
