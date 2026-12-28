import { SPACING } from "@opensecond/design-tokens/spacing";
import type { TextStyle } from "react-native";
import type { ThemeContrastMode, ThemeDensity, ThemeFont, ThemeRadius } from "@/api";

export interface SpacingScale {
  readonly xs: number;
  readonly sm: number;
  readonly md: number;
  readonly lg: number;
  readonly xl: number;
  readonly xxl: number;
}

export interface RadiusScale {
  readonly sm: number;
  /** Fields and menu rows (12 in the house shape). */
  readonly md: number;
  /** Cards, sheets, dialogs, toasts (16). */
  readonly lg: number;
  /** Buttons, chips, segmented controls. */
  readonly pill: number;
  /** Your chat bubble (22). */
  readonly bubble: number;
  /** The composer and the question card (28). */
  readonly composer: number;
}

export const spacingByDensity: Readonly<Record<ThemeDensity, SpacingScale>> = {
  compact: { xs: 3, sm: 6, md: 9, lg: 12, xl: 18, xxl: 24 },
  comfortable: { xs: SPACING.xs, sm: SPACING.sm, md: SPACING.md, lg: SPACING.lg, xl: SPACING.xl, xxl: SPACING.xxl },
  spacious: { xs: 6, sm: 10, md: 16, lg: 20, xl: 30, xxl: 40 },
};

export const spacing: SpacingScale = spacingByDensity.comfortable;

export function spacingFor(density: ThemeDensity = "comfortable"): SpacingScale {
  return spacingByDensity[density];
}

export const radiusByStyle: Readonly<Record<ThemeRadius, RadiusScale>> = {
  sharp: { sm: 4, md: 6, lg: 8, pill: 6, bubble: 10, composer: 12 },
  balanced: { sm: 8, md: 12, lg: 16, pill: 999, bubble: 22, composer: 28 },
  rounded: { sm: 12, md: 18, lg: 24, pill: 999, bubble: 24, composer: 32 },
};

export const radius: RadiusScale = radiusByStyle.balanced;

export function radiusFor(style: ThemeRadius = "balanced"): RadiusScale {
  return radiusByStyle[style];
}

/** The type scale, in the system font, as iOS sizes it (body 17). 700 for screen titles and strong emphasis, as on the desktop. */
export const type = {
  largeTitle: { fontSize: 30, lineHeight: 36, fontWeight: "700" },
  title: { fontSize: 22, lineHeight: 28, fontWeight: "700" },
  headline: { fontSize: 17, lineHeight: 22, fontWeight: "600" },
  body: { fontSize: 17, lineHeight: 22, fontWeight: "400" },
  callout: { fontSize: 15, lineHeight: 20, fontWeight: "400" },
  /** The chat voice: the assistant's prose and your bubble, 14.5/22 on every platform (headings in it: 19 / 16 / 14.5). */
  chat: { fontSize: 14.5, lineHeight: 22, fontWeight: "400" },
  footnote: { fontSize: 13, lineHeight: 18, fontWeight: "400" },
  caption: { fontSize: 12, lineHeight: 16, fontWeight: "400" },
} as const satisfies Record<string, TextStyle>;

export type TypeVariant = keyof typeof type;

export interface TypeToken {
  readonly fontSize: number;
  readonly lineHeight: number;
  readonly fontWeight: TextStyle["fontWeight"];
  readonly fontFamily?: string;
}

export type TypeScale = { readonly [K in TypeVariant]: TypeToken };

/** Native font family name for a theme font choice on iOS and Android (`undefined` uses the platform system sans). */
export function fontFamilyFor(font: ThemeFont, os: string): string | undefined {
  switch (font) {
    case "sans":
      return undefined;
    case "geometric":
      return os === "ios" ? "Avenir Next" : "sans-serif-condensed";
    case "editorial":
      return os === "ios" ? "Georgia" : "serif";
    case "mono":
      return os === "ios" ? "Menlo" : "monospace";
  }
}

/** The scale for a platform and font choice: Android's body is Material's 16, everything else as iOS has it. */
export function typeFor(os: string, font: ThemeFont = "sans"): TypeScale {
  const base: TypeScale = os === "ios" ? type : { ...type, body: { ...type.body, fontSize: 16 } };
  const family = fontFamilyFor(font, os);
  if (!family) return base;
  return {
    largeTitle: { ...base.largeTitle, fontFamily: family },
    title: { ...base.title, fontFamily: family },
    headline: { ...base.headline, fontFamily: family },
    body: { ...base.body, fontFamily: family },
    callout: { ...base.callout, fontFamily: family },
    chat: { ...base.chat, fontFamily: family },
    footnote: { ...base.footnote, fontFamily: family },
    caption: { ...base.caption, fontFamily: family },
  };
}

/** Hairline width in standard contrast, boosted to a crisp 1px line in high contrast. */
export function dividerWidthFor(contrast: ThemeContrastMode = "standard", hairline = 0.5): number {
  return contrast === "high" ? 1 : hairline;
}

/** The smallest a tap target gets. */
export const minTap = 44;

/**
 * The phone shell, matched to the desktop's: a 48px top bar (plus the status bar), a 288px navigation drawer from the
 * left over a black/80 scrim that opens in 500ms and closes in 300ms, and solid tonal surfaces (no blur on Android).
 */
export const shellChrome = {
  topBarHeight: 48,
  drawerWidth: 288,
  /** At most this share of a narrow screen, so a sliver of the page stays in view to tap closed. */
  drawerMaxShare: 0.85,
  drawerScrim: "rgba(0, 0, 0, 0.8)",
  drawerInMs: 500,
  drawerOutMs: 300,
  /** The reading column the composer and prose share on wide screens (tablets), as on the desktop. */
  contentColumn: 768,
} as const;

/** The drawer's width on a screen `screenWidth` wide: 288, or less on a very narrow phone. */
export function drawerWidthFor(screenWidth: number): number {
  if (!Number.isFinite(screenWidth) || screenWidth <= 0) return shellChrome.drawerWidth;
  return Math.min(shellChrome.drawerWidth, Math.round(screenWidth * shellChrome.drawerMaxShare));
}
