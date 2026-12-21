import type { ReactNode } from "react";
import { StyleSheet, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import Svg, { Defs, LinearGradient, Rect, Stop } from "react-native-svg";
import { useTheme } from "@/theme";

export interface FloatingTopBarProps {
  /** The circle (or picture) at the left edge: back, or your profile. */
  left?: ReactNode;
  /** The title capsule in the middle. */
  center?: ReactNode;
  /** The circle (or switch) at the right edge. */
  right?: ReactNode;
  /** The ground the veil fades from (the page's background). */
  ground?: string;
  /** The safe area above the bar, where the page's own isn't the screen's (a page sheet starts below the status bar). */
  insetTop?: number;
  /** How far under the bar the page pins more of its own (the chat's status pills): the veil holds behind them too. */
  below?: number;
  testID?: string;
}

/** Where a floating top bar ends: the safe area, then its circles. */
export function floatingBarBottom(top: number, circle = 44): number {
  return top + 4 + circle;
}

/** How far a page's content starts below the top of the screen, under a floating top bar: the bar, then a gap. */
export function floatingTopInset(top: number, circle = 44): number {
  return floatingBarBottom(top, circle) + 16;
}

/** How far the veil takes to fade out, below the last thing that floats. */
export const VEIL_FADE = 20;
/** What the veil still hides at the foot of the floating pieces: enough that no word reads through the gaps between them. */
const VEIL_HOLD = 0.94;

export interface TopVeil {
  height: number;
  stops: readonly { offset: number; opacity: number }[];
}

/**
 * The veil under a floating top bar: solid behind the status bar, held behind the bar's pills, then gone within a short
 * fade, so a page at rest starts clear of it and a scrolled one melts into it. Where the page pins more `below` the pills
 * it is solid down to the last of them, so no line of the page shows between or beside those bars.
 */
export function topVeil(top: number, circle = 44, below = 0): TopVeil {
  const pinned = Math.max(0, below);
  const foot = floatingBarBottom(top, circle) + pinned;
  const height = foot + VEIL_FADE;
  return {
    height,
    stops: [
      ...(pinned > 0
        ? [{ offset: foot / height, opacity: 1 }]
        : [
            { offset: top / height, opacity: 1 },
            { offset: foot / height, opacity: VEIL_HOLD },
          ]),
      { offset: (foot + VEIL_FADE * 0.35) / height, opacity: 0.62 },
      { offset: (foot + VEIL_FADE * 0.7) / height, opacity: 0.18 },
      { offset: 1, opacity: 0 },
    ],
  };
}

/**
 * iOS 26's floating top bar: no bar at all, just glass circles at the edges and a title capsule in the middle, over a
 * soft veil of the page's own ground so what scrolls under them fades instead of colliding with them.
 */
export function FloatingTopBar({ left, center, right, ground, insetTop, below = 0, testID }: FloatingTopBarProps) {
  const { colors, warm, spacing } = useTheme();
  const insets = useSafeAreaInsets();
  const bg = ground ?? colors.background;
  const top = insetTop ?? insets.top;
  const veil = topVeil(top, warm.circle, below);
  return (
    <View testID={testID} pointerEvents="box-none" style={[styles.wrap, { height: veil.height }]}>
      <View pointerEvents="none" style={StyleSheet.absoluteFill}>
        <Svg width="100%" height="100%">
          <Defs>
            <LinearGradient id="top-veil" x1="0" y1="0" x2="0" y2="1">
              {veil.stops.map((stop) => (
                <Stop key={stop.offset} offset={stop.offset} stopColor={bg} stopOpacity={stop.opacity} />
              ))}
            </LinearGradient>
          </Defs>
          <Rect width="100%" height="100%" fill="url(#top-veil)" />
        </Svg>
      </View>
      <View pointerEvents="box-none" style={[styles.row, { top: top + 4, height: warm.circle, left: spacing.lg, right: spacing.lg }]}>
        <View style={styles.edge}>{left}</View>
        <View pointerEvents="box-none" style={styles.center}>
          {center}
        </View>
        <View style={[styles.edge, styles.right]}>{right}</View>
      </View>
    </View>
  );
}

const styles = StyleSheet.create({
  wrap: { position: "absolute", top: 0, left: 0, right: 0, zIndex: 30 },
  row: { position: "absolute", flexDirection: "row", alignItems: "center", justifyContent: "space-between" },
  edge: { minWidth: 44, zIndex: 2 },
  right: { alignItems: "flex-end" },
  center: { position: "absolute", left: 0, right: 0, top: 0, bottom: 0, alignItems: "center", justifyContent: "center" },
});
