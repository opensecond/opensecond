import { EVENING, MORNING, WARM_PRESET } from "./warm";

/**
 * The quiet monochrome themes on phones: Light, Dark, Pure Black and Liquid Glass, the
 * same ladder, hairlines, brand trio, status quartet and helper hues as the desktop. Every tone
 * is an opaque "#RRGGBB" (alpha hairlines are pre-blended onto the surface they sit on), so they
 * read on any parent and need no blur; Liquid Glass on a phone is its tonal steps alone.
 */

/** The four themes a person picks between, and the warm look's Morning and Evening (warm.ts). */
export type QuietThemeId = "light" | "warm-dark" | "pure-black" | "liquid-glass" | "warm-morning" | "warm-evening";

/** Server preset ids in the quiet family. */
export const MONOCHROME_PRESET = "monochrome";
export const PURE_BLACK_PRESET = "pure-black";
export const LIQUID_GLASS_PRESET = "liquid-glass";
export const QUIET_PRESET_IDS: readonly string[] = [MONOCHROME_PRESET, PURE_BLACK_PRESET, LIQUID_GLASS_PRESET];

export interface QuietTones {
  /** The screen ground and the card ground (the first ladder step). */
  background: string;
  surface: string;
  /**
   * Three ink tiers on APCA + OKLCH targets (colors.test.ts holds them): in dark themes primary |Lc| 90-102,
   * secondary 48-66, tertiary 35-48 on every step, each tier clearly darker in OKLCH lightness than the one above;
   * in Light primary 98+, secondary 65-82, tertiary 50-66.
   */
  text: string;
  textSecondary: string;
  textTertiary: string;
  /** Tonal elevation: tracks, composer/sheet, your bubble, selected. */
  surfaceL1: string;
  surfaceL2: string;
  surfaceL3: string;
  surfaceL4: string;
  /** Hairlines: light, default, heavy (focus edge). */
  borderLight: string;
  borderDefault: string;
  borderHeavy: string;
  /** The one loud action. */
  brand: string;
  brandHover: string;
  brandFg: string;
  /** Hue-less selection tint. */
  brandAccentBg: string;
  /**
   * The one focal accent, kept to the landmarks: the active tab, the primary action (cta), the picked option and what
   * waits on you (badges, counts). `focalText` is the accent as small text on `focalSoft`; `onFocal` reads on `focal`.
   */
  focal: string;
  focalSoft: string;
  focalText: string;
  onFocal: string;
  cta: string;
  ctaPressed: string;
  ctaFg: string;
  controlFill: string;
  controlActive: string;
  controlEdge: string;
  controlOff: string;
  /** A segmented switch's recessed trough: the chosen segment (`controlActive`) lifts out of it. */
  insetBg: string;
  /**
   * The selection contract for a picked row or an active filter: a focal wash, its focal edge and a 2.5pt `focal`
   * bar, pre-blended onto the card surface like every tone here.
   */
  selectedBg: string;
  selectedBorder: string;
  statusSuccess: string;
  statusWarning: string;
  statusError: string;
  statusInfo: string;
  statusSuccessBg: string;
  statusWarningBg: string;
  statusErrorBg: string;
  statusInfoBg: string;
  statusSuccessText: string;
  statusWarningText: string;
  statusErrorText: string;
  statusInfoText: string;
  /** Helper identity hues (never status). */
  agentHues: readonly [string, string, string, string, string, string];
}

const light: QuietTones = {
  background: "#F5F4F0",
  surface: "#FCFBF8",
  text: "#1F2024",
  textSecondary: "#6A6C73",
  textTertiary: "#94969D",
  surfaceL1: "#FCFBF8",
  surfaceL2: "#FCFBF8",
  surfaceL3: "#EAE8E1",
  surfaceL4: "#E4E2DB",
  borderLight: "#EFEEEB",
  borderDefault: "#E8E7E5",
  borderHeavy: "#D9D8D6",
  brand: "#1F2024",
  brandHover: "#3A3B40",
  brandFg: "#FFFFFF",
  brandAccentBg: "#EAE9E6",
  focal: "#4F46E5",
  focalSoft: "#E6E4EF",
  focalText: "#4338CA",
  onFocal: "#FFFFFF",
  cta: "#4F46E5",
  ctaPressed: "#4338CA",
  ctaFg: "#FFFFFF",
  controlFill: "#EBEAE7",
  controlActive: "#FCFBF8",
  controlEdge: "#DDDCDA",
  controlOff: "#919298",
  insetBg: "#EBEAE7",
  selectedBg: "#E9E7F6",
  selectedBorder: "#B7B3F0",
  statusSuccess: "#279B65",
  statusWarning: "#DF8A0C",
  statusError: "#DD2C2C",
  statusInfo: "#1968E6",
  statusSuccessBg: "#E2F3EB",
  statusWarningBg: "#FAEED6",
  statusErrorBg: "#FCE5E3",
  statusInfoBg: "#E5EEFA",
  statusSuccessText: "#156540",
  statusWarningText: "#8B4304",
  statusErrorText: "#A51D1D",
  statusInfoText: "#164898",
  agentHues: ["#D45494", "#E88C30", "#3B9B7B", "#9061D1", "#E45E44", "#2B95CA"],
};

const warmDark: QuietTones = {
  background: "#0B0C0F",
  surface: "#14161D",
  text: "#F2F3F5",
  textSecondary: "#A3A9B6",
  textTertiary: "#878E9C",
  surfaceL1: "#14161D",
  surfaceL2: "#1B1E27",
  surfaceL3: "#222632",
  surfaceL4: "#292F3E",
  borderLight: "#21242C",
  borderDefault: "#2B2E36",
  borderHeavy: "#3E424B",
  brand: "#ECEEF2",
  brandHover: "#D5D9E0",
  brandFg: "#0B0C0F",
  brandAccentBg: "#1F2126",
  focal: "#818CF8",
  focalSoft: "#1A1D2D",
  focalText: "#B4BFFD",
  onFocal: "#FFFFFF",
  cta: "#5B5CE6",
  ctaPressed: "#6B6CF0",
  ctaFg: "#FFFFFF",
  controlFill: "#1B1E27",
  controlActive: "#292F3E",
  controlEdge: "#363A43",
  controlOff: "#5F6165",
  insetBg: "#0E1016",
  selectedBg: "#252940",
  selectedBorder: "#505795",
  statusSuccess: "#77C591",
  statusWarning: "#E4B558",
  statusError: "#F47171",
  statusInfo: "#6CA7EF",
  statusSuccessBg: "#14291F",
  statusWarningBg: "#2C2011",
  statusErrorBg: "#2C1112",
  statusInfoBg: "#122136",
  statusSuccessText: "#9CDEB4",
  statusWarningText: "#F4C87B",
  statusErrorText: "#FAA6A3",
  statusInfoText: "#A1C8F7",
  agentHues: ["#E87DB3", "#F0A44C", "#53C69F", "#AB85E0", "#ED765E", "#52B1E0"],
};

const pureBlack: QuietTones = {
  background: "#000000",
  surface: "#0E1015",
  text: "#EDEEF0",
  textSecondary: "#A2A6AF",
  textTertiary: "#878B94",
  surfaceL1: "#0E1015",
  surfaceL2: "#161921",
  surfaceL3: "#1E222C",
  surfaceL4: "#272C38",
  borderLight: "#1F2125",
  borderDefault: "#2D2F33",
  borderHeavy: "#434548",
  brand: "#EDEEF0",
  brandHover: "#D4D6DA",
  brandFg: "#0A0B0D",
  brandAccentBg: "#171717",
  focal: "#818CF8",
  focalSoft: "#111220",
  focalText: "#B4BFFD",
  onFocal: "#FFFFFF",
  cta: "#5B5CE6",
  ctaPressed: "#6B6CF0",
  ctaFg: "#FFFFFF",
  controlFill: "#161921",
  controlActive: "#272C38",
  controlEdge: "#393B3F",
  controlOff: "#5B5C60",
  insetBg: "#08090C",
  selectedBg: "#23263E",
  selectedBorder: "#4D5492",
  statusSuccess: "#77B692",
  statusWarning: "#D1A661",
  statusError: "#DE7C7C",
  statusInfo: "#6CA7EF",
  statusSuccessBg: "#112218",
  statusWarningBg: "#261C0D",
  statusErrorBg: "#250E0E",
  statusInfoBg: "#111F32",
  statusSuccessText: "#94D1AE",
  statusWarningText: "#E2BE83",
  statusErrorText: "#F0A8A8",
  statusInfoText: "#9AC2F4",
  agentHues: ["#E87DB3", "#F0A44C", "#53C69F", "#AB85E0", "#ED765E", "#52B1E0"],
};

const liquidGlass: QuietTones = {
  background: "#08090C",
  surface: "#1C2028",
  text: "#F3F4F7",
  textSecondary: "#A6ACB9",
  textTertiary: "#8B92A1",
  surfaceL1: "#1C2028",
  surfaceL2: "#232730",
  surfaceL3: "#292E38",
  surfaceL4: "#303540",
  borderLight: "#2D323A",
  borderDefault: "#393D47",
  borderHeavy: "#4A4F59",
  brand: "#ECEEF2",
  brandHover: "#D5D9E0",
  brandFg: "#0B0C0F",
  brandAccentBg: "#212328",
  focal: "#818CF8",
  focalSoft: "#181A2B",
  focalText: "#B4BFFD",
  onFocal: "#FFFFFF",
  cta: "#5B5CE6",
  ctaPressed: "#6B6CF0",
  ctaFg: "#FFFFFF",
  controlFill: "#232730",
  controlActive: "#303540",
  controlEdge: "#424751",
  controlOff: "#65676D",
  insetBg: "#121419",
  selectedBg: "#323752",
  selectedBorder: "#59609B",
  statusSuccess: "#77C591",
  statusWarning: "#E4B558",
  statusError: "#F47171",
  statusInfo: "#6CA7EF",
  statusSuccessBg: "#14291F",
  statusWarningBg: "#2C2011",
  statusErrorBg: "#2C1112",
  statusInfoBg: "#122136",
  statusSuccessText: "#9CDEB4",
  statusWarningText: "#F4C87B",
  statusErrorText: "#FAA6A3",
  statusInfoText: "#A1C8F7",
  agentHues: ["#E87DB3", "#F0A44C", "#53C69F", "#AB85E0", "#ED765E", "#52B1E0"],
};

export const QUIET_TONES: Readonly<Record<QuietThemeId, QuietTones>> = {
  light,
  "warm-dark": warmDark,
  "pure-black": pureBlack,
  "liquid-glass": liquidGlass,
  "warm-morning": MORNING,
  "warm-evening": EVENING,
};

/** The quiet theme a preset shows as in a scheme, or `null` for an earlier accent preset (which keeps its own colours). */
export function quietThemeFor(presetId: string | undefined, scheme: "light" | "dark"): QuietThemeId | null {
  if (presetId === WARM_PRESET) return scheme === "light" ? "warm-morning" : "warm-evening";
  if (!presetId || !QUIET_PRESET_IDS.includes(presetId)) return null;
  if (scheme === "light") return "light";
  if (presetId === PURE_BLACK_PRESET) return "pure-black";
  if (presetId === LIQUID_GLASS_PRESET) return "liquid-glass";
  return "warm-dark";
}
