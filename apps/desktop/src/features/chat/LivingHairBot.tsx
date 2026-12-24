import { useEffect, useId, useState } from "react";
import {
  BOT_BODY_GRADIENT_GEOMETRY,
  BOT_BODY_PATH,
  BOT_CAST,
  BOT_FACE_INK,
  BOT_FACE_SPARK,
  BOT_VIEW_BOX,
  resolveCoreBotIcon,
  type BotHairstyleCode,
} from "@opensecond/bot-icons/core";
import { cn, useTheme, type TeammateRole } from "@/design-system/index.ts";

export interface LivingHairBotProps {
  role: TeammateRole;
  hairstyle?: BotHairstyleCode;
  name: string;
  size?: number;
  orbSize?: number;
  index?: number;
  happy?: boolean;
  showAura?: boolean;
  className?: string;
  "data-testid"?: string;
}

const FLOAT_PERIODS = ["3.2s", "3.5s", "3.8s"] as const;
const FLOAT_DELAYS = ["0s", "-1.1s", "-2.2s"] as const;
const SWAY_PERIODS = ["3.6s", "4.0s", "3.3s"] as const;
const SWAY_DELAYS = ["0s", "-1.1s", "-2.0s"] as const;

const GAZE_POOLS: Readonly<Record<"lead" | "coder" | "scout", readonly string[]>> = {
  lead: ["translate(2.4px,-2.2px)", "translate(0.5px,-1.2px)", "translate(-1.2px,-0.6px)", "translate(2.1px,-1.8px)"],
  coder: ["translate(-1.8px,-1.6px)", "translate(1.8px,-2.2px)", "translate(0px,-1.0px)", "translate(2.2px,-1.8px)"],
  scout: ["translate(1.6px,-2.0px)", "translate(-1.5px,-1.4px)", "translate(0.6px,-0.6px)", "translate(-0.6px,-2.2px)"],
};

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

/** Animated official `@opensecond/bot-icons` Hair Bot with full headroom above `y = -35`. */
export function LivingHairBot({
  role,
  hairstyle,
  name,
  size = 38,
  orbSize = 42,
  index = 0,
  happy = false,
  showAura = true,
  className,
  "data-testid": testId,
}: LivingHairBotProps) {
  const { reducedMotion } = useTheme();
  const uid = sanitizeId(useId());
  const resolved = resolveCoreBotIcon({ role, hairstyle });
  const [bodyTop, bodyMid, bodyBot] = resolved.member.gradients.body;
  const [hairTop, hairBot] = resolved.member.gradients.hair;
  const accent = hairBotAccent(resolved.role);
  const slot = index % 3;

  const [blinking, setBlinking] = useState(false);
  const [gazeTransform, setGazeTransform] = useState("translate(0px,0px)");

  useEffect(() => {
    if (reducedMotion || happy) {
      setBlinking(false);
      setGazeTransform("translate(0px,0px)");
      return undefined;
    }
    let active = true;
    const timers: ReturnType<typeof setTimeout>[] = [];
    const pool = GAZE_POOLS[resolved.role === "coder" ? "coder" : resolved.role === "scout" ? "scout" : "lead"];
    const track = (t: ReturnType<typeof setTimeout>) => {
      timers.push(t);
      return t;
    };
    const scheduleBlink = (delay: number) => {
      track(
        setTimeout(() => {
          if (!active) return;
          setBlinking(true);
          track(
            setTimeout(() => {
              if (!active) return;
              setBlinking(false);
              if (Math.random() < 0.22) {
                track(
                  setTimeout(() => {
                    if (!active) return;
                    setBlinking(true);
                    track(
                      setTimeout(() => {
                        if (!active) return;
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
          if (!active) return;
          setGazeTransform(pool[Math.floor(Math.random() * pool.length)] ?? "translate(0px,0px)");
          scheduleGaze(2300 + Math.random() * 2200);
        }, delay),
      );
    };
    scheduleBlink(1400 + index * 850 + Math.random() * 650);
    scheduleGaze(1600 + index * 750 + Math.random() * 550);
    return () => {
      active = false;
      timers.forEach(clearTimeout);
    };
  }, [happy, index, reducedMotion, resolved.role]);

  return (
    <span
      data-testid={testId}
      data-role={resolved.role}
      data-state={happy ? "happy" : "thinking"}
      role="img"
      aria-label={happy ? `${name}, done` : `${name}, thinking`}
      style={{ width: orbSize, height: orbSize }}
      className={cn(
        "relative inline-grid shrink-0 place-items-center overflow-visible",
        happy && !reducedMotion && "eh-happy-hop",
        className,
      )}
    >
      {showAura && (
        <>
          <span
            aria-hidden="true"
            style={{
              background: `radial-gradient(circle, ${accent.aura} 0%, ${accent.auraSoft} 55%, transparent 76%)`,
              animationDuration: FLOAT_PERIODS[slot],
              animationDelay: FLOAT_DELAYS[slot],
            }}
            className="eh-halo-breathe pointer-events-none absolute -inset-1 rounded-full"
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
        style={happy ? undefined : { animationDuration: FLOAT_PERIODS[slot], animationDelay: FLOAT_DELAYS[slot] }}
        className={cn("relative block shrink-0 overflow-visible", !happy && !reducedMotion && "eh-bot-float")}
      >
        <defs>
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
        <path
          data-part="hair"
          d={resolved.hairstyle.path}
          fill={`url(#${uid}-hair)`}
          style={happy ? undefined : { animationDuration: SWAY_PERIODS[slot], animationDelay: SWAY_DELAYS[slot] }}
          className={!happy && !reducedMotion ? "eh-hair-sway" : undefined}
        />
        <path data-part="disc" d={BOT_BODY_PATH} fill={`url(#${uid}-body)`} />
        {happy ? (
          <path
            data-part="eyes-happy"
            d="M-17.5 1L-11.5 -6L-5.5 1M5.5 1L11.5 -6L17.5 1"
            fill="none"
            stroke={BOT_FACE_INK}
            strokeWidth={4.2}
            strokeLinecap="round"
            strokeLinejoin="round"
          />
        ) : (
          <g className="eh-gaze-node" style={{ transform: gazeTransform }}>
            <g className="eh-blink-node" style={blinking ? { transform: "scaleY(0.08)" } : undefined}>
              <ellipse cx={-11.5} cy={-2} rx={5.2} ry={6.6} fill={BOT_FACE_INK} />
              <ellipse cx={-13.2} cy={-4.6} rx={1.86} ry={1.86} fill={BOT_FACE_SPARK} />
              <ellipse cx={11.5} cy={-2} rx={5.2} ry={6.6} fill={BOT_FACE_INK} />
              <ellipse cx={9.8} cy={-4.6} rx={1.86} ry={1.86} fill={BOT_FACE_SPARK} />
            </g>
          </g>
        )}
      </svg>
    </span>
  );
}
