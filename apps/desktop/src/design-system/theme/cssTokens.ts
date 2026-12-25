import { ROOM_ICON_PALETTE } from "./brandColors.ts";
import { GOAL_COLORS } from "./builtIn.ts";
import { PALETTES } from "./palette.ts";
import type { ChatStyle, ContrastMode, Density, Radius } from "./types.ts";

export type ColorScheme = "light" | "dark";

export type CssTokenMap = Record<`--eh-${string}`, string>;

export interface AppearanceCssOptions {
  density?: Density;
  radius?: Radius;
  contrast?: ContrastMode;
  chatStyle?: ChatStyle;
}

/** Corner scale. `balanced` is the canvas: 8 small, 12 fields and menus, 18 cards and bubbles, 20 composer. */
const RADIUS_SCALE: Record<Radius, { sm: string; md: string; lg: string; bubble: string; composer: string; row: string }> = {
  sharp: { sm: "4px", md: "6px", lg: "8px", bubble: "10px", composer: "12px", row: "6px" },
  balanced: { sm: "8px", md: "12px", lg: "18px", bubble: "18px", composer: "20px", row: "8px" },
  rounded: { sm: "10px", md: "14px", lg: "22px", bubble: "24px", composer: "28px", row: "12px" },
};

const DENSITY_SCALE: Record<
  Density,
  { fontSize: string; lineHeight: string; smH: string; mdH: string; lgH: string; cardPad: string; msgGap: string }
> = {
  compact: { fontSize: "13px", lineHeight: "1.42", smH: "26px", mdH: "30px", lgH: "34px", cardPad: "11px", msgGap: "4px" },
  comfortable: { fontSize: "14px", lineHeight: "1.5", smH: "28px", mdH: "32px", lgH: "36px", cardPad: "14px", msgGap: "8px" },
  spacious: { fontSize: "14px", lineHeight: "1.6", smH: "32px", mdH: "36px", lgH: "40px", cardPad: "18px", msgGap: "12px" },
};

const AGENT_HUES = {
  light: ["hsl(330 60% 58%)", "hsl(30 80% 55%)", "hsl(160 45% 42%)", "hsl(265 55% 60%)", "hsl(10 75% 58%)", "hsl(200 65% 48%)"],
  dark: ["hsl(330 70% 70%)", "hsl(32 85% 62%)", "hsl(160 50% 55%)", "hsl(265 60% 70%)", "hsl(10 80% 65%)", "hsl(200 70% 60%)"],
} as const;

/** Maps the canvas palette and the appearance options into the app's `--eh-*` CSS custom properties. */
export function tokensToCssVars(scheme: ColorScheme, options?: AppearanceCssOptions): CssTokenMap {
  const dark = scheme === "dark";
  const p = PALETTES[scheme];
  const high = (options?.contrast ?? "standard") === "high";
  const r = RADIUS_SCALE[options?.radius ?? "balanced"];
  const d = DENSITY_SCALE[options?.density ?? "comfortable"];
  const goals = dark ? GOAL_COLORS.dark : GOAL_COLORS.light;
  // Shadows are warm in the Morning (a brown cast, never grey) and deep in the Evening.
  const shade = dark ? "rgba(0, 0, 0, 0.5)" : "rgba(60, 40, 10, 0.08)";

  return {
    // Grounds
    "--eh-bg": p.bgPrimary,
    "--eh-sidebar-bg": p.desktopSidebar,
    "--eh-card-bg": p.desktopRaised,
    "--eh-surface-raised": p.bgTertiary,
    "--eh-surface-popover": p.popoverBg,
    "--eh-inset-bg": p.insetBg,
    "--eh-input-bg": p.inputBg,
    "--eh-overlay": p.bgScrim,
    // Ink: high contrast lifts the faint tier to muted.
    "--eh-text": p.textPrimary,
    "--eh-text-muted": p.textSecondary,
    "--eh-text-faint": high ? p.textSecondary : p.textTertiary,
    // Hairlines: high contrast steps each one up.
    "--eh-border-subtle": high ? p.borderDefault : p.borderLight,
    "--eh-border": high ? p.borderHeavy : p.borderDefault,
    "--eh-border-heavy": p.borderHeavy,
    // The primary action is ink.
    "--eh-cta": p.cta,
    "--eh-cta-hover": p.ctaHover,
    "--eh-cta-fg": p.ctaFg,
    // Interaction: selection and focus are the ink itself, never a hue.
    "--eh-hover": p.navHover,
    "--eh-nav-hover": p.navHover,
    "--eh-pressed": p.surfaceL4,
    "--eh-selected-bg": p.selectedBg,
    "--eh-focus-ring": p.textPrimary,
    "--eh-selection": p.borderHeavy,
    "--eh-control-fill": p.controlFill,
    "--eh-control-fill-hover": p.controlFillHover,
    "--eh-control-active": p.controlActive,
    "--eh-control-edge": p.controlEdge,
    "--eh-control-off": p.controlOff,
    "--eh-switch-thumb": dark ? p.textPrimary : p.surfaceL1,
    // The sun: "yes", the primary approval, and the warm dot on whatever waits for you. Never decoration.
    "--eh-sun": p.sun,
    "--eh-sun-hover": p.sunHover,
    "--eh-sun-ink": p.sunInk,
    "--eh-sun-soft": p.sunSoft,
    "--eh-sun-text": p.sunText,
    "--eh-ring-needs": p.ringNeeds,
    // The cast's tiles: a wash of each teammate's colour on white by day, a faint warm tile by night.
    "--eh-cast-tint": dark ? "0%" : "20%",
    "--eh-cast-tile": dark ? "rgba(255, 248, 238, 0.07)" : "#FFFFFF",
    "--eh-tile": dark ? "rgba(255, 248, 238, 0.07)" : p.surfaceL4,
    // Status
    "--eh-success": p.statusSuccess,
    "--eh-success-soft": p.statusSuccessBg,
    "--eh-success-text": p.statusSuccessText,
    "--eh-warn": p.statusWarning,
    "--eh-warn-soft": p.statusWarningBg,
    "--eh-warn-text": p.statusWarningText,
    "--eh-danger": p.statusError,
    "--eh-danger-soft": p.statusErrorBg,
    "--eh-danger-text": p.statusErrorText,
    "--eh-info": p.textSecondary,
    "--eh-info-soft": p.selectedBg,
    "--eh-info-text": p.textSecondary,
    "--eh-on-status": p.bgPrimary,
    // Chat
    "--eh-bubble-mine": p.surfaceL3,
    "--eh-bubble-mine-edge": p.borderLight,
    "--eh-bubble-theirs": p.surfaceL1,
    "--eh-bubble-theirs-edge": p.borderLight,
    "--eh-composer-bg": p.surfaceL2,
    "--eh-composer-border": p.borderDefault,
    "--eh-quote-card-bg": p.insetBg,
    "--eh-quote-bubble-bg": p.desktopRaised,
    "--eh-quote-surface-bg": p.insetBg,
    "--eh-quote-pill-bg": p.bgTertiary,
    "--eh-quote-bar": p.borderHeavy,
    // Agent identity dots: like avatars, content colour that tells agents apart, never UI chrome.
    ...Object.fromEntries((dark ? AGENT_HUES.dark : AGENT_HUES.light).map((c, i) => [`--eh-agent-hue-${i + 1}`, c])),
    "--eh-scrollbar-thumb": p.borderDefault,
    "--eh-scrollbar-thumb-hover": p.borderHeavy,
    // Elevation: flat, neutral lifts.
    "--eh-inner-highlight": "transparent",
    "--eh-shadow-xs": `0 1px 2px ${shade}`,
    "--eh-shadow-sm": `0 1px 3px ${shade}`,
    "--eh-shadow-md": `0 8px 24px -8px ${shade}`,
    "--eh-shadow-lg": `0 24px 56px -16px ${dark ? "rgba(0, 0, 0, 0.7)" : "rgba(60, 40, 10, 0.18)"}`,
    // W1's lift under cards and the composer: a hairline shadow and a long soft one.
    "--eh-shadow-lift": dark
      ? "0 1px 2px rgba(0, 0, 0, 0.3), 0 18px 40px -20px rgba(0, 0, 0, 0.7)"
      : "0 1px 2px rgba(60, 40, 10, 0.05), 0 14px 34px -22px rgba(60, 40, 10, 0.32)",
    "--eh-shadow-inset": "none",
    // Shape and density
    "--eh-radius-sm": r.sm,
    "--eh-radius-md": r.md,
    "--eh-radius-lg": r.lg,
    "--eh-radius-bubble": r.bubble,
    "--eh-radius-field": r.md,
    "--eh-radius-card": r.lg,
    "--eh-radius-composer": r.composer,
    "--eh-radius-row": r.row,
    "--eh-radius-pill": "9999px",
    "--eh-font-size-base": d.fontSize,
    "--eh-line-height-base": d.lineHeight,
    "--eh-control-h-sm": d.smH,
    "--eh-control-h-md": d.mdH,
    "--eh-control-h-lg": d.lgH,
    "--eh-card-pad": d.cardPad,
    "--eh-msg-gap": d.msgGap,
    // Content colours people pick (goals, channel icons), not theme.
    ...Object.fromEntries(goals.map((c, i) => [`--eh-goal-${i + 1}`, c])),
    ...Object.fromEntries(ROOM_ICON_PALETTE.map((c) => [`--eh-room-${c.id}`, dark ? c.bright : c.deep])),
  };
}
