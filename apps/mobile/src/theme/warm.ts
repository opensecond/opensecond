import { BOT_CAST, BOT_CAST_ROLES, type BotCastRole } from "@opensecond/bot-icons";
import { DARK_COLORS, LIGHT_COLORS } from "@opensecond/design-tokens/colors";
import type { Appearance } from "@/api";
import type { QuietTones } from "./quiet";
import type { TypeScale } from "./tokens";

/**
 * The warm look, Morning and Evening, as opensecond.ai has it: ink on warm paper in the Morning, neutral charcoal in
 * the Evening, hairline edges, and one sun colour that means only "yes" or "this waits on you" (an approval's Yes, the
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
export const SUN = LIGHT_COLORS.sun;
export const SUN_PRESSED = LIGHT_COLORS.sunHover;
export const SUN_INK = LIGHT_COLORS.sunInk;

/** The five members of the cast, matching the official OpenSecond character set and palette. */
export type CastRole = BotCastRole;
export const CAST_ROLES: readonly CastRole[] = BOT_CAST_ROLES;

/** The cast's official colours: gold, sky blue, violet, coral and emerald, kept consistent in both lights. */
export const CAST_COLORS: Readonly<Record<"light" | "dark", Readonly<Record<CastRole, string>>>> = {
  light: {
    lead: BOT_CAST.lead.disc,
    coder: BOT_CAST.coder.disc,
    scout: BOT_CAST.scout.disc,
    everyday: BOT_CAST.everyday.disc,
    guard: BOT_CAST.guard.disc,
  },
  dark: {
    lead: BOT_CAST.lead.disc,
    coder: BOT_CAST.coder.disc,
    scout: BOT_CAST.scout.disc,
    everyday: BOT_CAST.everyday.disc,
    guard: BOT_CAST.guard.disc,
  },
};

/** Morning: white cards on warm paper (#F8F6F2), warm ink, hairlines of the ink at a tenth (the mobile frames' wash). */
export const MORNING: QuietTones = {
  background: "#F8F6F2",
  surface: LIGHT_COLORS.bgPrimary,
  text: LIGHT_COLORS.textPrimary,
  textSecondary: "#645B50",
  textTertiary: "#706659",
  surfaceL1: LIGHT_COLORS.surfaceL1,
  surfaceL2: LIGHT_COLORS.surfaceL2,
  surfaceL3: "#F4F0E9",
  surfaceL4: "#EFE7D9",
  borderLight: "#F0EBE3",
  borderDefault: "#E7E1D7",
  borderHeavy: "#D6CEC1",
  brand: LIGHT_COLORS.cta,
  brandHover: "#3A332A",
  brandFg: LIGHT_COLORS.ctaFg,
  brandAccentBg: "#F3EEE5",
  focal: LIGHT_COLORS.cta,
  focalSoft: "#F3EEE5",
  focalText: LIGHT_COLORS.cta,
  onFocal: LIGHT_COLORS.ctaFg,
  cta: LIGHT_COLORS.cta,
  ctaPressed: "#3A332A",
  ctaFg: LIGHT_COLORS.ctaFg,
  controlFill: "#F3EEE5",
  controlActive: LIGHT_COLORS.surfaceL1,
  controlEdge: "#E2DBCF",
  controlOff: "#8F877C",
  insetBg: "#F3EEE5",
  selectedBg: "#F5EEE1",
  selectedBorder: "#D9C8AC",
  statusSuccess: LIGHT_COLORS.statusSuccess,
  statusWarning: LIGHT_COLORS.statusWarning,
  statusError: LIGHT_COLORS.statusError,
  statusInfo: LIGHT_COLORS.statusInfo,
  statusSuccessBg: LIGHT_COLORS.statusSuccessBg,
  statusWarningBg: LIGHT_COLORS.statusWarningBg,
  statusErrorBg: LIGHT_COLORS.statusErrorBg,
  statusInfoBg: LIGHT_COLORS.statusInfoBg,
  statusSuccessText: LIGHT_COLORS.statusSuccessText,
  statusWarningText: LIGHT_COLORS.statusWarningText,
  statusErrorText: LIGHT_COLORS.statusErrorText,
  statusInfoText: LIGHT_COLORS.statusInfoText,
  agentHues: ["#E9A13B", "#3F8FDB", "#7F69DE", "#DD5A4C", "#1F9A6A", "#B98A5E"],
};

/** Evening: a dark neutral charcoal (warm greys read brown on OLED), with the warmth kept in the paper-white ink. */
export const EVENING: QuietTones = {
  background: "#0D0D0D",
  surface: "#141414",
  text: DARK_COLORS.textPrimary,
  textSecondary: "#B0ACA6",
  textTertiary: "#94908A",
  surfaceL1: "#141414",
  surfaceL2: "#191919",
  surfaceL3: "#212121",
  surfaceL4: "#292929",
  borderLight: "#1F1F1F",
  borderDefault: "#2A2A2A",
  borderHeavy: "#3C3C3C",
  brand: DARK_COLORS.cta,
  brandHover: DARK_COLORS.ctaHover,
  brandFg: "#0D0D0D",
  brandAccentBg: "#212121",
  focal: DARK_COLORS.cta,
  focalSoft: "#212121",
  focalText: DARK_COLORS.cta,
  onFocal: "#0D0D0D",
  cta: DARK_COLORS.cta,
  ctaPressed: DARK_COLORS.ctaHover,
  ctaFg: "#0D0D0D",
  controlFill: "#191919",
  controlActive: "#292929",
  controlEdge: "#353535",
  controlOff: "#636363",
  insetBg: "#080808",
  selectedBg: "#262626",
  selectedBorder: "#525252",
  statusSuccess: DARK_COLORS.statusSuccess,
  statusWarning: DARK_COLORS.statusWarning,
  statusError: DARK_COLORS.statusError,
  statusInfo: DARK_COLORS.statusInfo,
  statusSuccessBg: DARK_COLORS.statusSuccessBg,
  statusWarningBg: DARK_COLORS.statusWarningBg,
  statusErrorBg: DARK_COLORS.statusErrorBg,
  statusInfoBg: DARK_COLORS.statusInfoBg,
  statusSuccessText: DARK_COLORS.statusSuccessText,
  statusWarningText: DARK_COLORS.statusWarningText,
  statusErrorText: DARK_COLORS.statusErrorText,
  statusInfoText: DARK_COLORS.statusInfoText,
  agentHues: ["#F2B44E", "#4A9FE8", "#8F78EE", "#F0705F", "#4CC38A", "#C9A27A"],
};

/** The editorial serif the warm headings set a word or a name in, italic ("Good morning, *Alex.*"). */
export const EDITORIAL_SERIF: Readonly<Record<"ios" | "android", string>> = { ios: "Didot", android: "serif" };

/**
 * The warm look's own chrome beyond the palette: the sun, the cast, and Liquid Glass's floating circles, capsules and
 * dock, as the mobile frames draw them (a 44pt circle at each edge, a 44pt title capsule, a 54pt dock). Where the system's
 * glass isn't drawn (Android, Reduce Transparency) `glassSolid` stands in, opaque; the hairline edge and the lift stay.
 */
export interface WarmChrome {
  sun: string;
  sunPressed: string;
  sunInk: string;
  /** The sun at a quarter, behind a waiting count on a card. */
  sunSoft: string;
  /** The Waiting pill's fill and edge, and the ink its count is set in. */
  sunFill: string;
  sunLine: string;
  waitingInk: string;
  cast: Readonly<Record<CastRole, string>>;
  /** The home list's paper (white in the Morning) and the light-wash glow at its top right. */
  paper: string;
  glow: readonly [string, string];
  /** Your own bubble: a warm sand, never the sun. */
  userBubble: string;
  /** A floating pill's or the dock's tint over what scrolls under it, its hairline, its top highlight, and its stand-in where no glass is drawn. */
  glassTint: string;
  glassEdge: string;
  glassHighlight: string;
  glassSolid: string;
  /** The shadow that lifts a floating pill off the page. */
  glassShadow: string;
  /** Live work's blue (a plan's bar, a running step), done's green dot, and a bar's empty track. */
  work: string;
  okDot: string;
  track: string;
  /** The mint card of what stays on your computer (the privacy wall, Local only). */
  mintBg: string;
  mintLine: string;
  mintInk: string;
  mintSub: string;
  /** Ring segment colors on teammate faces and the subtle empty ring track. */
  ringNeeds: string;
  ringMoving: string;
  ringUpNext: string;
  ringTrack: string;
  /** Full-screen issue story backdrop tint per cast role. */
  storySurface: Readonly<Record<CastRole, string>>;
  /** Space filter chips on the Chats list. */
  chipBg: string;
  chipSelectedBg: string;
  chipSelectedInk: string;
  /** Floating bottom navigation capsule glass, rim, selected pill, and solid fallback. */
  barGlassTint: string;
  barGlassAndroidTint: string;
  barGlassSolid: string;
  barPillSelected: string;
  barRimTop: string;
  barRimEdge: string;
  /** How round a floating pill is, a glass circle's size, the title capsule's height, the dock's height, a sheet's top radius. */
  pillRadius: number;
  circle: number;
  capsule: number;
  dockHeight: number;
  sheetRadius: number;
  /** A card's radius in the warm frames. */
  cardRadius: number;
}

export function warmChrome(scheme: "light" | "dark"): WarmChrome {
  const dark = scheme === "dark";
  return {
    sun: SUN,
    sunPressed: SUN_PRESSED,
    sunInk: SUN_INK,
    sunSoft: dark ? "#3A2E1C" : "#FFEFD6",
    sunFill: dark ? EVENING.surfaceL2 : "#FFF6E4",
    sunLine: dark ? "rgba(255, 184, 77, 0.34)" : "rgba(224, 148, 30, 0.42)",
    waitingInk: dark ? "#FFC872" : SUN_INK,
    cast: CAST_COLORS[scheme],
    paper: dark ? EVENING.background : "#FFFFFF",
    glow: dark ? ["rgba(143, 128, 214, 0.17)", "rgba(110, 100, 170, 0.07)"] : ["rgba(255, 206, 122, 0.34)", "rgba(255, 231, 188, 0.16)"],
    userBubble: dark ? "#2E2E2E" : "#EFE7D9",
    glassTint: dark ? "rgba(30, 30, 30, 0.74)" : "rgba(255, 255, 255, 0.78)",
    glassEdge: dark ? "rgba(255, 255, 255, 0.12)" : "rgba(40, 28, 12, 0.10)",
    glassHighlight: dark ? "rgba(255, 255, 255, 0.10)" : "rgba(255, 255, 255, 0.95)",
    glassSolid: dark ? EVENING.surfaceL2 : MORNING.surface,
    glassShadow: dark ? "#000000" : "#3C280A",
    work: dark ? "#7CC4F8" : "#2F7FCB",
    okDot: dark ? "#5FC48D" : "#3BA56E",
    track: dark ? "rgba(255, 255, 255, 0.12)" : "rgba(40, 28, 12, 0.10)",
    mintBg: dark ? "#182320" : "#E9F7F0",
    mintLine: dark ? "rgba(127, 217, 174, 0.20)" : "rgba(31, 122, 77, 0.18)",
    mintInk: dark ? "#A9E8CB" : "#17603C",
    mintSub: dark ? "#B5C2BB" : "#3F5A4C",
    ringNeeds: SUN,
    ringMoving: dark ? "#5FC48D" : "#3BA56E",
    ringUpNext: dark ? "rgba(255, 255, 255, 0.24)" : "rgba(40, 28, 12, 0.20)",
    ringTrack: dark ? "#2A2A2A" : "#E7E1D7",
    storySurface: dark
      ? { lead: "#2A2012", coder: "#17242F", scout: "#211C33", everyday: "#301B18", guard: "#152820" }
      : { lead: "#FBEBCF", coder: "#DCEBF7", scout: "#E9E3FB", everyday: "#FBE1DC", guard: "#DCF3E7" },
    chipBg: dark ? "#1E1E1E" : "#F4F0E9",
    chipSelectedBg: dark ? "#3A2C14" : "#FFE9C2",
    chipSelectedInk: dark ? "#FFC872" : "#8A5200",
    barGlassTint: dark ? "rgba(46, 46, 46, 0.34)" : "rgba(255, 255, 255, 0.52)",
    barGlassAndroidTint: dark ? "rgba(38, 38, 42, 0.52)" : "rgba(255, 255, 255, 0.62)",
    barGlassSolid: dark ? "#262626" : "#FBF9F5",
    barPillSelected: dark ? "rgba(0, 0, 0, 0.36)" : "rgba(50, 34, 10, 0.10)",
    barRimTop: dark ? "rgba(255, 255, 255, 0.42)" : "rgba(255, 255, 255, 0.95)",
    barRimEdge: dark ? "rgba(255, 255, 255, 0.16)" : "rgba(60, 40, 10, 0.14)",
    pillRadius: 999,
    circle: 44,
    capsule: 44,
    dockHeight: 54,
    sheetRadius: 28,
    cardRadius: 24,
  };
}

/** The warm look reads its chat at the frames' 16/22.5 (the bubbles' own voice); every other look keeps 14.5/22. */
export function warmType(scale: TypeScale, warm: boolean): TypeScale {
  return warm ? { ...scale, chat: { ...scale.chat, fontSize: 16, lineHeight: 22.5 } } : scale;
}
