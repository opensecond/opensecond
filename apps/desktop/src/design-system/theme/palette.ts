/**
 * Morning and Evening: the one palette, light and dark, shared with the website. Warm paper and a warm charcoal, ink
 * on top; cheer stays at the edges. Selection, focus, progress and the primary action use the ink itself. The one hue
 * with a job is the sun (`sun*`): it means "yes", or "this waits on you", and nothing else. The other hues are the
 * quiet green for "connected / ready" and the error and warning states.
 *
 * Morning (light): canvas #FFFFFF, warm sidebar #FBF8F2, wells #F7F3EA / #F1EBDF, ink #1B1712, muted #5F564B, faint #756B5F.
 * Evening (dark): canvas #121110, sidebar #181715, cards #1A1917, wells #22201D, ink #F5F2EC, muted #B2ABA1, faint #989186.
 * The same values as the approved W1 desktop frames.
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
  /** The sun: "yes", the primary approval, and the warm dot on whatever waits for you. */
  sun: string;
  sunHover: string;
  /** Ink that sits on a sun fill. */
  sunInk: string;
  /** A wash of sun behind a waiting strip. */
  sunSoft: string;
  /** Sun-coloured text that still reads on this ground. */
  sunText: string;
  /** Amber arc stroke for issues needing the owner on teammate face rings. */
  ringNeeds: string;
}

const light: Palette = {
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
  controlRest: "#FFFFFF",
  controlFill: "rgba(40, 28, 12, 0.045)",
  controlFillHover: "rgba(40, 28, 12, 0.07)",
  controlActive: "#FFFFFF",
  controlEdge: "rgba(40, 28, 12, 0.34)",
  controlOff: "rgba(40, 28, 12, 0.34)",
  navHover: "rgba(40, 28, 12, 0.045)",
  popoverBg: "#FFFFFF",
  inputBg: "#FFFFFF",
  statusSuccess: "#1F7A4D",
  statusWarning: "hsl(36 90% 40%)",
  statusError: "hsl(0 70% 48%)",
  statusSuccessBg: "rgba(40, 28, 12, 0.045)",
  statusWarningBg: "rgba(40, 28, 12, 0.045)",
  statusErrorBg: "hsl(0 70% 48% / 0.08)",
  statusSuccessText: "#1F7A4D",
  statusWarningText: "hsl(30 90% 30%)",
  statusErrorText: "hsl(0 70% 40%)",
  selectedBg: "#F1EBDF",
  insetBg: "#F7F3EA",
  desktopSidebar: "#FBF8F2",
  desktopContent: "#FFFFFF",
  desktopRaised: "#FFFFFF",
  desktopRaisedHigh: "#FFFFFF",
  sun: "#FFB84D",
  sunHover: "#FFA92B",
  sunInk: "#1B1712",
  sunSoft: "#FFF3DE",
  sunText: "#9A5B00",
  ringNeeds: "#D97706",
};

const dark: Palette = {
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
  controlRest: "#22201D",
  controlFill: "rgba(255, 248, 238, 0.05)",
  controlFillHover: "rgba(255, 248, 238, 0.08)",
  controlActive: "#322F2B",
  controlEdge: "rgba(255, 248, 238, 0.32)",
  controlOff: "rgba(255, 248, 238, 0.32)",
  navHover: "rgba(255, 248, 238, 0.05)",
  popoverBg: "#22201D",
  inputBg: "#1A1917",
  statusSuccess: "#7FD3A3",
  statusWarning: "hsl(40 70% 62%)",
  statusError: "hsl(0 80% 68%)",
  statusSuccessBg: "rgba(255, 248, 238, 0.06)",
  statusWarningBg: "rgba(255, 248, 238, 0.06)",
  statusErrorBg: "hsl(0 80% 68% / 0.12)",
  statusSuccessText: "#7FD3A3",
  statusWarningText: "hsl(40 70% 70%)",
  statusErrorText: "hsl(0 80% 76%)",
  selectedBg: "#22201D",
  insetBg: "#22201D",
  desktopSidebar: "#181715",
  desktopContent: "#121110",
  desktopRaised: "#1A1917",
  desktopRaisedHigh: "#22201D",
  sun: "#FFB84D",
  sunHover: "#FFC56B",
  sunInk: "#161412",
  sunSoft: "rgba(255, 184, 77, 0.1)",
  sunText: "#FFC56B",
  ringNeeds: "#FFB84D",
};

export const PALETTES: Readonly<Record<"light" | "dark", Palette>> = { light, dark };
