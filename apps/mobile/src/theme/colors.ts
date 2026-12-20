import type { ThemeContrastMode, ThemeTokens } from "@/api";
import { QUIET_TONES, quietThemeFor, type QuietThemeId } from "./quiet";

/** What the screens paint with, mapped from one appearance of the server's theme tokens (GET /api/theme). */
export interface Palette {
  /** The screen behind everything. */
  background: string;
  /** Cards, rows, sheets. */
  surface: string;
  /** A surface on a surface: a pressed row, an input. */
  surfaceRaised: string;
  border: string;
  text: string;
  textSecondary: string;
  textTertiary: string;
  /** The theme's colour: links, selection, progress. */
  accent: string;
  /** A pale accent fill behind accent text or a selected thing. */
  accentSoft: string;
  /** Text and icons on an accent fill. */
  onAccent: string;
  /** The primary button's fill and the text on it. */
  primary: string;
  onPrimary: string;
  /** Text and icons on a status fill (done, danger, warning, working). */
  onStatus: string;
  /** An on switch's thumb, on the accent track and still seen against the dark rows. */
  switchThumb: string;
  /** What waits on you: the theme's accent. */
  needsYou: string;
  /** Work going on: a busy room, the assistant's steps, a run's chip. The theme's info. */
  working: string;
  /**
   * Running, in the task plans' views: a run going on a task, a step being worked on. The theme's warn, as on the
   * desktop; always drawn with a shape (a spinner, a ring), so it isn't colour alone.
   */
  running: string;
  /** Queued, and other quiet information. */
  info: string;
  done: string;
  warning: string;
  danger: string;
  /** Your own chat bubble and its text. */
  bubbleMine: string;
  onBubbleMine: string;
  /** The assistant's chat bubble and its edge; its words keep the theme's text and link colours. */
  bubbleTheirs: string;
  bubbleTheirsEdge: string;
  /** A segmented switch's track: set into the row in light, lifted off it in dark. */
  track: string;
  /** The chosen segment, raised off the track, and its edge. */
  raised: string;
  raisedEdge: string;
  /** The edge of a choice not chosen (a look's card): the border in light; in dark, a line lifted off the row so it shows. */
  outline: string;
  /** The one focal accent (active tab, picked option, what waits on you), its soft fill, its small-text ink and the ink on it. */
  focal: string;
  focalSoft: string;
  focalText: string;
  onFocal: string;
  /** An on switch's track. */
  toggleOn: string;
  /** The colour of a card's soft lift shadow. */
  shadow: string;
  /** Tonal elevation ladder: tracks, composer/sheet, your bubble, selected. */
  surfaceL1: string;
  surfaceL2: string;
  surfaceL3: string;
  surfaceL4: string;
  /** Hairline stops; `borderHeavy` is a focused field's edge. */
  borderLight: string;
  borderDefault: string;
  borderHeavy: string;
  /** The brand trio: the one loud action's fill, pressed fill, and ink. */
  brand: string;
  brandPressed: string;
  onBrand: string;
  /** Hue-less selection tint (a chosen row or chip). */
  selected: string;
  /** The selection contract for a picked row or an active filter: focal wash, focal edge and the 2.5pt focal bar. */
  selectedBg: string;
  selectedBorder: string;
  selectedBar: string;
  /** A segmented switch's recessed trough. */
  insetBg: string;
  /** Resting control fill, the active segment, and its edge. */
  controlFill: string;
  controlActive: string;
  controlEdge: string;
  /** Status quartet dots with their soft tints and readable words. */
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
  agentHue1: string;
  agentHue2: string;
  agentHue3: string;
  agentHue4: string;
  agentHue5: string;
  agentHue6: string;
}

function hues(h: readonly string[]): Pick<Palette, "agentHue1" | "agentHue2" | "agentHue3" | "agentHue4" | "agentHue5" | "agentHue6"> {
  return { agentHue1: h[0]!, agentHue2: h[1]!, agentHue3: h[2]!, agentHue4: h[3]!, agentHue5: h[4]!, agentHue6: h[5]! };
}

/** How far the assistant's bubble stands from the chat's background, at least: enough to see where it ends. */
export const THEIRS_APART = 1.2;

/** In dark, the share of the text colour lifted into a row for a switch's track, its chosen segment, that segment's edge,
 * and the edge of a choice not chosen. */
const lifted = { track: 0.05, raised: 0.12, raisedEdge: 0.2, outline: 0.09 } as const;

/** Derives server-equivalent high-contrast border, muted, and faint tokens from standard tokens. */
export function applyHighContrastTokens(t: ThemeTokens): ThemeTokens {
  return {
    ...t,
    border: mix(t.text, t.border, 0.42),
    muted: mix(t.text, t.muted, 0.45),
    faint: mix(t.text, t.faint, 0.35),
  };
}

const LEGACY_AGENT_HUES = {
  light: ["#D45494", "#E88C30", "#3B9B7B", "#9061D1", "#E45E44", "#2B95CA"],
  dark: ["#E87DB3", "#F0A44C", "#53C69F", "#AB85E0", "#ED765E", "#52B1E0"],
} as const;

/** The quiet ladder, hairlines and status set for an earlier accent preset, from its 14 colours. */
function derivedQuiet(t: ThemeTokens, dark: boolean): Omit<Palette, keyof ReturnType<typeof basePalette>> {
  return {
    surfaceL1: t.surface,
    surfaceL2: dark ? t.surfaceRaised : t.surface,
    surfaceL3: dark ? mix(t.text, t.surfaceRaised, 0.06) : t.surfaceRaised,
    surfaceL4: mix(t.text, t.surfaceRaised, dark ? 0.12 : 0.05),
    borderLight: mix(t.text, t.surface, 0.05),
    borderDefault: t.border,
    borderHeavy: mix(t.text, t.border, 0.3),
    brand: t.accent,
    brandPressed: mix(t.text, t.accent, 0.12),
    onBrand: t.onAccent,
    focal: t.accent,
    focalSoft: t.accentSoft,
    focalText: t.accent,
    onFocal: t.onAccent,
    toggleOn: t.accent,
    shadow: "#000000",
    selected: t.accentSoft,
    selectedBg: t.accentSoft,
    selectedBorder: mix(t.accent, t.surface, 0.5),
    selectedBar: t.accent,
    insetBg: t.surfaceRaised,
    controlFill: t.surfaceRaised,
    controlActive: dark ? mix(t.text, t.surface, 0.12) : t.surface,
    controlEdge: t.border,
    statusSuccess: t.success,
    statusWarning: t.warn,
    statusError: t.danger,
    statusInfo: t.info,
    statusSuccessBg: mix(t.success, t.surface, 0.14),
    statusWarningBg: mix(t.warn, t.surface, 0.14),
    statusErrorBg: mix(t.danger, t.surface, 0.14),
    statusInfoBg: mix(t.info, t.surface, 0.14),
    statusSuccessText: t.success,
    statusWarningText: t.warn,
    statusErrorText: t.danger,
    statusInfoText: t.info,
    ...hues(dark ? LEGACY_AGENT_HUES.dark : LEGACY_AGENT_HUES.light),
  };
}

/**
 * The palette of one appearance, optionally adapted for high-contrast controls. A quiet preset (Monochrome, Pure
 * Black, Liquid Glass) swaps in its slate tones: neutral selection, a tonal user bubble, and one focal accent on the primary action, the active tab and what waits on you.
 */
export function paletteFrom(
  t: ThemeTokens,
  scheme: "light" | "dark",
  contrastMode: ThemeContrastMode = "standard",
  preset?: string,
): Palette {
  const base = basePalette(t, scheme, contrastMode);
  const quietId: QuietThemeId | null = quietThemeFor(preset, scheme);
  if (!quietId) return { ...base, ...derivedQuiet(t, scheme === "dark") };
  const q = QUIET_TONES[quietId];
  const high = contrastMode === "high";
  // The warm look keeps nothing of the server's tokens: its raised card, statuses and bubbles are its own too.
  const warm =
    quietId === "warm-morning" || quietId === "warm-evening"
      ? {
          surfaceRaised: q.surfaceL3,
          onStatus: scheme === "dark" ? q.background : q.surface,
          switchThumb: scheme === "dark" ? q.text : q.surface,
          working: q.statusInfo,
          running: q.statusWarning,
          info: q.statusInfo,
          done: q.statusSuccess,
          warning: q.statusWarning,
          danger: q.statusError,
          bubbleTheirs: q.surfaceL2,
          bubbleTheirsEdge: q.borderDefault,
        }
      : {};
  return {
    ...base,
    ...warm,
    // The quiet grounds and three ink tiers (high contrast lifts tertiary to secondary).
    border: high ? q.borderHeavy : q.borderDefault,
    // The earlier accent stays neutral ink; the focal accent carries the hue at its landmarks only.
    accent: q.text,
    onAccent: q.brandFg,
    needsYou: q.focal,
    focal: q.focal,
    focalSoft: q.focalSoft,
    focalText: q.focalText,
    onFocal: q.onFocal,
    toggleOn: q.brand,
    shadow: scheme === "dark" ? "#000000" : "#0F141E",
    background: q.background,
    surface: q.surface,
    text: q.text,
    textSecondary: q.textSecondary,
    textTertiary: high ? q.textSecondary : q.textTertiary,
    accentSoft: q.brandAccentBg,
    primary: q.cta,
    onPrimary: q.ctaFg,
    // Your bubble is the third tonal step; the assistant's, in bubbles, the one tint (light) or its lifted fill (dark).
    bubbleMine: q.surfaceL3,
    bubbleTheirs: scheme === "light" ? q.surfaceL2 : (warm.bubbleTheirs ?? base.bubbleTheirs),
    bubbleTheirsEdge: scheme === "light" ? q.borderHeavy : (warm.bubbleTheirsEdge ?? base.bubbleTheirsEdge),
    onBubbleMine: q.text,
    track: q.controlFill,
    raised: q.controlActive,
    raisedEdge: high ? q.borderHeavy : q.controlEdge,
    outline: high ? q.borderHeavy : q.borderDefault,
    surfaceL1: q.surfaceL1,
    surfaceL2: q.surfaceL2,
    surfaceL3: q.surfaceL3,
    surfaceL4: q.surfaceL4,
    borderLight: q.borderLight,
    borderDefault: high ? q.borderHeavy : q.borderDefault,
    borderHeavy: q.borderHeavy,
    brand: q.cta,
    brandPressed: q.ctaPressed,
    onBrand: q.ctaFg,
    selected: q.brandAccentBg,
    selectedBg: q.selectedBg,
    selectedBorder: q.selectedBorder,
    selectedBar: q.focal,
    insetBg: q.insetBg,
    controlFill: q.controlFill,
    controlActive: q.controlActive,
    controlEdge: q.controlEdge,
    statusSuccess: q.statusSuccess,
    statusWarning: q.statusWarning,
    statusError: q.statusError,
    statusInfo: q.statusInfo,
    statusSuccessBg: q.statusSuccessBg,
    statusWarningBg: q.statusWarningBg,
    statusErrorBg: q.statusErrorBg,
    statusInfoBg: q.statusInfoBg,
    statusSuccessText: q.statusSuccessText,
    statusWarningText: q.statusWarningText,
    statusErrorText: q.statusErrorText,
    statusInfoText: q.statusInfoText,
    ...hues(q.agentHues),
  };
}

function basePalette(t: ThemeTokens, scheme: "light" | "dark", contrastMode: ThemeContrastMode) {
  const dark = scheme === "dark";
  const high = contrastMode === "high";
  return {
    background: t.background,
    surface: t.surface,
    surfaceRaised: t.surfaceRaised,
    border: t.border,
    text: t.text,
    textSecondary: t.muted,
    textTertiary: t.faint,
    accent: t.accent,
    accentSoft: t.accentSoft,
    onAccent: t.onAccent,
    primary: t.accent,
    onPrimary: t.onAccent,
    // The status colours are deep in light (white reads on them) and light in dark (the background reads on them).
    onStatus: dark ? t.background : t.surface,
    switchThumb: dark ? t.text : t.surface,
    needsYou: t.accent,
    working: t.info,
    running: t.warn,
    info: t.info,
    done: t.success,
    warning: t.warn,
    danger: t.danger,
    // Light: the accent itself, as in the reference client. Dark: a bright accent fill with dark text shouts in a long chat, so
    // a calmer one, the accent sunk into the surface; at 35% the light text still reads 4.5:1 on it for any accent.
    bubbleMine: dark ? mix(t.accent, t.surface, 0.35) : t.accent,
    onBubbleMine: dark ? t.text : t.onAccent,
    bubbleTheirs: theirsFill(t, dark),
    bubbleTheirsEdge: theirsEdge(t, dark),
    track: dark ? mix(t.text, t.surface, high ? 0.09 : lifted.track) : t.surfaceRaised,
    raised: dark ? mix(t.text, t.surface, high ? 0.16 : lifted.raised) : t.surface,
    raisedEdge: high ? t.border : dark ? mix(t.text, t.surface, lifted.raisedEdge) : t.border,
    outline: high ? t.border : dark ? mix(t.text, t.surface, lifted.outline) : t.border,
  };
}

/**
 * The assistant's bubble on the chat's background. Light: the surface, a card lighter than the page, where every text
 * colour already reads 4.5:1, its edge the border. Dark: the raised surface, lifted toward the text a step at a time
 * until it stands {@link THEIRS_APART} from the background (a dark card a shade off a dark page doesn't show).
 */
export function theirsFill(t: ThemeTokens, dark: boolean): string {
  if (!dark) return t.surface;
  let fill = t.surfaceRaised;
  for (let share = 0.01; contrast(fill, t.background) < THEIRS_APART && share <= 0.5; share += 0.01) {
    fill = mix(t.text, t.surfaceRaised, share);
  }
  return fill;
}

/**
 * The assistant's bubble edge in light mode: the border itself when the surface or border already stands
 * {@link THEIRS_APART} from the background, otherwise nudged gently toward text so subtle light surfaces keep a visible edge.
 */
export function theirsEdge(t: ThemeTokens, dark: boolean): string {
  if (dark) return t.border;
  if (Math.max(contrast(t.surface, t.background), contrast(t.border, t.background)) >= THEIRS_APART) {
    return t.border;
  }
  let edge = t.border;
  for (let share = 0.01; contrast(edge, t.background) < THEIRS_APART && share <= 0.5; share += 0.01) {
    edge = mix(t.text, t.border, share);
  }
  return edge;
}

/** WCAG 2's contrast ratio of two "#RRGGBB" colours: 1 (the same) to 21 (black on white). */
export function contrast(a: string, b: string): number {
  const luminance = (hex: string) =>
    [1, 3, 5]
      .map((i) => parseInt(hex.slice(i, i + 2), 16) / 255)
      .map((c) => (c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4))
      .reduce((sum, c, i) => sum + c * [0.2126, 0.7152, 0.0722][i]!, 0);
  const [x, y] = [luminance(a), luminance(b)];
  return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05);
}

/** The near-black text and icons take on a light fill, as on the desktop. */
export const ink = "#0B0D10";

/** White or near-black, whichever reads better on `fill`: for text on a coloured fill that isn't the accent (which has its own). */
export function readableOn(fill: string): string {
  return contrast("#FFFFFF", fill) >= contrast(ink, fill) ? "#FFFFFF" : ink;
}

function roundTiesEven(x: number): number {
  const floored = Math.floor(x);
  if (Math.abs(x - floored - 0.5) < 1e-12) return floored % 2 === 0 ? floored : floored + 1;
  return Math.round(x);
}

/** `share` of colour `a` into `b`, both "#RRGGBB", matching server round-ties-even channel mixing. */
export function mix(a: string, b: string, share: number): string {
  const channel = (hex: string, i: number) => parseInt(hex.slice(1 + i * 2, 3 + i * 2), 16);
  return `#${[0, 1, 2]
    .map((i) => roundTiesEven(Math.min(255, Math.max(0, channel(a, i) * share + channel(b, i) * (1 - share)))))
    .map((c) => c.toString(16).toUpperCase().padStart(2, "0"))
    .join("")}`;
}
