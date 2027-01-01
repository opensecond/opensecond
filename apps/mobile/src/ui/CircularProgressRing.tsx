import { useEffect, useState } from "react";
import { AccessibilityInfo, Animated, View } from "react-native";
import Svg, { Circle, Path } from "react-native-svg";
import { inBackground } from "@/log";
import { useTheme } from "@/theme";

export type RingState = "running" | "waiting" | "done" | "idle";

export interface CircularProgressRingProps {
  done: number;
  total: number;
  state: RingState;
  /** Its width and height. */
  size?: number;
  /** Words for screen readers; "3 of 5 steps" by default. */
  accessibilityLabel?: string;
}

/** The ring's fill: done of total, at least a sliver while running so it never looks stopped; waiting shows only real progress. */
export function ringFraction(done: number, total: number, state: RingState): number {
  if (state === "done") return 1;
  const f = total > 0 ? Math.min(1, Math.max(0, done / total)) : 0;
  return state === "running" ? Math.max(f, 0.12) : f;
}

/**
 * A small Live Activity ring: an arc of the steps done (a sliver at least while it's alive), in the focal colour while
 * it runs (breathing gently unless motion is reduced), amber while it waits on you, and a check once it's done.
 */
export function CircularProgressRing({ done, total, state, size = 18, accessibilityLabel }: CircularProgressRingProps) {
  const { colors } = useTheme();
  const [pulse] = useState(() => new Animated.Value(1));
  useEffect(() => {
    if (state !== "running") return undefined;
    let loop: Animated.CompositeAnimation | null = null;
    inBackground(
      AccessibilityInfo.isReduceMotionEnabled().then((still) => {
        if (still) return;
        loop = Animated.loop(
          Animated.sequence([
            Animated.timing(pulse, { toValue: 0.55, duration: 1100, useNativeDriver: true }),
            Animated.timing(pulse, { toValue: 1, duration: 1100, useNativeDriver: true }),
          ]),
        );
        loop.start();
      }),
      "CircularProgressRing: reduce motion",
    );
    return () => loop?.stop();
  }, [pulse, state]);

  const stroke = Math.max(2, Math.round(size / 9));
  const r = (size - stroke) / 2;
  const c = 2 * Math.PI * r;
  const fraction = ringFraction(done, total, state);
  const color = state === "waiting" ? colors.statusWarning : state === "idle" ? colors.textTertiary : colors.focal;
  const label =
    accessibilityLabel ??
    (total > 0
      ? `${Math.min(done, total)} of ${total} steps`
      : state === "done"
        ? "Done"
        : state === "waiting"
          ? "Waiting on you"
          : state === "idle"
            ? "Not started"
            : "Working");
  const check = size * 0.28;
  const dotR = Math.max(2.5, size * 0.18);
  const waitingRing = state === "waiting" && fraction === 0;
  const mid = size / 2;
  const arc = (
    <Svg width={size} height={size}>
      <Circle
        testID="progress-ring-arc"
        cx={mid}
        cy={mid}
        r={r}
        stroke={color}
        strokeWidth={stroke}
        fill="none"
        strokeLinecap="round"
        strokeDasharray={`${c} ${c}`}
        strokeDashoffset={c * (1 - fraction)}
        transform={`rotate(-90 ${mid} ${mid})`}
      />
    </Svg>
  );
  return (
    <View accessible accessibilityRole="progressbar" accessibilityLabel={label} style={{ width: size, height: size }}>
      <Svg width={size} height={size} testID="progress-ring" data-state={state} data-fraction={fraction.toFixed(2)}>
        <Circle
          cx={mid}
          cy={mid}
          r={r}
          stroke={waitingRing ? color : colors.borderDefault}
          strokeOpacity={waitingRing ? 0.55 : 1}
          strokeWidth={stroke}
          fill={state === "waiting" ? (colors.statusWarningBg ?? "none") : "none"}
        />
        {state === "waiting" ? <Circle testID="progress-ring-waiting" cx={mid} cy={mid} r={dotR} fill={color} /> : null}
        {state === "done" ? (
          <>
            <Circle cx={mid} cy={mid} r={r} stroke={color} strokeWidth={stroke} fill="none" />
            <Path
              testID="progress-ring-check"
              d={`M ${mid - check} ${mid} L ${mid - check * 0.25} ${mid + check * 0.7} L ${mid + check} ${mid - check * 0.6}`}
              stroke={color}
              strokeWidth={stroke}
              strokeLinecap="round"
              strokeLinejoin="round"
              fill="none"
            />
          </>
        ) : null}
      </Svg>
      {state !== "done" && fraction > 0 ? (
        state === "running" ? (
          <Animated.View style={{ position: "absolute", width: size, height: size, opacity: pulse }}>{arc}</Animated.View>
        ) : (
          <View style={{ position: "absolute", width: size, height: size }}>{arc}</View>
        )
      ) : null}
    </View>
  );
}
