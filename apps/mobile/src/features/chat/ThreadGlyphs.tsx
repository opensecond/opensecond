import { useEffect } from "react";
import { StyleSheet, View } from "react-native";
import Animated, {
  Easing,
  cancelAnimation,
  useAnimatedStyle,
  useReducedMotion,
  useSharedValue,
  withRepeat,
  withTiming,
} from "react-native-reanimated";
import Svg, { Circle, Path, Rect } from "react-native-svg";
import type { Theme } from "@/theme/ThemeProvider";
import { useTheme } from "@/theme";
import type { ThreadGroup } from "./roomThreads";

/** A thread's mark at the head of its row, and the row's own column of it. */
export const THREAD_GLYPH = 20;

/** The amber of what waits on you: the sun in the Evening, a deeper amber in the Morning, where the sun is too pale on paper. */
export function waitingAmber(theme: Pick<Theme, "scheme" | "colors" | "warm">): string {
  return theme.scheme === "dark" ? theme.warm.sun : theme.colors.statusWarning;
}

/**
 * The Threads button's glyph: a checklist of two lines, a tick and an open ring. Its status dot takes the place of the
 * first line's dash, so the dot is part of the glyph and never collides with it.
 */
export function ThreadsGlyph({ tone, size = 24 }: { tone: "waiting" | "working" | "idle"; size?: number }) {
  const theme = useTheme();
  const { colors, warm } = theme;
  const ink = { stroke: colors.text, strokeWidth: 1.8, strokeLinecap: "round" as const, strokeLinejoin: "round" as const, fill: "none" };
  return (
    <Svg width={size} height={size} viewBox="0 0 24 24">
      <Path d="M2.8 7.6 L5.3 10 L9.4 4.4" {...ink} />
      <Circle cx={6.1} cy={17.4} r={3} {...ink} />
      <Path d="M13.6 17.4 H21" {...ink} />
      {tone === "idle" ? (
        <Path d="M13.6 7.2 H21" {...ink} />
      ) : (
        <Circle testID={`threads-dot-${tone}`} cx={18.4} cy={6} r={4.4} fill={tone === "waiting" ? waitingAmber(theme) : warm.work} />
      )}
    </Svg>
  );
}

/** Where a thread stands, as a mark: a turning ring, the amber eclipse, a ring of dots, or a tick cut out of a disc. */
export function ThreadGlyph({ group }: { group: ThreadGroup }) {
  const theme = useTheme();
  const { colors, warm } = theme;
  const box = { width: THREAD_GLYPH, height: THREAD_GLYPH, viewBox: "0 0 20 20" };
  if (group === "working") return <Spinner color={warm.work} track={warm.track} />;
  if (group === "waiting") {
    const amber = waitingAmber(theme);
    return (
      <Svg testID="thread-glyph-waiting" {...box}>
        <Circle cx={10} cy={10} r={8.8} stroke={amber} strokeWidth={2} fill="none" />
        <Path d="M10 4.8 A5.2 5.2 0 0 1 10 15.2 Z" fill={amber} />
      </Svg>
    );
  }
  if (group === "resolved") {
    return (
      <Svg testID="thread-glyph-resolved" {...box}>
        <Circle cx={10} cy={10} r={9} fill={colors.textTertiary} />
        <Path
          d="M6.3 10.3 L8.8 12.8 L13.8 7.4"
          stroke={colors.background}
          strokeWidth={2}
          strokeLinecap="round"
          strokeLinejoin="round"
          fill="none"
        />
      </Svg>
    );
  }
  if (group === "paused") {
    return (
      <Svg testID="thread-glyph-paused" {...box}>
        {DOTS.map(([x, y]) => (
          <Circle key={`${x},${y}`} cx={x} cy={y} r={1.3} fill={colors.textTertiary} />
        ))}
        <Path d="M8.2 7.2 V12.8 M11.8 7.2 V12.8" stroke={colors.textTertiary} strokeWidth={1.7} strokeLinecap="round" fill="none" />
      </Svg>
    );
  }
  return (
    <Svg testID="thread-glyph-idle" {...box}>
      {DOTS.map(([x, y]) => (
        <Circle key={`${x},${y}`} cx={x} cy={y} r={1.3} fill={colors.textTertiary} />
      ))}
    </Svg>
  );
}

/** Eight dots around the ring's own circle. */
const DOTS: readonly (readonly [number, number])[] = Array.from({ length: 8 }, (_, i) => {
  const a = (i * Math.PI) / 4;
  return [Number((10 + 8.5 * Math.cos(a)).toFixed(2)), Number((10 + 8.5 * Math.sin(a)).toFixed(2))] as const;
});

/** A ring with a turning arc; still under Reduce Motion. */
function Spinner({ color, track }: { color: string; track: string }) {
  const reduced = useReducedMotion();
  const turn = useSharedValue(0);
  useEffect(() => {
    if (reduced) return undefined;
    turn.value = withRepeat(withTiming(360, { duration: 1400, easing: Easing.linear }), -1);
    return () => cancelAnimation(turn);
  }, [reduced, turn]);
  const spin = useAnimatedStyle(() => ({ transform: [{ rotate: `${turn.value}deg` }] }));
  return (
    <View testID="thread-glyph-working" style={styles.glyph}>
      <Animated.View style={[styles.glyph, spin]}>
        <Svg width={THREAD_GLYPH} height={THREAD_GLYPH} viewBox="0 0 20 20">
          <Circle cx={10} cy={10} r={8.8} stroke={track} strokeWidth={2.2} fill="none" />
          <Path d="M10 1.2 A8.8 8.8 0 0 1 17.62 14.4" stroke={color} strokeWidth={2.2} strokeLinecap="round" fill="none" />
        </Svg>
      </Animated.View>
    </View>
  );
}

/** Two sheets, one over the other: what a thread produced. The one in front is filled with its ground, hiding the other's edge. */
export function ArtifactGlyph({ color, ground, size = 16 }: { color: string; ground: string; size?: number }) {
  return (
    <Svg width={size} height={size} viewBox="0 0 16 16">
      <Rect x={6.6} y={1.6} width={7.4} height={10} rx={1.8} stroke={color} strokeWidth={1.4} fill="none" transform="rotate(6 10.3 6.6)" />
      <Rect x={2} y={4.2} width={7.4} height={10} rx={1.8} stroke={color} strokeWidth={1.4} fill={ground} transform="rotate(-5 5.7 9.2)" />
    </Svg>
  );
}

const styles = StyleSheet.create({ glyph: { width: THREAD_GLYPH, height: THREAD_GLYPH } });
