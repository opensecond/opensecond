import { useCallback, useEffect, useId, useMemo, useRef, useState, type ComponentType } from "react";
import { AppState, StyleSheet, View } from "react-native";
import Animated, {
  runOnJS,
  useAnimatedProps,
  useFrameCallback,
  useReducedMotion,
  useSharedValue,
  type FrameInfo,
} from "react-native-reanimated";
import Svg, { Circle, ClipPath, Defs, Ellipse, G, LinearGradient, Path, RadialGradient, Rect, Stop, type GProps } from "react-native-svg";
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
import {
  BOT_DOT_RADIUS,
  BOT_FLOOR_CLIP_RECT,
  BOT_HAPPY_EYES_PATH,
  BOT_MOTION_VIEW_BOX,
  SPACE_BUN_LEFT_PATH,
  SPACE_BUN_RIGHT_PATH,
  formatMatrixSvg,
  isSpaceBunsStyle,
  staticThinkingFrame,
  type ThinkingMoveCode,
  type ThinkingPhase,
} from "@opensecond/bot-icons/motion";
import { useTheme, type CastRole } from "@/theme";
import {
  advanceWorkletRig,
  buildStaticWorkletFrameMatrices,
  createWorkletRig,
  sampleWorkletFrameMatrices,
  setWorkletRigPhase,
  type WorkletFrameMatrices,
  type WorkletRigState,
} from "./hairBotWorklet";

export interface LivingHairBotProps {
  role: CastRole;
  hairstyle?: BotHairstyleCode;
  name: string;
  /** Character viewport size in points (46 solo, 42 pair, 38 triple). */
  size?: number;
  /** Outer orb frame size in points. */
  orbSize?: number;
  /** Index in the waiting cast for staggered move seeds. */
  index?: number;
  /** W12.6 phase: `"thinking"` (character moves), `"typing"` (J swap plain dots), `"done"` (happy settle). */
  phase?: ThinkingPhase;
  /** Convenience alias for `phase="done"`. */
  happy?: boolean;
  /** Renders a calm static character inside compact badges such as `ThinkingSheet`. */
  still?: boolean;
  /** Pauses UI-thread animation playback when off screen, unfocused, or covered. */
  paused?: boolean;
  /** Optional explicit move override for tests and previews. */
  initialMove?: ThinkingMoveCode;
  /** Optional initial move clock offset in seconds for deterministic pose seeding. */
  clockOffset?: number;
  /** Optional ambient aura ring (off by default in W12.6 waiting row). */
  showAura?: boolean;
  testID?: string;
}

type AnimatedSvgGroupProps = GProps & { matrix?: number[]; opacity?: number };
type AnimatedGroupComponent = ComponentType<GProps & { animatedProps?: Partial<AnimatedSvgGroupProps> }>;

const AnimatedG: AnimatedGroupComponent =
  typeof Animated?.createAnimatedComponent === "function"
    ? (Animated.createAnimatedComponent(G) as unknown as AnimatedGroupComponent)
    : (G as unknown as AnimatedGroupComponent);

const useFrameCallbackSafe: typeof useFrameCallback =
  typeof useFrameCallback === "function" ? useFrameCallback : () => ({ setActive: () => undefined, isActive: false, callbackId: -1 });

const useAnimatedPropsSafe: typeof useAnimatedProps =
  typeof useAnimatedProps === "function" ? useAnimatedProps : <Props extends object>(updater: () => Partial<Props>) => updater();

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
 * Animated official `@opensecond/bot-icons` Hair Bot running W12.6 moves on the shared
 * `THINKING_CADENCE` (1.2s move / 2.4s J-swap plain typing dots) on the Reanimated UI thread
 * via `useFrameCallback` and `useAnimatedProps` on an expanded headroom SVG viewBox so native
 * surfaces never clip hops, flips, bun swaps, or trailing dots even during heavy JS sync work.
 */
export function LivingHairBot({
  role,
  hairstyle,
  name,
  size = 46,
  orbSize = 46,
  index = 0,
  phase,
  happy = false,
  still = false,
  paused = false,
  initialMove,
  clockOffset,
  showAura = false,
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
  const activePhase: ThinkingPhase = phase ?? (happy ? "done" : "thinking");
  const isBuns = isSpaceBunsStyle(resolved.style);

  const [appActive, setAppActive] = useState(() =>
    typeof AppState?.currentState === "string" ? AppState.currentState === "active" : true,
  );

  const staticDots = reduced && activePhase === "typing";
  const shouldAnimate = !reduced && !still && !paused && appActive;
  const rigKey = `${resolved.role}:${initialMove ?? ""}:${index}:${clockOffset ?? ""}`;
  const rigKeyRef = useRef<string>(rigKey);

  const initialRig = useMemo(
    () =>
      createWorkletRig(resolved.role, {
        phase: activePhase,
        initialMove,
        seed: 17 + index * 97,
        clockOffset,
      }),
    // eslint-disable-next-line react-hooks/exhaustive-deps -- initial frame-0 seed; updates are synced in effect
    [],
  );
  const initialMatrices = useMemo<WorkletFrameMatrices>(
    () =>
      reduced || still
        ? buildStaticWorkletFrameMatrices(staticThinkingFrame(resolved.role, activePhase), staticDots)
        : sampleWorkletFrameMatrices(
            createWorkletRig(resolved.role, {
              phase: activePhase,
              initialMove,
              seed: 17 + index * 97,
              clockOffset,
            }),
            false,
          ),
    [activePhase, clockOffset, index, initialMove, reduced, resolved.role, staticDots, still],
  );

  const [clipFloor, setClipFloor] = useState(initialMatrices.clipFloor);
  const effectiveClipFloor = reduced || still ? false : clipFloor;

  const rigSV = useSharedValue<WorkletRigState>(initialRig);
  const frameSV = useSharedValue<WorkletFrameMatrices>(initialMatrices);
  const activeSV = useSharedValue<boolean>(shouldAnimate);
  const clipFloorSV = useSharedValue<boolean>(initialMatrices.clipFloor);

  useEffect(() => {
    if (typeof AppState?.addEventListener !== "function") return undefined;
    const sub = AppState.addEventListener("change", (next) => {
      setAppActive(next === "active");
    });
    return () => {
      sub?.remove?.();
    };
  }, []);

  const notifyClipFloor = useCallback((next: boolean) => {
    setClipFloor((prev) => (prev === next ? prev : next));
  }, []);

  const onFrame = useCallback(
    (frameInfo: FrameInfo) => {
      "worklet";
      if (!activeSV.value) return;
      const dtSec =
        frameInfo.timeSincePreviousFrame !== null && frameInfo.timeSincePreviousFrame > 0 ? frameInfo.timeSincePreviousFrame / 1000 : 0;
      const rig = rigSV.value;
      if (dtSec > 0) advanceWorkletRig(rig, dtSec);
      const nextFrame = sampleWorkletFrameMatrices(rig, false);
      if (nextFrame.clipFloor !== clipFloorSV.value) {
        /* eslint-disable-next-line react-hooks/immutability -- Reanimated SharedValue instances are updated on the UI thread by design */
        clipFloorSV.value = nextFrame.clipFloor;
        if (typeof runOnJS === "function") {
          runOnJS(notifyClipFloor)(nextFrame.clipFloor);
        }
      }
      /* eslint-disable-next-line react-hooks/immutability -- Reanimated SharedValue instances are updated on the UI thread by design */
      frameSV.value = nextFrame;
    },
    [activeSV, clipFloorSV, frameSV, notifyClipFloor, rigSV],
  );

  const frameCallback = useFrameCallbackSafe(onFrame, false);

  useEffect(() => {
    /* eslint-disable-next-line react-hooks/immutability -- Reanimated SharedValue activation flag is written in an effect by design */
    activeSV.value = shouldAnimate;
    frameCallback.setActive(shouldAnimate);
  }, [activeSV, frameCallback, shouldAnimate]);

  useEffect(() => {
    if (reduced || still) {
      const staticFrame = buildStaticWorkletFrameMatrices(
        staticThinkingFrame(resolved.role, activePhase),
        reduced && activePhase === "typing",
      );
      /* eslint-disable-next-line react-hooks/immutability -- Reanimated SharedValue update syncs external animation runtime */
      frameSV.value = staticFrame;
      /* eslint-disable-next-line react-hooks/immutability -- Reanimated SharedValue update syncs external animation runtime */
      clipFloorSV.value = false;
      return;
    }

    if (rigKeyRef.current !== rigKey) {
      rigKeyRef.current = rigKey;
      const fresh = createWorkletRig(resolved.role, {
        phase: activePhase,
        initialMove,
        seed: 17 + index * 97,
        clockOffset,
      });
      /* eslint-disable-next-line react-hooks/immutability -- Reanimated SharedValue update syncs external animation runtime */
      rigSV.value = fresh;
      const sampled = sampleWorkletFrameMatrices(fresh, false);
      frameSV.value = sampled;
      clipFloorSV.value = sampled.clipFloor;
      queueMicrotask(() => notifyClipFloor(sampled.clipFloor));
      return;
    }

    if (typeof rigSV.modify === "function") {
      rigSV.modify((rig) => {
        "worklet";
        setWorkletRigPhase(rig, activePhase);
        return rig;
      });
    } else {
      const updated = rigSV.value;
      setWorkletRigPhase(updated, activePhase);
      rigSV.value = updated;
    }
    const sampled = sampleWorkletFrameMatrices(rigSV.value, false);
    frameSV.value = sampled;
    clipFloorSV.value = sampled.clipFloor;
    queueMicrotask(() => notifyClipFloor(sampled.clipFloor));
  }, [activePhase, clipFloorSV, clockOffset, frameSV, index, initialMove, notifyClipFloor, reduced, resolved.role, rigKey, rigSV, still]);

  const rigAnimatedProps = useAnimatedPropsSafe<AnimatedSvgGroupProps>(() => {
    "worklet";
    const f = frameSV.value;
    return { matrix: [...f.rigMatrix], opacity: f.rigOpacity };
  });
  const hairAnimatedProps = useAnimatedPropsSafe<AnimatedSvgGroupProps>(() => {
    "worklet";
    const f = frameSV.value;
    return { matrix: [...f.hairMatrix], opacity: f.hairOpacity };
  });
  const bun1AnimatedProps = useAnimatedPropsSafe<AnimatedSvgGroupProps>(() => {
    "worklet";
    return { matrix: [...frameSV.value.bun1Matrix] };
  });
  const bun2AnimatedProps = useAnimatedPropsSafe<AnimatedSvgGroupProps>(() => {
    "worklet";
    return { matrix: [...frameSV.value.bun2Matrix] };
  });
  const leftEyeAnimatedProps = useAnimatedPropsSafe<AnimatedSvgGroupProps>(() => {
    "worklet";
    const f = frameSV.value;
    return { matrix: [...f.leftEyeMatrix], opacity: f.leftEyeOpacity };
  });
  const rightEyeAnimatedProps = useAnimatedPropsSafe<AnimatedSvgGroupProps>(() => {
    "worklet";
    const f = frameSV.value;
    return { matrix: [...f.rightEyeMatrix], opacity: f.rightEyeOpacity };
  });
  const happyAnimatedProps = useAnimatedPropsSafe<AnimatedSvgGroupProps>(() => {
    "worklet";
    const f = frameSV.value;
    return { matrix: [...f.happyMatrix], opacity: f.happyOpacity };
  });
  const dot2AnimatedProps = useAnimatedPropsSafe<AnimatedSvgGroupProps>(() => {
    "worklet";
    const f = frameSV.value;
    return { matrix: [...f.dot2Matrix], opacity: f.dot2Opacity };
  });
  const dot3AnimatedProps = useAnimatedPropsSafe<AnimatedSvgGroupProps>(() => {
    "worklet";
    const f = frameSV.value;
    return { matrix: [...f.dot3Matrix], opacity: f.dot3Opacity };
  });

  const expanded = !still && !reduced;
  const svgSize = expanded ? size * (152 / 104) : size;
  const svgViewBox = expanded ? BOT_MOTION_VIEW_BOX : BOT_VIEW_BOX;
  const svgStyle = expanded
    ? {
        position: "absolute" as const,
        left: (orbSize - size) / 2 - size * (24 / 104),
        top: (orbSize - size) / 2 - size * (43 / 104),
      }
    : undefined;

  const accessibilityLabel = activePhase === "done" ? `${name}, done` : activePhase === "typing" ? `${name}, typing` : `${name}, thinking`;

  return (
    <View
      testID={testID}
      accessible
      accessibilityRole="image"
      accessibilityLabel={accessibilityLabel}
      style={[styles.orb, { width: orbSize, height: orbSize }]}
    >
      {showAura ? (
        <>
          <View pointerEvents="none" style={styles.halo}>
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
          </View>
          <View pointerEvents="none" style={[styles.ring, { borderColor: palette.ring, borderRadius: orbSize / 2 }]} />
        </>
      ) : null}
      <View pointerEvents="none" style={svgStyle}>
        <Svg width={svgSize} height={svgSize} viewBox={svgViewBox}>
          <Defs>
            <ClipPath id={`${uid}-floor`}>
              <Rect
                x={BOT_FLOOR_CLIP_RECT.x}
                y={BOT_FLOOR_CLIP_RECT.y}
                width={BOT_FLOOR_CLIP_RECT.width}
                height={BOT_FLOOR_CLIP_RECT.height}
              />
            </ClipPath>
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
          <G clipPath={effectiveClipFloor ? `url(#${uid}-floor)` : undefined}>
            <AnimatedG
              animatedProps={dot2AnimatedProps}
              transform={formatMatrixSvg(initialMatrices.dot2Matrix)}
              opacity={initialMatrices.dot2Opacity}
            >
              <Circle r={BOT_DOT_RADIUS} fill={`url(#${uid}-body)`} />
            </AnimatedG>
            <AnimatedG
              animatedProps={dot3AnimatedProps}
              transform={formatMatrixSvg(initialMatrices.dot3Matrix)}
              opacity={initialMatrices.dot3Opacity}
            >
              <Circle r={BOT_DOT_RADIUS} fill={`url(#${uid}-body)`} />
            </AnimatedG>
            <AnimatedG
              animatedProps={rigAnimatedProps}
              transform={formatMatrixSvg(initialMatrices.rigMatrix)}
              opacity={initialMatrices.rigOpacity}
            >
              <AnimatedG
                animatedProps={hairAnimatedProps}
                transform={formatMatrixSvg(initialMatrices.hairMatrix)}
                opacity={initialMatrices.hairOpacity}
              >
                {isBuns ? (
                  <>
                    <AnimatedG animatedProps={bun1AnimatedProps} transform={formatMatrixSvg(initialMatrices.bun1Matrix)}>
                      <Path d={SPACE_BUN_LEFT_PATH} fill={`url(#${uid}-hair)`} />
                    </AnimatedG>
                    <AnimatedG animatedProps={bun2AnimatedProps} transform={formatMatrixSvg(initialMatrices.bun2Matrix)}>
                      <Path d={SPACE_BUN_RIGHT_PATH} fill={`url(#${uid}-hair)`} />
                    </AnimatedG>
                  </>
                ) : (
                  <Path d={resolved.hairstyle.path} fill={`url(#${uid}-hair)`} />
                )}
              </AnimatedG>
              <Circle r={BOT_BODY_RADIUS} fill={`url(#${uid}-body)`} />
              <AnimatedG
                animatedProps={leftEyeAnimatedProps}
                transform={formatMatrixSvg(initialMatrices.leftEyeMatrix)}
                opacity={initialMatrices.leftEyeOpacity}
              >
                <Ellipse rx={5.2} ry={6.6} fill={BOT_FACE_INK} />
                <Circle cx={-1.7} cy={-2.6} r={1.86} fill={BOT_FACE_SPARK} />
              </AnimatedG>
              <AnimatedG
                animatedProps={rightEyeAnimatedProps}
                transform={formatMatrixSvg(initialMatrices.rightEyeMatrix)}
                opacity={initialMatrices.rightEyeOpacity}
              >
                <Ellipse rx={5.2} ry={6.6} fill={BOT_FACE_INK} />
                <Circle cx={-1.7} cy={-2.6} r={1.86} fill={BOT_FACE_SPARK} />
              </AnimatedG>
              <AnimatedG
                animatedProps={happyAnimatedProps}
                transform={formatMatrixSvg(initialMatrices.happyMatrix)}
                opacity={initialMatrices.happyOpacity}
              >
                <Path
                  testID={activePhase === "done" ? (testID ? `${testID}-happy-eyes` : "living-hair-bot-happy-eyes") : undefined}
                  d={BOT_HAPPY_EYES_PATH}
                  stroke={BOT_FACE_INK}
                  strokeWidth={3.6}
                  strokeLinecap="round"
                  fill="none"
                />
              </AnimatedG>
            </AnimatedG>
          </G>
        </Svg>
      </View>
    </View>
  );
}

const styles = StyleSheet.create({
  orb: {
    alignItems: "center",
    justifyContent: "center",
    overflow: "visible",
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
});
