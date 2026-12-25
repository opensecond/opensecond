import { useEffect, useId, useMemo, useRef, useState } from "react";
import {
  BOT_BODY_GRADIENT_GEOMETRY,
  BOT_BODY_RADIUS,
  BOT_CAST,
  BOT_FACE_INK,
  BOT_FACE_SPARK,
  BOT_VIEW_BOX,
  resolveCoreBotIcon,
  type BotHairstyleCode,
} from "@opensecond/bot-icons/core";
import {
  BOT_DOT_RADIUS,
  BOT_FLOOR_CLIP_RECT,
  BOT_HAPPY_EYES_PATH,
  SPACE_BUN_LEFT_PATH,
  SPACE_BUN_RIGHT_PATH,
  advanceThinkingRig,
  createThinkingRig,
  formatEyeTransform,
  formatHairTransform,
  formatRigTransform,
  isSpaceBunsStyle,
  sampleThinkingFrame,
  setThinkingRigPhase,
  staticThinkingFrame,
  type ThinkingFrame,
  type ThinkingMoveCode,
  type ThinkingPhase,
  type ThinkingRigState,
} from "@opensecond/bot-icons/motion";
import { cn, useTheme, type TeammateRole } from "@/design-system/index.ts";

export interface LivingHairBotProps {
  role: TeammateRole;
  hairstyle?: BotHairstyleCode;
  name: string;
  size?: number;
  orbSize?: number;
  index?: number;
  /** W12.6 phase: `"thinking"` (character moves), `"typing"` (J swap plain dots), `"done"` (happy settle). */
  phase?: ThinkingPhase;
  /** Convenience alias for `phase="done"`. */
  happy?: boolean;
  /** Renders a calm static character (used inside `ThinkingSheet` header badges). */
  still?: boolean;
  /** Pauses `requestAnimationFrame` playback when off-screen or hidden. */
  paused?: boolean;
  /** Optional explicit move override for tests and previews. */
  initialMove?: ThinkingMoveCode;
  /** Optional ambient aura ring (off by default in W12.6 waiting row). */
  showAura?: boolean;
  className?: string;
  "data-testid"?: string;
}

function sanitizeId(raw: string): string {
  return raw.replace(/[^a-zA-Z0-9_-]/g, "") || "lhb";
}

export function hairBotAccent(role: TeammateRole) {
  const { disc, deep } = BOT_CAST[role];
  return {
    aura: `color-mix(in srgb, ${disc} 38%, transparent)`,
    auraSoft: `color-mix(in srgb, ${deep} 15%, transparent)`,
    ring: `color-mix(in srgb, ${disc} 40%, transparent)`,
    dot: disc,
    badgeBg: `color-mix(in srgb, ${disc} 16%, transparent)`,
    badgeLine: `color-mix(in srgb, ${deep} 38%, transparent)`,
  };
}

/**
 * Animated official `@opensecond/bot-icons` Hair Bot running W12.6 character moves and the J-swap
 * typing dots transition via direct SVG DOM updates (zero React re-renders per frame).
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
  className,
  "data-testid": testId,
}: LivingHairBotProps) {
  const { reducedMotion } = useTheme();
  const uid = sanitizeId(useId());
  const resolved = resolveCoreBotIcon({ role, hairstyle });
  const [bodyTop, bodyMid, bodyBot] = resolved.member.gradients.body;
  const [hairTop, hairBot] = resolved.member.gradients.hair;
  const accent = hairBotAccent(resolved.role);
  const activePhase: ThinkingPhase = phase ?? (happy ? "done" : "thinking");
  const isBuns = isSpaceBunsStyle(resolved.style);

  const [docHidden, setDocHidden] = useState(() => (typeof document !== "undefined" ? document.visibilityState === "hidden" : false));
  const [inView, setInView] = useState(true);

  const hostRef = useRef<HTMLSpanElement | null>(null);
  const allRef = useRef<SVGGElement | null>(null);
  const rigNodeRef = useRef<SVGGElement | null>(null);
  const hairRef = useRef<SVGGElement | null>(null);
  const bun1Ref = useRef<SVGGElement | null>(null);
  const bun2Ref = useRef<SVGGElement | null>(null);
  const leftEyeRef = useRef<SVGGElement | null>(null);
  const rightEyeRef = useRef<SVGGElement | null>(null);
  const happyRef = useRef<SVGPathElement | null>(null);
  const dot2Ref = useRef<SVGCircleElement | null>(null);
  const dot3Ref = useRef<SVGCircleElement | null>(null);
  const rigRef = useRef<ThinkingRigState | null>(null);
  const rigKeyRef = useRef<string>("");

  const initialFrame = useMemo(() => staticThinkingFrame(resolved.role, activePhase), [resolved.role, activePhase]);
  const shouldAnimate = !reducedMotion && !still && !paused && !docHidden && inView;
  const staticDots = reducedMotion && activePhase === "typing";

  useEffect(() => {
    if (typeof document === "undefined") return undefined;
    const onVisibility = () => setDocHidden(document.visibilityState === "hidden");
    onVisibility();
    document.addEventListener("visibilitychange", onVisibility);
    return () => document.removeEventListener("visibilitychange", onVisibility);
  }, []);

  useEffect(() => {
    const el = hostRef.current;
    if (!el || typeof IntersectionObserver === "undefined") return undefined;
    const observer = new IntersectionObserver(
      (entries) => {
        const entry = entries[0];
        if (entry) setInView(entry.isIntersecting);
      },
      { threshold: 0 },
    );
    observer.observe(el);
    return () => observer.disconnect();
  }, []);

  useEffect(() => {
    const applyFrame = (frame: ThinkingFrame, calmTypingDots: boolean) => {
      if (hostRef.current) {
        hostRef.current.setAttribute("data-move", frame.move);
        hostRef.current.setAttribute("data-visual-phase", frame.visualPhase);
      }
      if (allRef.current) {
        if (frame.clipFloor) allRef.current.setAttribute("clip-path", `url(#${uid}-floor)`);
        else allRef.current.removeAttribute("clip-path");
      }
      if (rigNodeRef.current) {
        rigNodeRef.current.setAttribute("transform", formatRigTransform(frame));
        rigNodeRef.current.style.opacity = calmTypingDots ? "0.55" : "1";
      }
      if (hairRef.current) {
        hairRef.current.setAttribute("transform", formatHairTransform(frame));
        hairRef.current.style.opacity = String(frame.hairOpacity);
      }
      if (bun1Ref.current) {
        bun1Ref.current.setAttribute("transform", `translate(${frame.bun1X.toFixed(2)} ${frame.bun1Y.toFixed(2)})`);
      }
      if (bun2Ref.current) {
        bun2Ref.current.setAttribute("transform", `translate(${frame.bun2X.toFixed(2)} ${frame.bun2Y.toFixed(2)})`);
      }
      if (leftEyeRef.current) {
        leftEyeRef.current.setAttribute("transform", formatEyeTransform(frame.leftEye));
        leftEyeRef.current.style.opacity = String(frame.leftEye.opacity);
      }
      if (rightEyeRef.current) {
        rightEyeRef.current.setAttribute("transform", formatEyeTransform(frame.rightEye));
        rightEyeRef.current.style.opacity = String(frame.rightEye.opacity);
      }
      if (happyRef.current) {
        happyRef.current.setAttribute("transform", `translate(${frame.happyTx.toFixed(2)} ${frame.happyTy.toFixed(2)})`);
        happyRef.current.style.opacity = String(frame.happyOpacity);
      }
      if (dot2Ref.current) {
        dot2Ref.current.setAttribute("cx", String(frame.dot2.cx));
        dot2Ref.current.setAttribute("cy", String(frame.dot2.cy));
        dot2Ref.current.setAttribute("r", String(frame.dot2.r));
        dot2Ref.current.style.opacity = calmTypingDots ? "0.78" : "1";
      }
      if (dot3Ref.current) {
        dot3Ref.current.setAttribute("cx", String(frame.dot3.cx));
        dot3Ref.current.setAttribute("cy", String(frame.dot3.cy));
        dot3Ref.current.setAttribute("r", String(frame.dot3.r));
        dot3Ref.current.style.opacity = "1";
      }
    };

    const rigKey = `${resolved.role}:${initialMove ?? ""}:${index}`;
    if (!rigRef.current || rigKeyRef.current !== rigKey) {
      rigKeyRef.current = rigKey;
      rigRef.current = createThinkingRig(resolved.role, {
        phase: activePhase,
        initialMove,
        seed: 17 + index * 97,
      });
    } else {
      setThinkingRigPhase(rigRef.current, activePhase);
    }

    if (reducedMotion || still) {
      applyFrame(staticThinkingFrame(resolved.role, activePhase), reducedMotion && activePhase === "typing");
      return undefined;
    }

    const rig = rigRef.current;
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
  }, [activePhase, index, initialMove, reducedMotion, resolved.role, shouldAnimate, still, uid]);

  const ariaLabel = activePhase === "done" ? `${name}, done` : activePhase === "typing" ? `${name}, typing` : `${name}, thinking`;

  return (
    <span
      ref={hostRef}
      data-testid={testId}
      data-role={resolved.role}
      data-state={activePhase === "done" ? "happy" : activePhase}
      data-phase={activePhase}
      data-visual-phase={initialFrame.visualPhase}
      data-move={initialMove ?? initialFrame.move}
      data-reduced-motion={reducedMotion ? "true" : undefined}
      data-paused={shouldAnimate ? undefined : "true"}
      role="img"
      aria-label={ariaLabel}
      style={{ width: orbSize, height: orbSize }}
      className={cn("relative inline-grid shrink-0 place-items-center overflow-visible", className)}
    >
      {showAura && (
        <>
          <span
            aria-hidden="true"
            style={{
              background: `radial-gradient(circle, ${accent.aura} 0%, ${accent.auraSoft} 55%, transparent 76%)`,
            }}
            className="pointer-events-none absolute -inset-1 rounded-full"
          />
          <span
            aria-hidden="true"
            style={{ borderColor: accent.ring }}
            className="pointer-events-none absolute inset-0 rounded-full border"
          />
        </>
      )}
      <svg
        width={size}
        height={size}
        viewBox={BOT_VIEW_BOX}
        aria-hidden="true"
        focusable="false"
        className="relative block shrink-0 overflow-visible"
      >
        <defs>
          <clipPath id={`${uid}-floor`}>
            <rect
              x={BOT_FLOOR_CLIP_RECT.x}
              y={BOT_FLOOR_CLIP_RECT.y}
              width={BOT_FLOOR_CLIP_RECT.width}
              height={BOT_FLOOR_CLIP_RECT.height}
            />
          </clipPath>
          <radialGradient
            id={`${uid}-body`}
            cx={BOT_BODY_GRADIENT_GEOMETRY.cx}
            cy={BOT_BODY_GRADIENT_GEOMETRY.cy}
            r={BOT_BODY_GRADIENT_GEOMETRY.r}
          >
            <stop offset="0" stopColor={bodyTop} />
            <stop offset="0.5" stopColor={bodyMid} />
            <stop offset="1" stopColor={bodyBot} />
          </radialGradient>
          <linearGradient id={`${uid}-hair`} x1="0" y1="0" x2="0" y2="1">
            <stop offset="0" stopColor={hairTop} />
            <stop offset="1" stopColor={hairBot} />
          </linearGradient>
        </defs>
        <g ref={allRef}>
          <circle
            ref={dot2Ref}
            data-part="typing-dot"
            cx={initialFrame.dot2.cx}
            cy={initialFrame.dot2.cy}
            r={initialFrame.dot2.visible ? (staticDots ? BOT_DOT_RADIUS : initialFrame.dot2.r) : 0}
            fill={`url(#${uid}-body)`}
            style={staticDots ? { opacity: 0.78 } : undefined}
          />
          <circle
            ref={dot3Ref}
            data-part="typing-dot"
            cx={initialFrame.dot3.cx}
            cy={initialFrame.dot3.cy}
            r={initialFrame.dot3.visible ? (staticDots ? BOT_DOT_RADIUS : initialFrame.dot3.r) : 0}
            fill={`url(#${uid}-body)`}
          />
          <g ref={rigNodeRef} transform={formatRigTransform(initialFrame)} style={staticDots ? { opacity: 0.55 } : undefined}>
            <g
              ref={hairRef}
              transform={formatHairTransform(initialFrame)}
              fill={`url(#${uid}-hair)`}
              style={{ opacity: initialFrame.hairOpacity }}
            >
              {isBuns ? (
                <>
                  <g ref={bun1Ref}>
                    <path data-part="hair" d={SPACE_BUN_LEFT_PATH} />
                  </g>
                  <g ref={bun2Ref}>
                    <path data-part="hair-bun-right" d={SPACE_BUN_RIGHT_PATH} />
                  </g>
                </>
              ) : (
                <path data-part="hair" d={resolved.hairstyle.path} />
              )}
            </g>
            <circle data-part="disc" r={BOT_BODY_RADIUS} fill={`url(#${uid}-body)`} />
            <g
              ref={leftEyeRef}
              data-part="eye-left"
              transform={formatEyeTransform(initialFrame.leftEye)}
              style={{ opacity: initialFrame.leftEye.opacity }}
            >
              <ellipse rx={5.2} ry={6.6} fill={BOT_FACE_INK} />
              <circle cx={-1.7} cy={-2.6} r={1.86} fill={BOT_FACE_SPARK} />
            </g>
            <g
              ref={rightEyeRef}
              data-part="eye-right"
              transform={formatEyeTransform(initialFrame.rightEye)}
              style={{ opacity: initialFrame.rightEye.opacity }}
            >
              <ellipse rx={5.2} ry={6.6} fill={BOT_FACE_INK} />
              <circle cx={-1.7} cy={-2.6} r={1.86} fill={BOT_FACE_SPARK} />
            </g>
            <path
              ref={happyRef}
              data-part={activePhase === "done" ? "eyes-happy" : undefined}
              d={BOT_HAPPY_EYES_PATH}
              fill="none"
              stroke={BOT_FACE_INK}
              strokeWidth={3.6}
              strokeLinecap="round"
              transform={`translate(${initialFrame.happyTx.toFixed(2)} ${initialFrame.happyTy.toFixed(2)})`}
              style={{ opacity: initialFrame.happyOpacity }}
            />
          </g>
        </g>
      </svg>
    </span>
  );
}
