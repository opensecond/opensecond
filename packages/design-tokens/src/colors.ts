export type ThemeMode = "light" | "dark";

export interface SemanticColors {
  readonly bgPrimary: string;
  readonly bgSecondary: string;
  readonly bgTertiary: string;
  readonly bgScrim: string;
  readonly surfaceL1: string;
  readonly surfaceL2: string;
  readonly surfaceL3: string;
  readonly surfaceL4: string;
  readonly borderLight: string;
  readonly borderDefault: string;
  readonly borderHeavy: string;
  readonly textPrimary: string;
  readonly textSecondary: string;
  readonly textTertiary: string;
  readonly cta: string;
  readonly ctaHover: string;
  readonly ctaFg: string;
  readonly sun: string;
  readonly sunHover: string;
  readonly sunInk: string;
  readonly sunSoft: string;
  readonly sunText: string;
  readonly statusSuccess: string;
  readonly statusWarning: string;
  readonly statusError: string;
  readonly statusInfo: string;
  readonly statusSuccessBg: string;
  readonly statusWarningBg: string;
  readonly statusErrorBg: string;
  readonly statusInfoBg: string;
  readonly statusSuccessText: string;
  readonly statusWarningText: string;
  readonly statusErrorText: string;
  readonly statusInfoText: string;
  readonly selectedBg: string;
  readonly insetBg: string;
}

/**
 * Morning (light) semantic palette.
 * Grounds, surfaces, borders, ink, CTA, sun, selection, and inset match OpenSecond desktop's Morning palette;
 * status quartet values use cross-platform `#RRGGBB` hex from OpenSecond mobile's Morning palette.
 */
export const LIGHT_COLORS: SemanticColors = Object.freeze({
  bgPrimary: "#FFFFFF",
  bgSecondary: "#FBF8F2",
  bgTertiary: "#F7F3EA",
  bgScrim: "rgba(28, 25, 23, 0.32)",
  surfaceL1: "#FFFFFF",
  surfaceL2: "#FFFFFF",
  surfaceL3: "#F7F3EA",
  surfaceL4: "#F1EBDF",
  borderLight: "rgba(40, 28, 12, 0.11)",
  borderDefault: "rgba(40, 28, 12, 0.18)",
  borderHeavy: "rgba(40, 28, 12, 0.34)",
  textPrimary: "#1B1712",
  textSecondary: "#5F564B",
  textTertiary: "#756B5F",
  cta: "#1B1712",
  ctaHover: "#36302A",
  ctaFg: "#FFFFFF",
  sun: "#FFB84D",
  sunHover: "#FFA92B",
  sunInk: "#1B1712",
  sunSoft: "#FFF3DE",
  sunText: "#9A5B00",
  statusSuccess: "#1F7A4D",
  statusWarning: "#B86A0A",
  statusError: "#C4382A",
  statusInfo: "#2F72C4",
  statusSuccessBg: "#E3F2E9",
  statusWarningBg: "#FBEFDC",
  statusErrorBg: "#FBE7E3",
  statusInfoBg: "#E6EFFA",
  statusSuccessText: "#15603C",
  statusWarningText: "#8B4C04",
  statusErrorText: "#9E2A1F",
  statusInfoText: "#1E5296",
  selectedBg: "#F1EBDF",
  insetBg: "#F7F3EA",
});

/**
 * Evening (dark) semantic palette.
 * Grounds, surfaces, borders, ink, CTA, sun, selection, and inset match OpenSecond desktop's Evening palette;
 * status quartet values use cross-platform `#RRGGBB` hex from OpenSecond mobile's Evening palette.
 */
export const DARK_COLORS: SemanticColors = Object.freeze({
  bgPrimary: "#121110",
  bgSecondary: "#181715",
  bgTertiary: "#22201D",
  bgScrim: "rgba(0, 0, 0, 0.6)",
  surfaceL1: "#1A1917",
  surfaceL2: "#22201D",
  surfaceL3: "#22201D",
  surfaceL4: "#2A2724",
  borderLight: "rgba(255, 248, 238, 0.1)",
  borderDefault: "rgba(255, 248, 238, 0.16)",
  borderHeavy: "rgba(255, 248, 238, 0.32)",
  textPrimary: "#F5F2EC",
  textSecondary: "#B2ABA1",
  textTertiary: "#989186",
  cta: "#F5F2EC",
  ctaHover: "#E2DDD5",
  ctaFg: "#121110",
  sun: "#FFB84D",
  sunHover: "#FFC56B",
  sunInk: "#161412",
  sunSoft: "rgba(255, 184, 77, 0.1)",
  sunText: "#FFC56B",
  statusSuccess: "#7FD3A3",
  statusWarning: "#E4B558",
  statusError: "#F47F6E",
  statusInfo: "#7DB2F0",
  statusSuccessBg: "#142A1E",
  statusWarningBg: "#2C2111",
  statusErrorBg: "#2D1512",
  statusInfoBg: "#132236",
  statusSuccessText: "#A3E2BE",
  statusWarningText: "#F4C87B",
  statusErrorText: "#FAAFA3",
  statusInfoText: "#A9CBF6",
  selectedBg: "#22201D",
  insetBg: "#22201D",
});

export function getSemanticColors(mode: ThemeMode): SemanticColors {
  return mode === "dark" ? DARK_COLORS : LIGHT_COLORS;
}
