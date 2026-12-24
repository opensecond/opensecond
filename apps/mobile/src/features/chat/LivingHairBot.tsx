import { useEffect, useId, useRef, useState } from "react";
import { StyleSheet, View } from "react-native";
import Animated, {
  Easing,
  cancelAnimation,
  useAnimatedStyle,
  useReducedMotion,
  useSharedValue,
  withDelay,
  withRepeat,
  withSequence,
  withTiming,
} from "react-native-reanimated";
import Svg, { Circle, Defs, Ellipse, G, LinearGradient, Path, RadialGradient, Stop } from "react-native-svg";
import {
  BOT_BODY_GRADIENT_GEOMETRY,
  BOT_BODY_RADIUS,
  BOT_CAST,
  BOT_FACE_INK,
  BOT_FACE_SPARK,
  BOT_VIEW_BOX,
  botGradients,
  resolveBotIcon,
  type BotHairstyleCode,
} from "@opensecond/bot-icons";
import { useTheme, type CastRole } from "@/theme";

export interface LivingHairBotProps {
  role: CastRole;
  hairstyle?: BotHairstyleCode;
  name: string;
  /** SVG character size in points (38 for 1–2 waiting bots, 36 for 3). */
  size?: number;
  /** Orb frame size in points (42 for 1–2 waiting bots, 40 for 3). */
  orbSize?: number;
  /** Index in the waiting cast for staggered float, hair sway, blink, and gaze timing. */
  index?: number;
  /** Switches to happy `^ ^` eyes and triggers the 360ms micro-hop when the reply arrives. */
  happy?: boolean;
  /** Renders the ambient radial halo + 1px role-tinted ring behind the character. */
  showAura?: boolean;
  testID?: string;
}

const FLOAT_PERIODS = [3200, 3500, 3800] as const;
const FLOAT_DELAYS = [0, 1100, 2200] as const;
const SWAY_PERIODS = [3600, 4000, 3300] as const;
const SWAY_DELAYS = [0, 1100, 2000] as const;

const GAZE_POOLS: Readonly<Record<"lead" | "coder" | "scout", readonly (readonly [number, number])[]>> = {
  lead: [
    [2.4, -2.2],
    [0.5, -1.2],
    [-1.2, -0.6],
    [2.1, -1.8],
  ],
  coder: [
    [-1.8, -1.6],
    [1.8, -2.2],
    [0, -1.0],
    [2.2, -1.8],
  ],
  scout: [
    [1.6, -2.0],
    [-1.5, -1.4],
    [0.6, -0.6],
    [-0.6, -2.2],
  ],
};

function sanitizeId(raw: string): string {
  return raw.replace(/[^a-zA-Z0-9_-]/g, "") || "lhb";
}

function hexToRgba(hex: string, alpha: number): string {
  const clean = hex.replace("#", "");
  const r = Number.parseInt(clean.slice(0, 2), 16) || 0;
  const g = Number.parseInt(clean.slice(2, 4), 16) || 0;
  const b = Number.parseInt(clean.slice(4, 6), 16) || 0;
  return `rgba(${r}, ${g}, ${b}, ${alpha})`;
}

export function hairBotPalette(
  role: CastRole,
  scheme: "light" | "dark",
): {
  aura: string;
  auraSoft: string;
  ring: string;
  dot: string;
  badgeBg: string;
  badgeLine: string;
} {
  const dark = scheme === "dark";
  if (role === "lead") {
    return {
      aura: dark ? "rgba(255, 184, 77, 0.36)" : "rgba(255, 184, 77, 0.42)",
      auraSoft: dark ? "rgba(240, 138, 60, 0.13)" : "rgba(240, 138, 60, 0.18)",
      ring: dark ? "rgba(255, 184, 77, 0.40)" : "rgba(224, 148, 30, 0.36)",
      dot: "#FFB84D",
      badgeBg: dark ? "rgba(255, 184, 77, 0.14)" : "#FFF6E4",
      badgeLine: dark ? "rgba(255, 184, 77, 0.36)" : "rgba(224, 148, 30, 0.40)",
    };
  }
  if (role === "coder") {
    return {
      aura: dark ? "rgba(124, 196, 248, 0.30)" : "rgba(124, 196, 248, 0.38)",
      auraSoft: dark ? "rgba(63, 143, 219, 0.12)" : "rgba(63, 143, 219, 0.16)",
      ring: dark ? "rgba(124, 196, 248, 0.40)" : "rgba(47, 127, 203, 0.36)",
      dot: dark ? "#7CC4F8" : "#55AEF2",
      badgeBg: dark ? "rgba(124, 196, 248, 0.16)" : "#EAF5FE",
      badgeLine: dark ? "rgba(124, 196, 248, 0.40)" : "rgba(47, 127, 203, 0.36)",
    };
  }
  if (role === "scout") {
    return {
      aura: dark ? "rgba(185, 167, 248, 0.30)" : "rgba(185, 167, 248, 0.38)",
      auraSoft: dark ? "rgba(127, 105, 222, 0.12)" : "rgba(127, 105, 222, 0.16)",
      ring: dark ? "rgba(185, 167, 248, 0.42)" : "rgba(127, 105, 222, 0.38)",
      dot: dark ? "#B9A7F8" : "#927DE6",
      badgeBg: dark ? "rgba(185, 167, 248, 0.16)" : "#F2EEFE",
      badgeLine: dark ? "rgba(185, 167, 248, 0.42)" : "rgba(127, 105, 222, 0.36)",
    };
  }
  const member = BOT_CAST[role];
  return {
    aura: hexToRgba(member.disc, dark ? 0.32 : 0.4),
    auraSoft: hexToRgba(member.deep, dark ? 0.13 : 0.16),
    ring: hexToRgba(member.disc, dark ? 0.4 : 0.38),
    dot: member.disc,
    badgeBg: hexToRgba(member.disc, dark ? 0.15 : 0.18),
    badgeLine: hexToRgba(member.deep, dark ? 0.38 : 0.36),
  };
}

/**
 * Animated official `@opensecond/bot-icons` Hair Bot drawn in the native `-52 -61 104 104` viewBox so hairstyles
 * above `y = -35` never clip. Matches the approved W12.4/W12.5 breathing, blink, gaze, sway, and happy `^ ^` settle.
 */
export function LivingHairBot({
  role,
  hairstyle,
  name,
  size = 38,
  orbSize = 42,
  index = 0,
  happy = false,
  showAura = true,
  testID,
}: LivingHairBotProps) {
  const { scheme } = useTheme();
  const reduced = useReducedMotion();
  const uid = sanitizeId(useId());
  const resolved = resolveBotIcon({ role, hairstyle });
  const member = BOT_CAST[resolved.role];
  const gradients = botGradients(member.disc, member.deep);
  const [bodyTop, bodyMid, bodyBot] = gradients.body;
  const [hairTop, hairBot] = gradients.hair;
  const palette = hairBotPalette(resolved.role, scheme);

  const floatVal = useSharedValue(0);
  const swayDeg = useSharedValue(0);
  const haloVal = useSharedValue(0);
  const hopY = useSharedValue(0);
  const hopScale = useSharedValue(1);
  const [blinking, setBlinking] = useState(false);
  const [gaze, setGaze] = useState<readonly [number, number]>([0, 0]);
  const mountedRef = useRef(true);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  useEffect(() => {
    const slot = index % 3;
    const floatHalf = FLOAT_PERIODS[slot]! / 2;
    const floatDelay = FLOAT_DELAYS[slot]!;
    const swayHalf = SWAY_PERIODS[slot]! / 2;
    const swayDelay = SWAY_DELAYS[slot]!;

    if (reduced || happy) {
      cancelAnimation(floatVal);
      cancelAnimation(swayDeg);
      cancelAnimation(haloVal);
      floatVal.value = 0;
      swayDeg.value = 0;
      haloVal.value = 0;
      return undefined;
    }

    floatVal.value = withDelay(
      floatDelay,
      withRepeat(
        withSequence(
          withTiming(1, { duration: floatHalf, easing: Easing.inOut(Easing.sin) }),
          withTiming(0, { duration: floatHalf, easing: Easing.inOut(Easing.sin) }),
        ),
        -1,
        false,
      ),
    );
    haloVal.value = withDelay(
      floatDelay,
      withRepeat(
        withSequence(
          withTiming(1, { duration: floatHalf, easing: Easing.inOut(Easing.sin) }),
          withTiming(0, { duration: floatHalf, easing: Easing.inOut(Easing.sin) }),
        ),
        -1,
        false,
      ),
    );
    swayDeg.value = withDelay(
      swayDelay,
      withRepeat(
        withSequence(
          withTiming(2.1, { duration: swayHalf, easing: Easing.inOut(Easing.sin) }),
          withTiming(-1.6, { duration: swayHalf, easing: Easing.inOut(Easing.sin) }),
        ),
        -1,
        false,
      ),
    );
    return () => {
      cancelAnimation(floatVal);
      cancelAnimation(swayDeg);
      cancelAnimation(haloVal);
    };
  }, [floatVal, haloVal, happy, index, reduced, swayDeg]);

  useEffect(() => {
    if (!happy || reduced) {
      cancelAnimation(hopY);
      cancelAnimation(hopScale);
      hopY.value = 0;
      hopScale.value = 1;
      return undefined;
    }
    hopY.value = withSequence(
      withTiming(-5, { duration: 144, easing: Easing.inOut(Easing.sin) }),
      withTiming(0.5, { duration: 115, easing: Easing.inOut(Easing.sin) }),
      withTiming(0, { duration: 101, easing: Easing.inOut(Easing.sin) }),
    );
    hopScale.value = withSequence(
      withTiming(1.06, { duration: 144, easing: Easing.inOut(Easing.sin) }),
      withTiming(0.99, { duration: 115, easing: Easing.inOut(Easing.sin) }),
      withTiming(1, { duration: 101, easing: Easing.inOut(Easing.sin) }),
    );
    return () => {
      cancelAnimation(hopY);
      cancelAnimation(hopScale);
    };
  }, [happy, hopScale, hopY, reduced]);

  useEffect(() => {
    if (reduced || happy) return undefined;
    const timers: ReturnType<typeof setTimeout>[] = [];
    const pool = GAZE_POOLS[resolved.role === "coder" ? "coder" : resolved.role === "scout" ? "scout" : "lead"];
    const track = (t: ReturnType<typeof setTimeout>) => {
      timers.push(t);
      return t;
    };

    const scheduleBlink = (delay: number) => {
      track(
        setTimeout(() => {
          if (!mountedRef.current) return;
          setBlinking(true);
          track(
            setTimeout(() => {
              if (!mountedRef.current) return;
              setBlinking(false);
              if (Math.random() < 0.22) {
                track(
                  setTimeout(() => {
                    if (!mountedRef.current) return;
                    setBlinking(true);
                    track(
                      setTimeout(() => {
                        if (!mountedRef.current) return;
                        setBlinking(false);
                        scheduleBlink(2900 + Math.random() * 2300);
                      }, 115),
                    );
                  }, 135),
                );
              } else {
                scheduleBlink(2500 + Math.random() * 2500);
              }
            }, 120),
          );
        }, delay),
      );
    };

    const scheduleGaze = (delay: number) => {
      track(
        setTimeout(() => {
          if (!mountedRef.current) return;
          const next = pool[Math.floor(Math.random() * pool.length)] ?? [0, 0];
          setGaze(next);
          scheduleGaze(2300 + Math.random() * 2200);
        }, delay),
      );
    };

    scheduleBlink(1400 + index * 850 + Math.random() * 650);
    scheduleGaze(1600 + index * 750 + Math.random() * 550);

    return () => {
      for (const t of timers) clearTimeout(t);
    };
  }, [happy, index, reduced, resolved.role]);

  const orbAnim = useAnimatedStyle(() => ({
    transform: [{ translateY: hopY.value }, { scale: hopScale.value }],
  }));

  const floatAnim = useAnimatedStyle(() => ({
    transform: [{ translateY: -2 * floatVal.value }, { rotate: `${swayDeg.value.toFixed(2)}deg` }],
  }));

  const haloAnim = useAnimatedStyle(() => ({
    opacity: 0.88 - haloVal.value * 0.42,
    transform: [{ scale: 1 + haloVal.value * 0.11 }],
  }));

  const isBlinking = !reduced && !happy && blinking;
  const activeGaze: readonly [number, number] = reduced || happy ? [0, 0] : gaze;
  const eyeRy = isBlinking ? 0.6 : 6.6;
  const eyeTransform = `translate(${activeGaze[0]} ${activeGaze[1]})`;

  return (
    <Animated.View
      testID={testID}
      accessible
      accessibilityRole="image"
      accessibilityLabel={happy ? `${name}, done` : `${name}, thinking`}
      style={[styles.orb, { width: orbSize, height: orbSize }, orbAnim]}
    >
      {showAura ? (
        <>
          <Animated.View pointerEvents="none" style={[styles.halo, haloAnim]}>
            <Svg width={orbSize + 8} height={orbSize + 8} viewBox="0 0 100 100">
              <Defs>
                <RadialGradient id={`${uid}-aura`} cx="50%" cy="50%" r="50%">
                  <Stop offset="0" stopColor={palette.aura} />
                  <Stop offset="0.55" stopColor={palette.auraSoft} />
                  <Stop offset="0.76" stopColor={palette.auraSoft} stopOpacity={0} />
                </RadialGradient>
              </Defs>
              <Circle cx={50} cy={50} r={50} fill={`url(#${uid}-aura)`} />
            </Svg>
          </Animated.View>
          <View pointerEvents="none" style={[styles.ring, { borderColor: palette.ring, borderRadius: orbSize / 2 }]} />
        </>
      ) : null}
      <Animated.View style={[styles.botWrap, floatAnim]}>
        <Svg width={size} height={size} viewBox={BOT_VIEW_BOX}>
          <Defs>
            <RadialGradient
              id={`${uid}-body`}
              cx={BOT_BODY_GRADIENT_GEOMETRY.cx}
              cy={BOT_BODY_GRADIENT_GEOMETRY.cy}
              rx={BOT_BODY_GRADIENT_GEOMETRY.r}
              ry={BOT_BODY_GRADIENT_GEOMETRY.r}
              fx={BOT_BODY_GRADIENT_GEOMETRY.cx}
              fy={BOT_BODY_GRADIENT_GEOMETRY.cy}
            >
              <Stop offset="0" stopColor={bodyTop} />
              <Stop offset="0.5" stopColor={bodyMid} />
              <Stop offset="1" stopColor={bodyBot} />
            </RadialGradient>
            <LinearGradient id={`${uid}-hair`} x1="0" y1="0" x2="0" y2="1">
              <Stop offset="0" stopColor={hairTop} />
              <Stop offset="1" stopColor={hairBot} />
            </LinearGradient>
          </Defs>
          <Path d={resolved.hairstyle.path} fill={`url(#${uid}-hair)`} />
          <Circle r={BOT_BODY_RADIUS} fill={`url(#${uid}-body)`} />
          {happy ? (
            <Path
              testID={testID ? `${testID}-happy-eyes` : "living-hair-bot-happy-eyes"}
              d="M-17.5 1L-11.5 -6L-5.5 1M5.5 1L11.5 -6L17.5 1"
              stroke={BOT_FACE_INK}
              strokeWidth={4.2}
              strokeLinecap="round"
              strokeLinejoin="round"
              fill="none"
            />
          ) : (
            <G transform={eyeTransform}>
              <Ellipse cx={-11.5} cy={-2} rx={5.2} ry={eyeRy} fill={BOT_FACE_INK} />
              {!isBlinking ? <Ellipse cx={-13.2} cy={-4.6} rx={1.86} ry={1.86} fill={BOT_FACE_SPARK} /> : null}
              <Ellipse cx={11.5} cy={-2} rx={5.2} ry={eyeRy} fill={BOT_FACE_INK} />
              {!isBlinking ? <Ellipse cx={9.8} cy={-4.6} rx={1.86} ry={1.86} fill={BOT_FACE_SPARK} /> : null}
            </G>
          )}
        </Svg>
      </Animated.View>
    </Animated.View>
  );
}

const styles = StyleSheet.create({
  orb: {
    alignItems: "center",
    justifyContent: "center",
  },
  halo: {
    position: "absolute",
    left: -4,
    top: -4,
    right: -4,
    bottom: -4,
    alignItems: "center",
    justifyContent: "center",
  },
  ring: {
    position: "absolute",
    left: 0,
    top: 0,
    right: 0,
    bottom: 0,
    borderWidth: 1,
  },
  botWrap: {
    alignItems: "center",
    justifyContent: "center",
  },
});
