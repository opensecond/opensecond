import { Easing, FadeIn, withTiming } from "react-native-reanimated";

/**
 * Shared Warm motion tokens matching Desktop CSS (`--motion-*`, `--ease-*`).
 * All durations are in milliseconds.
 */
export const MOTION = {
  instant: 90,
  fast: 140,
  base: 180,
  settle: 210,
  sheet: 260,
  ambientTyping: 1200,
  ambientBreathe: 2400,
  typingStagger: 140,
  reducedFade: 120,
} as const;

export const SPRING_PRESS = { damping: 24, stiffness: 420, mass: 0.7 } as const;
export const SPRING_SETTLE = { damping: 22, stiffness: 260, mass: 0.9 } as const;
export const SPRING_SHEET = { damping: 26, stiffness: 280, mass: 0.95 } as const;

function safeBezier(x1: number, y1: number, x2: number, y2: number) {
  return typeof Easing?.bezier === "function" ? Easing.bezier(x1, y1, x2, y2) : undefined;
}

export const EASE_OUT = safeBezier(0.22, 1, 0.36, 1);
export const EASE_IN = safeBezier(0.4, 0, 1, 1);
export const EASE_IN_OUT = safeBezier(0.4, 0, 0.2, 1);

/**
 * Explicit upward-rise entering animation for messages rising from the composer/typing bubble:
 * `opacity 0 → 1`, `translateY +6 → 0`, `durationMs` using `--ease-out` (or `120ms` opacity-only under Reduced Motion).
 */
export function makeUpwardSettle(durationMs: number, reduced: boolean) {
  if (reduced) {
    return typeof FadeIn?.duration === "function" ? FadeIn.duration(MOTION.reducedFade) : undefined;
  }
  if (typeof withTiming !== "function") return undefined;
  const cfg = EASE_OUT ? { duration: durationMs, easing: EASE_OUT } : { duration: durationMs };
  return () => {
    "worklet";
    return {
      initialValues: {
        opacity: 0,
        transform: [{ translateY: 6 }],
      },
      animations: {
        opacity: withTiming(1, cfg),
        transform: [{ translateY: withTiming(0, cfg) }],
      },
    };
  };
}
