import { useEffect, useId, useMemo, useRef, useState, type ComponentRef } from "react";
import { AppState, StyleSheet, View } from "react-native";
import { useReducedMotion } from "react-native-reanimated";
import Svg, { Circle, ClipPath, Defs, Ellipse, G, LinearGradient, Path, RadialGradient, Rect, Stop } from "react-native-svg";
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
  advanceThinkingRig,
  createThinkingRig,
  dotMatrix,
  eyeMatrix,
  formatMatrixSvg,
  hairMatrix,
  isSpaceBunsStyle,
  rigMatrix,
  sampleThinkingFrame,
  setThinkingRigPhase,
  staticThinkingFrame,
  translateMatrix,
  type ThinkingFrame,
  type ThinkingMoveCode,
  type ThinkingPhase,
  type ThinkingRigState,
} from "@opensecond/bot-icons/motion";
import { useTheme, type CastRole } from "@/theme";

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
  /** Pauses `requestAnimationFrame` playback when off screen, unfocused, or covered. */
  paused?: boolean;
  /** Optional explicit move override for tests and previews. */
  initialMove?: ThinkingMoveCode;
  /** Optional ambient aura ring (off by default in W12.6 waiting row). */
  showAura?: boolean;
  testID?: string;
}

type SvgGroupRef = ComponentRef<typeof G>;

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
 * `THINKING_CADENCE` (1.2s move / 2.4s J-swap plain typing dots) via `setNativeProps({ matrix, opacity })`
 * on an expanded headroom SVG viewBox so native surfaces never clip hops, flips, bun swaps, or trailing dots.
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

  const rigGroupRef = useRef<SvgGroupRef | null>(null);
  const hairRef = useRef<SvgGroupRef | null>(null);
  const bun1Ref = useRef<SvgGroupRef | null>(null);
  const bun2Ref = useRef<SvgGroupRef | null>(null);
  const leftEyeRef = useRef<SvgGroupRef | null>(null);
  const rightEyeRef = useRef<SvgGroupRef | null>(null);
  const happyRef = useRef<SvgGroupRef | null>(null);
  const dot2Ref = useRef<SvgGroupRef | null>(null);
  const dot3Ref = useRef<SvgGroupRef | null>(null);
  const rigStateRef = useRef<ThinkingRigState | null>(null);
  const rigKeyRef = useRef<string>("");

  const initialFrame = useMemo(() => staticThinkingFrame(resolved.role, activePhase), [resolved.role, activePhase]);
  const [clipFloor, setClipFloor] = useState(initialFrame.clipFloor);
  const shouldAnimate = !reduced && !still && !paused && appActive;
  const staticDots = reduced && activePhase === "typing";

  useEffect(() => {
    if (typeof AppState?.addEventListener !== "function") return undefined;
    const sub = AppState.addEventListener("change", (next) => {
      setAppActive(next === "active");
    });
    return () => {
      sub?.remove?.();
    };
  }, []);

  useEffect(() => {
    const applyFrame = (frame: ThinkingFrame, calmTypingDots: boolean) => {
      setClipFloor((prev) => (prev === frame.clipFloor ? prev : frame.clipFloor));
      rigGroupRef.current?.setNativeProps?.({
        matrix: [...rigMatrix(frame)],
        opacity: calmTypingDots ? 0.55 : 1,
      });
      hairRef.current?.setNativeProps?.({
        matrix: [...hairMatrix(frame)],
        opacity: frame.hairOpacity,
      });
      bun1Ref.current?.setNativeProps?.({
        matrix: [...translateMatrix(frame.bun1X, frame.bun1Y)],
      });
      bun2Ref.current?.setNativeProps?.({
        matrix: [...translateMatrix(frame.bun2X, frame.bun2Y)],
      });
      leftEyeRef.current?.setNativeProps?.({
        matrix: [...eyeMatrix(frame.leftEye)],
        opacity: frame.leftEye.opacity,
      });
      rightEyeRef.current?.setNativeProps?.({
        matrix: [...eyeMatrix(frame.rightEye)],
        opacity: frame.rightEye.opacity,
      });
      happyRef.current?.setNativeProps?.({
        matrix: [...translateMatrix(frame.happyTx, frame.happyTy)],
        opacity: frame.happyOpacity,
      });
      dot2Ref.current?.setNativeProps?.({
        matrix: [...dotMatrix(frame.dot2)],
        opacity: frame.dot2.visible ? (calmTypingDots ? 0.78 : 1) : 0,
      });
      dot3Ref.current?.setNativeProps?.({
        matrix: [...dotMatrix(frame.dot3)],
        opacity: frame.dot3.visible ? 1 : 0,
      });
    };

    const rigKey = `${resolved.role}:${initialMove ?? ""}:${index}`;
    if (!rigStateRef.current || rigKeyRef.current !== rigKey) {
      rigKeyRef.current = rigKey;
      rigStateRef.current = createThinkingRig(resolved.role, {
        phase: activePhase,
        initialMove,
        seed: 17 + index * 97,
      });
    } else {
      setThinkingRigPhase(rigStateRef.current, activePhase);
    }

    if (reduced || still) {
      applyFrame(staticThinkingFrame(resolved.role, activePhase), reduced && activePhase === "typing");
      return undefined;
    }

    const rig = rigStateRef.current;
    applyFrame(sampleThinkingFrame(rig), false);
    if (!shouldAnimate || typeof requestAnimationFrame !== "function") return undefined;

    let rafId = 0;
    let lastTs: number | null = null;
    const tick = (ts: number) => {
      const dt = lastTs === null ? 0 : Math.max(0, (ts - lastTs) / 1000);
      lastTs = ts;
      if (dt > 0) advanceThinkingRig(rig, dt);
      applyFrame(sampleThinkingFrame(rig), false);
      rafId = requestAnimationFrame(tick);
    };
    rafId = requestAnimationFrame(tick);
    return () => {
      if (typeof cancelAnimationFrame === "function") cancelAnimationFrame(rafId);
    };
  }, [activePhase, index, initialMove, reduced, resolved.role, shouldAnimate, still]);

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
          <G clipPath={clipFloor ? `url(#${uid}-floor)` : undefined}>
            <G
              ref={dot2Ref}
              transform={formatMatrixSvg(dotMatrix(initialFrame.dot2))}
              opacity={initialFrame.dot2.visible ? (staticDots ? 0.78 : 1) : 0}
            >
              <Circle r={BOT_DOT_RADIUS} fill={`url(#${uid}-body)`} />
            </G>
            <G ref={dot3Ref} transform={formatMatrixSvg(dotMatrix(initialFrame.dot3))} opacity={initialFrame.dot3.visible ? 1 : 0}>
              <Circle r={BOT_DOT_RADIUS} fill={`url(#${uid}-body)`} />
            </G>
            <G ref={rigGroupRef} transform={formatMatrixSvg(rigMatrix(initialFrame))} opacity={staticDots ? 0.55 : 1}>
              <G ref={hairRef} transform={formatMatrixSvg(hairMatrix(initialFrame))} opacity={initialFrame.hairOpacity}>
                {isBuns ? (
                  <>
                    <G ref={bun1Ref} transform={formatMatrixSvg(translateMatrix(initialFrame.bun1X, initialFrame.bun1Y))}>
                      <Path d={SPACE_BUN_LEFT_PATH} fill={`url(#${uid}-hair)`} />
                    </G>
                    <G ref={bun2Ref} transform={formatMatrixSvg(translateMatrix(initialFrame.bun2X, initialFrame.bun2Y))}>
                      <Path d={SPACE_BUN_RIGHT_PATH} fill={`url(#${uid}-hair)`} />
                    </G>
                  </>
                ) : (
                  <Path d={resolved.hairstyle.path} fill={`url(#${uid}-hair)`} />
                )}
              </G>
              <Circle r={BOT_BODY_RADIUS} fill={`url(#${uid}-body)`} />
              <G ref={leftEyeRef} transform={formatMatrixSvg(eyeMatrix(initialFrame.leftEye))} opacity={initialFrame.leftEye.opacity}>
                <Ellipse rx={5.2} ry={6.6} fill={BOT_FACE_INK} />
                <Circle cx={-1.7} cy={-2.6} r={1.86} fill={BOT_FACE_SPARK} />
              </G>
              <G ref={rightEyeRef} transform={formatMatrixSvg(eyeMatrix(initialFrame.rightEye))} opacity={initialFrame.rightEye.opacity}>
                <Ellipse rx={5.2} ry={6.6} fill={BOT_FACE_INK} />
                <Circle cx={-1.7} cy={-2.6} r={1.86} fill={BOT_FACE_SPARK} />
              </G>
              <G
                ref={happyRef}
                transform={formatMatrixSvg(translateMatrix(initialFrame.happyTx, initialFrame.happyTy))}
                opacity={initialFrame.happyOpacity}
              >
                <Path
                  testID={activePhase === "done" ? (testID ? `${testID}-happy-eyes` : "living-hair-bot-happy-eyes") : undefined}
                  d={BOT_HAPPY_EYES_PATH}
                  stroke={BOT_FACE_INK}
                  strokeWidth={3.6}
                  strokeLinecap="round"
                  fill="none"
                />
              </G>
            </G>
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
