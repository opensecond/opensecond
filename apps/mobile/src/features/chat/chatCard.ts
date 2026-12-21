import type { ViewStyle } from "react-native";
import type { Theme } from "@/theme/ThemeProvider";

/** The warm frames' card ground, hairlines and lift, as the chat's cards, bubbles and sheets share them. */
export interface ChatInk {
  /** A card: white in the Morning, dark charcoal in the Evening. */
  card: string;
  /** The tone a step up from a card: a Stop button's fill, a check's disc, the sheet's chips. */
  card2: string;
  /** A card's 1px edge and a row's separator, and the stronger edge of an outline button. */
  line: string;
  line2: string;
}

/** The chat's card inks in the light on screen. */
export function chatInk(theme: Pick<Theme, "scheme" | "colors">): ChatInk {
  const dark = theme.scheme === "dark";
  return {
    card: dark ? theme.colors.surfaceL2 : theme.colors.surface,
    card2: theme.colors.surfaceL3,
    line: dark ? "rgba(255, 255, 255, 0.10)" : "rgba(40, 28, 12, 0.10)",
    line2: dark ? "rgba(255, 255, 255, 0.16)" : "rgba(40, 28, 12, 0.16)",
  };
}

/** A card in the frames: the card ground, a 1px hairline, corners of `radius` (22–24). */
export function chatCardSurface(theme: Pick<Theme, "scheme" | "colors">, radius = 24): ViewStyle {
  const ink = chatInk(theme);
  return { backgroundColor: ink.card, borderColor: ink.line, borderWidth: 1, borderRadius: radius };
}

/** The soft lift under a card that floats a little (a choice card, the agents' discussion). */
export function chatLift(theme: Pick<Theme, "scheme" | "warm">): ViewStyle {
  return {
    shadowColor: theme.warm.glassShadow,
    shadowOpacity: theme.scheme === "dark" ? 0.6 : 0.16,
    shadowRadius: 18,
    shadowOffset: { width: 0, height: 10 },
    elevation: 3,
  };
}
