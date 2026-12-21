import type { Palette } from "@/theme/colors";
import type { WarmChrome } from "@/theme/warm";
import type { radius as tokensRadius, spacing as tokensSpacing } from "@/theme/tokens";

/** Gap between the bottom dock's top edge and the scroll-to-bottom button. */
export const SCROLL_TO_BOTTOM_GAP = 12;

export interface OpaqueDockSurfaceStyle {
  backgroundColor: string;
  borderColor: string;
  borderWidth: number;
  borderRadius: number;
  paddingHorizontal: number;
  paddingVertical: number;
}

/** What the composer's round button is doing: something to send, busy (it stops the answer, or files go up), or at rest. */
export type SendButtonState = "send" | "busy" | "rest";

export interface SendButtonTone {
  fill: string;
  pressedFill: string;
  edge: string;
  glyph: string;
}

/**
 * The round button's colours. The sun means there is something to send, solid ink that a tap stops the answer; with
 * nothing to send it is a quiet, edged disc whose arrow still reads, so an empty box never looks ready to go.
 */
export function sendButtonTone(
  state: SendButtonState,
  colors: Pick<Palette, "primary" | "onPrimary" | "surfaceL4" | "borderHeavy" | "textSecondary">,
  warm: Pick<WarmChrome, "sun" | "sunPressed" | "sunInk">,
): SendButtonTone {
  if (state === "send") return { fill: warm.sun, pressedFill: warm.sunPressed, edge: warm.sun, glyph: warm.sunInk };
  if (state === "busy") return { fill: colors.primary, pressedFill: colors.primary, edge: colors.primary, glyph: colors.onPrimary };
  return { fill: colors.surfaceL4, pressedFill: colors.surfaceL4, edge: colors.borderHeavy, glyph: colors.textSecondary };
}

/** The composer capsule's corner: the house composer radius (28 in the balanced shape). */
export function composerFieldRadius(radius: Pick<typeof tokensRadius, "composer">): number {
  return radius.composer;
}

/** True when a theme color is an opaque 6-digit hex fill (no alpha or transparency). */
export function isOpaqueHexColor(value: string | undefined): boolean {
  return /^#[0-9A-Fa-f]{6}$/.test(value ?? "");
}

export type QuoteCardVariant = "composer" | "user-bubble" | "assistant";

export interface QuoteCardSurfaceStyle {
  backgroundColor: string;
  borderColor: string;
  borderWidth: number;
  borderRadius: number;
  pillBackgroundColor: string;
  barColor: string;
  textColor: string;
}

/** Compact horizontal quote card surface matching composer and message bubble themes with readable AA contrast. */
export function quoteCardSurfaceStyle(
  colors: Pick<Palette, "surface" | "surfaceRaised" | "border" | "textSecondary" | "track" | "outline">,
  radius: Pick<typeof tokensRadius, "md">,
  variant: QuoteCardVariant,
): QuoteCardSurfaceStyle {
  const isAssistant = variant === "assistant";
  return {
    backgroundColor: isAssistant ? colors.surfaceRaised : colors.surface,
    borderColor: colors.border,
    borderWidth: 1,
    borderRadius: radius.md,
    pillBackgroundColor: isAssistant ? colors.surface : colors.track,
    barColor: colors.outline,
    textColor: colors.textSecondary,
  };
}

/** Opaque card surface for the reply quote preview floating above the composer. */
export function replyBarSurfaceStyle(
  colors: Pick<Palette, "surfaceRaised" | "border">,
  radius: Pick<typeof tokensRadius, "composer">,
  spacing: Pick<typeof tokensSpacing, "sm" | "md">,
  borderWidth = 1,
): OpaqueDockSurfaceStyle {
  return {
    backgroundColor: colors.surfaceRaised,
    borderColor: colors.border,
    borderWidth,
    borderRadius: composerFieldRadius(radius),
    paddingHorizontal: spacing.md,
    paddingVertical: spacing.sm + 2,
  };
}

/** Opaque tray surface for pending attachment thumbnails floating above the composer. */
export function uploadStripSurfaceStyle(
  colors: Pick<Palette, "surfaceRaised" | "border">,
  radius: Pick<typeof tokensRadius, "lg">,
  spacing: Pick<typeof tokensSpacing, "sm">,
  borderWidth = 1,
): OpaqueDockSurfaceStyle {
  return {
    backgroundColor: colors.surfaceRaised,
    borderColor: colors.border,
    borderWidth,
    borderRadius: radius.lg,
    paddingHorizontal: spacing.sm,
    paddingVertical: spacing.sm,
  };
}

/** Opaque banner surface for dictation or upload errors floating above the composer. */
export function errorBannerSurfaceStyle(
  colors: Pick<Palette, "surfaceRaised" | "danger">,
  radius: Pick<typeof tokensRadius, "md">,
  spacing: Pick<typeof tokensSpacing, "sm" | "md">,
  borderWidth = 1,
): OpaqueDockSurfaceStyle {
  return {
    backgroundColor: colors.surfaceRaised,
    borderColor: colors.danger,
    borderWidth,
    borderRadius: radius.md,
    paddingHorizontal: spacing.md,
    paddingVertical: spacing.sm,
  };
}

/** Cumulative bottom inset for the message list and the scroll-to-bottom button above the dock. */
export function computeChatBottomInset({ barsBottom, dockHeight }: { barsBottom: number; dockHeight: number }): {
  bottomInset: number;
  scrollButtonBottom: number;
} {
  const safeBars = Math.max(0, barsBottom);
  const safeDock = Math.max(0, Math.ceil(dockHeight));
  const bottomInset = safeBars + safeDock;
  return {
    bottomInset,
    scrollButtonBottom: bottomInset + SCROLL_TO_BOTTOM_GAP,
  };
}
