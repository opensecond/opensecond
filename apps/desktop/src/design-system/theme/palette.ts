import { DARK_COLORS, LIGHT_COLORS, type SemanticColors } from "@opensecond/design-tokens/colors";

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

type DesktopOnlyPalette = Pick<
  Palette,
  | "controlRest"
  | "controlFill"
  | "controlFillHover"
  | "controlActive"
  | "controlEdge"
  | "controlOff"
  | "navHover"
  | "popoverBg"
  | "inputBg"
  | "statusWarning"
  | "statusError"
  | "statusSuccessBg"
  | "statusWarningBg"
  | "statusErrorBg"
  | "statusWarningText"
  | "statusErrorText"
  | "ringNeeds"
>;

function createPalette(colors: SemanticColors, desktop: DesktopOnlyPalette): Palette {
  return {
    bgPrimary: colors.bgPrimary,
    bgSecondary: colors.bgSecondary,
    bgTertiary: colors.bgTertiary,
    bgScrim: colors.bgScrim,
    surfaceL1: colors.surfaceL1,
    surfaceL2: colors.surfaceL2,
    surfaceL3: colors.surfaceL3,
    surfaceL4: colors.surfaceL4,
    borderLight: colors.borderLight,
    borderDefault: colors.borderDefault,
    borderHeavy: colors.borderHeavy,
    textPrimary: colors.textPrimary,
    textSecondary: colors.textSecondary,
    textTertiary: colors.textTertiary,
    cta: colors.cta,
    ctaHover: colors.ctaHover,
    ctaFg: colors.ctaFg,
    statusSuccess: colors.statusSuccess,
    statusSuccessText: colors.statusSuccess,
    selectedBg: colors.selectedBg,
    insetBg: colors.insetBg,
    desktopSidebar: colors.bgSecondary,
    desktopContent: colors.bgPrimary,
    desktopRaised: colors.surfaceL1,
    desktopRaisedHigh: colors.surfaceL2,
    sun: colors.sun,
    sunHover: colors.sunHover,
    sunInk: colors.sunInk,
    sunSoft: colors.sunSoft,
    sunText: colors.sunText,
    ...desktop,
  };
}

const light: Palette = createPalette(LIGHT_COLORS, {
  controlRest: "#FFFFFF",
  controlFill: "rgba(40, 28, 12, 0.045)",
  controlFillHover: "rgba(40, 28, 12, 0.07)",
  controlActive: "#FFFFFF",
  controlEdge: "rgba(40, 28, 12, 0.34)",
  controlOff: "rgba(40, 28, 12, 0.34)",
  navHover: "rgba(40, 28, 12, 0.045)",
  popoverBg: "#FFFFFF",
  inputBg: "#FFFFFF",
  statusWarning: "hsl(36 90% 40%)",
  statusError: "hsl(0 70% 48%)",
  statusSuccessBg: "rgba(40, 28, 12, 0.045)",
  statusWarningBg: "rgba(40, 28, 12, 0.045)",
  statusErrorBg: "hsl(0 70% 48% / 0.08)",
  statusWarningText: "hsl(30 90% 30%)",
  statusErrorText: "hsl(0 70% 40%)",
  ringNeeds: "#D97706",
});

const dark: Palette = createPalette(DARK_COLORS, {
  controlRest: "#22201D",
  controlFill: "rgba(255, 248, 238, 0.05)",
  controlFillHover: "rgba(255, 248, 238, 0.08)",
  controlActive: "#322F2B",
  controlEdge: "rgba(255, 248, 238, 0.32)",
  controlOff: "rgba(255, 248, 238, 0.32)",
  navHover: "rgba(255, 248, 238, 0.05)",
  popoverBg: "#22201D",
  inputBg: "#1A1917",
  statusWarning: "hsl(40 70% 62%)",
  statusError: "hsl(0 80% 68%)",
  statusSuccessBg: "rgba(255, 248, 238, 0.06)",
  statusWarningBg: "rgba(255, 248, 238, 0.06)",
  statusErrorBg: "hsl(0 80% 68% / 0.12)",
  statusWarningText: "hsl(40 70% 70%)",
  statusErrorText: "hsl(0 80% 76%)",
  ringNeeds: "#FFB84D",
});

export const PALETTES: Readonly<Record<"light" | "dark", Palette>> = { light, dark };
