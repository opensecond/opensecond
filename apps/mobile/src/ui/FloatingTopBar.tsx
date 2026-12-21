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
  testID?: string;
}

/** How far a page's content starts below the top of the screen, under a floating top bar: the safe area, the bar, a gap. */
export function floatingTopInset(top: number, circle = 44): number {
  return top + 4 + circle + 12;
}

/**
 * iOS 26's floating top bar: no bar at all, just glass circles at the edges and a title capsule in the middle, over a
 * soft veil of the page's own ground so what scrolls under them fades instead of colliding with them.
 */
export function FloatingTopBar({ left, center, right, ground, testID }: FloatingTopBarProps) {
  const { colors, warm, spacing } = useTheme();
  const insets = useSafeAreaInsets();
  const bg = ground ?? colors.background;
  const veil = floatingTopInset(insets.top, warm.circle) + 8;
  return (
    <View testID={testID} pointerEvents="box-none" style={[styles.wrap, { height: veil }]}>
      <View pointerEvents="none" style={StyleSheet.absoluteFill}>
        <Svg width="100%" height="100%">
          <Defs>
            <LinearGradient id="top-veil" x1="0" y1="0" x2="0" y2="1">
              <Stop offset="0.08" stopColor={bg} stopOpacity={1} />
              <Stop offset="0.46" stopColor={bg} stopOpacity={0.78} />
              <Stop offset="1" stopColor={bg} stopOpacity={0} />
            </LinearGradient>
          </Defs>
          <Rect width="100%" height="100%" fill="url(#top-veil)" />
        </Svg>
      </View>
      <View
        pointerEvents="box-none"
        style={[styles.row, { top: insets.top + 4, height: warm.circle, left: spacing.lg, right: spacing.lg }]}
      >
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
