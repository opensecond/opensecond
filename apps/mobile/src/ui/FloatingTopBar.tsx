import { useState, type ReactNode } from "react";
import { StyleSheet, View, type LayoutChangeEvent } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import Svg, { Defs, LinearGradient, Rect, Stop } from "react-native-svg";
import { useTheme } from "@/theme";

export interface FloatingTopBarProps {
  /** The circle (or picture) at the left edge: back, or your profile. */
  left?: ReactNode;
  /** The title capsule in the middle: centred on the screen while it fits, and never wider than the edges leave it. */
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

/** The air kept between the title and what is at each edge. */
export const EDGE_GAP = 8;

/**
 * The padding that centres the title on the screen in the room the edges leave it: the narrower edge's side takes up the
 * difference. A title too wide for that gets the whole room instead, off-centre but whole. Either way it stays in the
 * room, so it can't reach an edge; widths not measured yet (null) only leave it centred in the room.
 */
export function titleCentering(widths: { row: number | null; left: number | null; right: number | null; title: number | null }): {
  paddingLeft: number;
  paddingRight: number;
} {
  const { row, left, right, title } = widths;
  const none = { paddingLeft: 0, paddingRight: 0 };
  if (row === null || left === null || right === null || title === null) return none;
  // Less a point: a title cut to fit exactly is measured rounded to the pixel, and it is the cut one that needs the room.
  if (title > row - 2 * (Math.max(left, right) + EDGE_GAP) - 1) return none;
  return { paddingLeft: Math.max(0, right - left), paddingRight: Math.max(0, left - right) };
}

/** A view's laid-out width, null until it is measured. */
function useWidth(): [number | null, (e: LayoutChangeEvent) => void] {
  const [width, setWidth] = useState<number | null>(null);
  return [width, (e) => setWidth(e.nativeEvent.layout.width)];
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
  const [row, onRow] = useWidth();
  const [leftWidth, onLeft] = useWidth();
  const [rightWidth, onRight] = useWidth();
  const [titleWidth, onTitle] = useWidth();
  const centering = titleCentering({ row, left: leftWidth, right: rightWidth, title: titleWidth });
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
      <View
        testID="top-bar-row"
        onLayout={onRow}
        pointerEvents="box-none"
        style={[styles.row, { top: top + 4, height: warm.circle, left: spacing.lg, right: spacing.lg }]}
      >
        <View testID="top-bar-left" onLayout={onLeft} style={styles.edge}>
          {left}
        </View>
        <View testID="top-bar-center" pointerEvents="box-none" style={[styles.center, centering]}>
          <View testID="top-bar-title" onLayout={onTitle} pointerEvents="box-none" style={styles.title}>
            {center}
          </View>
        </View>
        <View testID="top-bar-right" onLayout={onRight} style={[styles.edge, styles.right]}>
          {right}
        </View>
      </View>
    </View>
  );
}

const styles = StyleSheet.create({
  wrap: { position: "absolute", top: 0, left: 0, right: 0, zIndex: 30 },
  // The three sit side by side: the edges keep their own width and the title has what is left, so none can cover another.
  row: { position: "absolute", flexDirection: "row", alignItems: "center" },
  edge: { minWidth: 44, flexShrink: 0 },
  right: { alignItems: "flex-end" },
  center: { flex: 1, minWidth: 0, marginHorizontal: EDGE_GAP, alignItems: "center", justifyContent: "center" },
  title: { maxWidth: "100%" },
});
