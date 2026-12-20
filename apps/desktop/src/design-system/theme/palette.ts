/**
 * Morning and Evening: the one palette, light and dark, shared with the website. Warm paper and a warm charcoal, ink
 * on top; cheer stays at the edges. Selection, focus, progress and the primary action use the ink itself. The one hue
 * with a job is the sun (`sun*`): it means "yes", or "this waits on you", and nothing else. The other hues are the
 * quiet green for "connected / ready" and the error and warning states.
 *
 * Morning (light): canvas #FFFFFF, warm sidebar #FBF8F2, cards #FFFFFF, ink #1C1917, muted #78716C.
 * Evening (dark): canvas #121110, sidebar #181715, cards #1C1A18, ink #F7F4EE, muted #A8A29E.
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
}

const light: Palette = {
  bgPrimary: "#FFFFFF",
  bgSecondary: "#FBF8F2",
  bgTertiary: "#F5F0E7",
  bgScrim: "rgba(28, 25, 23, 0.32)",
  surfaceL1: "#FFFFFF",
  surfaceL2: "#FFFFFF",
  surfaceL3: "#F5F0E7",
  surfaceL4: "#EDE6DA",
  borderLight: "rgba(28, 25, 23, 0.08)",
  borderDefault: "rgba(28, 25, 23, 0.12)",
  borderHeavy: "rgba(28, 25, 23, 0.22)",
  textPrimary: "#1C1917",
  textSecondary: "#78716C",
  textTertiary: "#8C847C",
  cta: "#1C1917",
  ctaHover: "#35302C",
  ctaFg: "#FFFFFF",
  controlRest: "#FFFFFF",
  controlFill: "rgba(28, 25, 23, 0.04)",
  controlFillHover: "rgba(28, 25, 23, 0.07)",
  controlActive: "#FFFFFF",
  controlEdge: "rgba(28, 25, 23, 0.22)",
  controlOff: "rgba(28, 25, 23, 0.24)",
  navHover: "rgba(28, 25, 23, 0.04)",
  popoverBg: "#FFFFFF",
  inputBg: "#FFFFFF",
  statusSuccess: "hsl(152 50% 32%)",
  statusWarning: "hsl(36 90% 40%)",
  statusError: "hsl(0 70% 48%)",
  statusSuccessBg: "rgba(28, 25, 23, 0.04)",
  statusWarningBg: "rgba(28, 25, 23, 0.04)",
  statusErrorBg: "hsl(0 70% 48% / 0.08)",
  statusSuccessText: "hsl(152 50% 28%)",
  statusWarningText: "hsl(30 90% 30%)",
  statusErrorText: "hsl(0 70% 40%)",
  selectedBg: "rgba(28, 25, 23, 0.05)",
  insetBg: "#F5F0E7",
  desktopSidebar: "#FBF8F2",
  desktopContent: "#FFFFFF",
  desktopRaised: "#FFFFFF",
  desktopRaisedHigh: "#FFFFFF",
  sun: "#FFB84D",
  sunHover: "#FFA92B",
  sunInk: "#1C1917",
  sunSoft: "rgba(255, 184, 77, 0.16)",
  sunText: "#8A4B00",
};

const dark: Palette = {
  bgPrimary: "#121110",
  bgSecondary: "#181715",
  bgTertiary: "#24221F",
  bgScrim: "rgba(0, 0, 0, 0.6)",
  surfaceL1: "#1C1A18",
  surfaceL2: "#24221F",
  surfaceL3: "#2A2724",
  surfaceL4: "#322F2B",
  borderLight: "rgba(255, 248, 235, 0.08)",
  borderDefault: "rgba(255, 248, 235, 0.12)",
  borderHeavy: "rgba(255, 248, 235, 0.22)",
  textPrimary: "#F7F4EE",
  textSecondary: "#A8A29E",
  textTertiary: "#857F78",
  cta: "#F7F4EE",
  ctaHover: "#E2DDD5",
  ctaFg: "#121110",
  controlRest: "#24221F",
  controlFill: "#24221F",
  controlFillHover: "#2A2724",
  controlActive: "#322F2B",
  controlEdge: "rgba(255, 248, 235, 0.22)",
  controlOff: "rgba(255, 248, 235, 0.28)",
  navHover: "rgba(255, 248, 235, 0.05)",
  popoverBg: "#24221F",
  inputBg: "#1C1A18",
  statusSuccess: "hsl(150 32% 58%)",
  statusWarning: "hsl(40 70% 62%)",
  statusError: "hsl(0 80% 68%)",
  statusSuccessBg: "rgba(255, 248, 235, 0.06)",
  statusWarningBg: "rgba(255, 248, 235, 0.06)",
  statusErrorBg: "hsl(0 80% 68% / 0.12)",
  statusSuccessText: "hsl(150 32% 66%)",
  statusWarningText: "hsl(40 70% 70%)",
  statusErrorText: "hsl(0 80% 76%)",
  selectedBg: "rgba(255, 248, 235, 0.06)",
  insetBg: "#24221F",
  desktopSidebar: "#181715",
  desktopContent: "#121110",
  desktopRaised: "#1C1A18",
  desktopRaisedHigh: "#24221F",
  sun: "#FFB84D",
  sunHover: "#FFC56B",
  sunInk: "#161412",
  sunSoft: "rgba(255, 184, 77, 0.12)",
  sunText: "#FFC56B",
};

export const PALETTES: Readonly<Record<"light" | "dark", Palette>> = { light, dark };
