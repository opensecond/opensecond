/**
 * The one palette, light and dark, taken from the OpenSecond design canvas tokens: neutral ink on white or near-black,
 * no hue accent. Selection, focus, progress and the primary action all use the ink itself. The only hues are the quiet
 * green for "connected / ready" and the error and warning states.
 *
 * Canvas token -> field: paper -> bgPrimary/desktopContent, card -> surfaceL1/desktopRaised, card-2 -> bgTertiary/insetBg,
 * raised -> surfaceL2/popoverBg, sidebar -> bgSecondary/desktopSidebar, ink / ink-muted / ink-faint -> text tiers,
 * line / line-2 / line-3 -> border tiers, selected-soft -> selectedBg, cta-bg / cta-fg -> cta, ok -> statusSuccess.
 */
export interface Palette {
  bgPrimary: string;
  bgSecondary: string;
  bgTertiary: string;
  bgScrim: string;
  /** Tonal elevation ladder: cards, composer and popovers, user bubble, pressed. */
  surfaceL1: string;
  surfaceL2: string;
  surfaceL3: string;
  surfaceL4: string;
  borderLight: string;
  borderDefault: string;
  borderHeavy: string;
  textPrimary: string;
  textSecondary: string;
  textTertiary: string;
  /** The primary action: ink fill. */
  cta: string;
  ctaHover: string;
  ctaFg: string;
  controlRest: string;
  controlFill: string;
  controlFillHover: string;
  controlActive: string;
  controlEdge: string;
  controlOff: string;
  navHover: string;
  popoverBg: string;
  inputBg: string;
  statusSuccess: string;
  statusWarning: string;
  statusError: string;
  statusSuccessBg: string;
  statusWarningBg: string;
  statusErrorBg: string;
  statusSuccessText: string;
  statusWarningText: string;
  statusErrorText: string;
  selectedBg: string;
  insetBg: string;
  desktopSidebar: string;
  desktopContent: string;
  desktopRaised: string;
  desktopRaisedHigh: string;
}

const light: Palette = {
  bgPrimary: "#FFFFFF",
  bgSecondary: "#F9F9F9",
  bgTertiary: "#F3F3F3",
  bgScrim: "rgba(0, 0, 0, 0.32)",
  surfaceL1: "#FFFFFF",
  surfaceL2: "#FFFFFF",
  surfaceL3: "#F3F3F3",
  surfaceL4: "#E9E9E9",
  borderLight: "rgba(0, 0, 0, 0.07)",
  borderDefault: "rgba(0, 0, 0, 0.11)",
  borderHeavy: "rgba(0, 0, 0, 0.2)",
  textPrimary: "#0D0D0D",
  textSecondary: "#5D5D5D",
  textTertiary: "#8F8F8F",
  cta: "#0D0D0D",
  ctaHover: "#2B2B2B",
  ctaFg: "#FFFFFF",
  controlRest: "#FFFFFF",
  controlFill: "rgba(0, 0, 0, 0.04)",
  controlFillHover: "rgba(0, 0, 0, 0.07)",
  controlActive: "#FFFFFF",
  controlEdge: "rgba(0, 0, 0, 0.2)",
  controlOff: "rgba(0, 0, 0, 0.22)",
  navHover: "rgba(0, 0, 0, 0.04)",
  popoverBg: "#FFFFFF",
  inputBg: "#FFFFFF",
  statusSuccess: "hsl(152 50% 32%)",
  statusWarning: "hsl(36 90% 40%)",
  statusError: "hsl(0 70% 48%)",
  statusSuccessBg: "rgba(0, 0, 0, 0.04)",
  statusWarningBg: "rgba(0, 0, 0, 0.04)",
  statusErrorBg: "hsl(0 70% 48% / 0.08)",
  statusSuccessText: "hsl(152 50% 28%)",
  statusWarningText: "hsl(30 90% 30%)",
  statusErrorText: "hsl(0 70% 40%)",
  selectedBg: "rgba(0, 0, 0, 0.04)",
  insetBg: "#F3F3F3",
  desktopSidebar: "#F9F9F9",
  desktopContent: "#FFFFFF",
  desktopRaised: "#FFFFFF",
  desktopRaisedHigh: "#FFFFFF",
};

const dark: Palette = {
  bgPrimary: "#121212",
  bgSecondary: "#0D0D0D",
  bgTertiary: "#212121",
  bgScrim: "rgba(0, 0, 0, 0.6)",
  surfaceL1: "#171717",
  surfaceL2: "#262626",
  surfaceL3: "#2F2F2F",
  surfaceL4: "#383838",
  borderLight: "rgba(255, 255, 255, 0.08)",
  borderDefault: "rgba(255, 255, 255, 0.12)",
  borderHeavy: "rgba(255, 255, 255, 0.22)",
  textPrimary: "#ECECEC",
  textSecondary: "#B4B4B4",
  textTertiary: "#8F8F8F",
  cta: "#ECECEC",
  ctaHover: "#D4D4D4",
  ctaFg: "#0D0D0D",
  controlRest: "#212121",
  controlFill: "#212121",
  controlFillHover: "#262626",
  controlActive: "#2F2F2F",
  controlEdge: "rgba(255, 255, 255, 0.22)",
  controlOff: "rgba(255, 255, 255, 0.28)",
  navHover: "rgba(255, 255, 255, 0.05)",
  popoverBg: "#262626",
  inputBg: "#171717",
  statusSuccess: "hsl(150 32% 58%)",
  statusWarning: "hsl(40 70% 62%)",
  statusError: "hsl(0 80% 68%)",
  statusSuccessBg: "rgba(255, 255, 255, 0.06)",
  statusWarningBg: "rgba(255, 255, 255, 0.06)",
  statusErrorBg: "hsl(0 80% 68% / 0.12)",
  statusSuccessText: "hsl(150 32% 66%)",
  statusWarningText: "hsl(40 70% 70%)",
  statusErrorText: "hsl(0 80% 76%)",
  selectedBg: "rgba(255, 255, 255, 0.06)",
  insetBg: "#212121",
  desktopSidebar: "#0D0D0D",
  desktopContent: "#121212",
  desktopRaised: "#171717",
  desktopRaisedHigh: "#262626",
};

export const PALETTES: Readonly<Record<"light" | "dark", Palette>> = { light, dark };
