import type { Appearance } from "@/api";
import type { QuietTones } from "./quiet";

/**
 * The warm look, Morning and Evening, as opensecond.ai has it: ink on warm paper in the Morning, warm charcoal in the
 * Evening, hairline edges, and one sun colour that means only "yes" or "this waits on you" (an approval's Yes, the
 * Waiting pill, a waiting teammate's dot). Cheer stays at the edges: a face, a dot; what you read is ink on paper.
 */

/** The preset id the warm look shows under (a local look: the server's own presets are left as they are). */
export const WARM_PRESET = "warm";

/** The look a person picks on this phone: the warm one (the default) or the theme OpenSecond keeps for every device. */
export type LookPreference = "warm" | "classic";

/** Morning, Evening, or whichever the phone is in (the default). */
export type LightPreference = "system" | "morning" | "evening";

export const LIGHT_PREFERENCES: readonly LightPreference[] = ["system", "morning", "evening"];

/** The system appearance a light preference asks for. */
export function appearanceForLight(light: LightPreference): Appearance {
  return light === "morning" ? "light" : light === "evening" ? "dark" : "system";
}

/** Its name in the switch. */
export const lightNames: Readonly<Record<LightPreference, string>> = { system: "Automatic", morning: "Morning", evening: "Evening" };

/** The next light on a tap of the sun-and-moon switch: from whichever shows now to the other one. */
export function toggledLight(showing: "light" | "dark"): LightPreference {
  return showing === "dark" ? "morning" : "evening";
}

/** The sun: Yes, a primary approval and a warm waiting dot, nothing else. `sunInk` reads on it in both lights. */
export const SUN = "#FFB84D";
export const SUN_PRESSED = "#FFA92B";
export const SUN_INK = "#1B1712";

/** The five members of the cast, each cut from the mark's disc and crescent, each in its own colour. */
export type CastRole = "lead" | "coder" | "scout" | "everyday" | "guard";
export const CAST_ROLES: readonly CastRole[] = ["lead", "coder", "scout", "everyday", "guard"];

/** The cast's colours: gold, sky blue, violet, coral and emerald, a shade deeper in the Morning so they hold on paper. */
export const CAST_COLORS: Readonly<Record<"light" | "dark", Readonly<Record<CastRole, string>>>> = {
  light: { lead: "#E9A13B", coder: "#3F8FDB", scout: "#7F69DE", everyday: "#DD5A4C", guard: "#1F9A6A" },
  dark: { lead: "#F2B44E", coder: "#4A9FE8", scout: "#8F78EE", everyday: "#F0705F", guard: "#4CC38A" },
};

/** Morning: white cards on warm paper (#FBF8F2), warm ink, hairlines of the ink at a tenth. */
export const MORNING: QuietTones = {
  background: "#FBF8F2",
  surface: "#FFFFFF",
  text: "#1B1712",
  textSecondary: "#5F564B",
  textTertiary: "#756B5F",
  surfaceL1: "#FFFFFF",
  surfaceL2: "#FFFFFF",
  surfaceL3: "#F5F0E7",
  surfaceL4: "#EFE8DC",
  borderLight: "#F0EBE3",
  borderDefault: "#E7E1D7",
  borderHeavy: "#D6CEC1",
  brand: "#1B1712",
  brandHover: "#3A332A",
  brandFg: "#FFFFFF",
  brandAccentBg: "#F3EEE5",
  focal: "#1B1712",
  focalSoft: "#F3EEE5",
  focalText: "#1B1712",
  onFocal: "#FFFFFF",
  cta: "#1B1712",
  ctaPressed: "#3A332A",
  ctaFg: "#FFFFFF",
  controlFill: "#F3EEE5",
  controlActive: "#FFFFFF",
  controlEdge: "#E2DBCF",
  controlOff: "#8F877C",
  insetBg: "#F3EEE5",
  selectedBg: "#F5EEE1",
  selectedBorder: "#D9C8AC",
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
  agentHues: ["#E9A13B", "#3F8FDB", "#7F69DE", "#DD5A4C", "#1F9A6A", "#B98A5E"],
};

/** Evening: warm charcoal (#121110, #181715, #1C1A18), warm paper-white ink. */
export const EVENING: QuietTones = {
  background: "#121110",
  surface: "#181715",
  text: "#F5F2EC",
  textSecondary: "#B2ABA1",
  textTertiary: "#968E85",
  surfaceL1: "#181715",
  surfaceL2: "#1C1A18",
  surfaceL3: "#252321",
  surfaceL4: "#2D2A27",
  borderLight: "#22201E",
  borderDefault: "#2E2B28",
  borderHeavy: "#423E3A",
  brand: "#F5F2EC",
  brandHover: "#E2DDD5",
  brandFg: "#121110",
  brandAccentBg: "#252321",
  focal: "#F5F2EC",
  focalSoft: "#252321",
  focalText: "#F5F2EC",
  onFocal: "#121110",
  cta: "#F5F2EC",
  ctaPressed: "#E2DDD5",
  ctaFg: "#121110",
  controlFill: "#1C1A18",
  controlActive: "#2D2A27",
  controlEdge: "#3A3733",
  controlOff: "#6A645D",
  insetBg: "#0E0D0C",
  selectedBg: "#2A2622",
  selectedBorder: "#5A5047",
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
  agentHues: ["#F2B44E", "#4A9FE8", "#8F78EE", "#F0705F", "#4CC38A", "#C9A27A"],
};

/**
 * The warm look's own chrome beyond the palette: the sun, the cast, and Liquid Glass's floating pills and dock. Where
 * the system's glass isn't drawn (Android, Reduce Transparency) `glassSolid` stands in, opaque; the hairline edge and
 * the lift stay.
 */
export interface WarmChrome {
  sun: string;
  sunPressed: string;
  sunInk: string;
  /** The sun at a quarter, behind a waiting count on a card. */
  sunSoft: string;
  cast: Readonly<Record<CastRole, string>>;
  /** A floating pill's or the dock's tint over what scrolls under it, its hairline, and its stand-in where no glass is drawn. */
  glassTint: string;
  glassEdge: string;
  glassSolid: string;
  /** The shadow that lifts a floating pill off the page. */
  glassShadow: string;
  /** How round a floating pill is, and the dock's height. */
  pillRadius: number;
  dockHeight: number;
}

export function warmChrome(scheme: "light" | "dark"): WarmChrome {
  const dark = scheme === "dark";
  return {
    sun: SUN,
    sunPressed: SUN_PRESSED,
    sunInk: SUN_INK,
    sunSoft: dark ? "#3A2E1C" : "#FFEFD6",
    cast: CAST_COLORS[scheme],
    glassTint: dark ? "rgba(28, 26, 24, 0.72)" : "rgba(255, 255, 255, 0.72)",
    glassEdge: dark ? "rgba(255, 248, 238, 0.12)" : "rgba(40, 28, 12, 0.10)",
    glassSolid: dark ? EVENING.surfaceL2 : MORNING.surface,
    glassShadow: dark ? "#000000" : "#3C280A",
    pillRadius: 999,
    dockHeight: 56,
  };
}
