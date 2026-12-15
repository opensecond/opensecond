import { useId, type CSSProperties, type ReactNode } from "react";
import { ECLIPSE_CRESCENT_PATH, ECLIPSE_DISC } from "@/design-system/primitives/LivingEmberMark.tsx";
import "./onboarding.css";

/**
 * Hairline art for Day-0 onboarding and the First Chat, drawn around the 5:3:7 eclipse. Everything is `currentColor`
 * (the theme's ink) at layered opacities, so it reads on Light, Dark, Pure Black and Liquid Glass alike.
 */

/** A stagger delay for `.ob-draw`, `.ob-fade`, `.ob-pop` and `.ob-rise`. */
export const delay = (ms: number, extra?: CSSProperties): CSSProperties => ({ "--d": `${ms}ms`, ...extra }) as CSSProperties;

const LINE = { fill: "none", stroke: "currentColor", strokeLinecap: "round", strokeLinejoin: "round" } as const;

/** The eclipse, scaled and placed: the disc and crescent of the canonical mark. */
function Eclipse({ x, y, s, opacity }: { x: number; y: number; s: number; opacity?: number }) {
  return (
    <g transform={`translate(${x} ${y}) scale(${s})`} fill="currentColor" opacity={opacity}>
      <circle cx={ECLIPSE_DISC.cx} cy={ECLIPSE_DISC.cy} r={ECLIPSE_DISC.r} />
      <path d={ECLIPSE_CRESCENT_PATH} />
    </g>
  );
}

/** An arc on a circle at the origin, in degrees clockwise from the top. */
function arc(r: number, from: number, sweep: number) {
  const at = (deg: number) => {
    const rad = (deg * Math.PI) / 180;
    return `${(r * Math.sin(rad)).toFixed(2)} ${(-r * Math.cos(rad)).toFixed(2)}`;
  };
  return `M${at(from)}A${r} ${r} 0 ${sweep > 180 ? 1 : 0} 1 ${at(from + sweep)}`;
}

/** Radial ticks between two radii, one every `step` degrees. */
function ticks(step: number, r1: number, r2: number, keep: (i: number) => boolean) {
  let d = "";
  for (let i = 0; i * step < 360; i++) {
    if (!keep(i)) continue;
    const rad = (i * step * Math.PI) / 180;
    const sx = Math.sin(rad);
    const cy = -Math.cos(rad);
    d += `M${(r1 * sx).toFixed(2)} ${(r1 * cy).toFixed(2)}L${(r2 * sx).toFixed(2)} ${(r2 * cy).toFixed(2)}`;
  }
  return d;
}

/** Ids for `<defs>` that never collide when several pieces share a view. */
function useArtId(name: string) {
  return `ob-${name}-${useId().replace(/[^a-zA-Z0-9_-]/g, "")}`;
}

/** Step 1: concentric rings, degree ticks and a slow orbit framing the mark, over a breathing halo. */
export function WelcomeOrbit({ children }: { children: ReactNode }) {
  const halo = useArtId("halo");
  return (
    <span data-testid="onboarding-welcome-orbit" className="relative flex h-[232px] w-[232px] items-center justify-center">
      <svg aria-hidden="true" viewBox="-116 -116 232 232" className="ob-art ob-centered absolute inset-0 h-full w-full">
        <defs>
          <radialGradient id={halo}>
            <stop offset="0" stopColor="currentColor" stopOpacity="1" />
            <stop offset="1" stopColor="currentColor" stopOpacity="0" />
          </radialGradient>
        </defs>
        <circle r="112" fill={`url(#${halo})`} className="ob-breathe" />
        <circle r="46" {...LINE} strokeOpacity="0.24" pathLength={1} transform="rotate(-90)" className="ob-draw" style={delay(80)} />
        <g className="ob-spin" style={{ animationDuration: "26s" }}>
          <path d={arc(46, 0, 68)} {...LINE} strokeOpacity="0.6" strokeWidth="1.25" className="ob-fade" style={delay(520)} />
        </g>
        <g className="ob-spin">
          <circle r="70" {...LINE} strokeOpacity="0.26" strokeDasharray="1.5 5" className="ob-fade" style={delay(200)} />
        </g>
        <circle r="96" {...LINE} strokeOpacity="0.13" pathLength={1} transform="rotate(-90)" className="ob-draw" style={delay(160)} />
        <g className="ob-spin-rev">
          <g className="ob-fade" style={delay(280)}>
            <path d={ticks(5, 99, 102.5, (i) => i % 6 !== 0)} {...LINE} strokeOpacity="0.16" />
            <path d={ticks(5, 99, 107, (i) => i % 6 === 0)} {...LINE} strokeOpacity="0.38" />
          </g>
        </g>
        <g className="ob-orbit">
          <circle cy="-70" r="2.6" fill="currentColor" opacity="0.7" className="ob-fade" style={delay(600)} />
        </g>
        <g className="ob-orbit" style={{ animationDuration: "34s", animationDirection: "reverse" }}>
          <circle cy="-96" r="1.7" fill="currentColor" opacity="0.4" className="ob-fade" style={delay(700)} />
        </g>
      </svg>
      <span className="ob-pop relative" style={delay(40, { transformOrigin: "center" })}>
        {children}
      </span>
    </span>
  );
}

/** Connect: this computer and the OpenSecond server, joined through a sealed core with packets riding both lanes. */
export function TunnelArt() {
  const node = (x: number) => (
    <rect x={x} y="20" width="124" height="60" rx="12" fill="var(--eh-surface)" stroke="currentColor" strokeOpacity="0.28" />
  );
  const lanes = (x: number) => <path d={`M${x} 47H${x + 36}M${x} 53H${x + 36}`} {...LINE} strokeOpacity="0.3" strokeDasharray="2 3" />;
  const packet = (x: number, y: number, dx: number, ms: number) => (
    <rect
      x={x}
      y={y}
      width="6"
      height="2"
      rx="1"
      fill="currentColor"
      className="ob-packet"
      style={{ "--dx": `${dx}px`, "--d": `${ms}ms` } as CSSProperties}
    />
  );
  return (
    <svg
      data-testid="onboarding-reconnect-visual"
      role="img"
      aria-label="This computer connects to your OpenSecond server through a sealed link"
      viewBox="0 0 380 100"
      className="ob-art h-auto w-full max-w-[380px]"
    >
      <g className="ob-fade" style={delay(0)}>
        {node(4)}
        <rect x="54" y="30" width="24" height="15" rx="2" {...LINE} strokeOpacity="0.75" />
        <path d="M49 49H83" {...LINE} strokeOpacity="0.75" />
        <text x="66" y="69" textAnchor="middle">
          This computer
        </text>
      </g>
      <g className="ob-fade" style={delay(120)}>
        {node(252)}
        <rect x="302" y="28" width="24" height="8" rx="2" {...LINE} strokeOpacity="0.75" />
        <rect x="302" y="39" width="24" height="8" rx="2" {...LINE} strokeOpacity="0.75" />
        <circle cx="306.5" cy="32" r="1" fill="currentColor" />
        <circle cx="306.5" cy="43" r="1" fill="currentColor" />
        <text x="314" y="69" textAnchor="middle">
          OpenSecond server
        </text>
      </g>
      <g className="ob-fade" style={delay(240)}>
        {lanes(128)}
        {lanes(216)}
        {packet(128, 46, 30, 600)}
        {packet(216, 46, 30, 1900)}
        {packet(246, 52, -30, 1200)}
        {packet(158, 52, -30, 2500)}
      </g>
      <g className="ob-pop" style={delay(180)}>
        <g className="ob-spin" style={{ animationDuration: "24s" }}>
          <circle cx="190" cy="50" r="26" {...LINE} strokeOpacity="0.3" strokeDasharray="2 3.2" />
        </g>
        <circle cx="190" cy="50" r="19" fill="var(--eh-surface)" stroke="currentColor" strokeOpacity="0.45" />
        <path d="M185 48v-3.5a5 5 0 0 1 10 0V48" {...LINE} strokeOpacity="0.85" />
        <rect x="182" y="48" width="16" height="11" rx="2.5" {...LINE} strokeOpacity="0.85" />
        <circle cx="190" cy="53.5" r="1.3" fill="currentColor" />
      </g>
    </svg>
  );
}

/** Step 2, AI found: scan arcs converge on this computer's terminal, then a drawn check and a soft ripple. */
export function RadarLockArt() {
  return (
    <svg
      aria-hidden="true"
      data-testid="onboarding-detected-art"
      viewBox="-80 -80 160 160"
      className="ob-art ob-centered h-[136px] w-[136px]"
    >
      <g className="ob-spin" style={{ animationDuration: "48s" }}>
        <g className="ob-converge" style={delay(0)}>
          <path d={arc(70, 20, 290)} {...LINE} strokeOpacity="0.16" />
        </g>
      </g>
      <g className="ob-converge" style={delay(90)}>
        <path d={arc(55, 200, 230)} {...LINE} strokeOpacity="0.26" />
      </g>
      <g className="ob-converge" style={delay(180)}>
        <path d={arc(40, 80, 210)} {...LINE} strokeOpacity="0.4" />
      </g>
      <path d="M0 -79v7M0 72v7M-79 0h7M72 0h7" {...LINE} strokeOpacity="0.32" className="ob-fade" style={delay(300)} />
      <circle r="26" {...LINE} strokeOpacity="0.5" className="ob-ripple" />
      <g className="ob-pop" style={delay(240)}>
        <circle r="26" fill="var(--eh-surface)" stroke="currentColor" strokeOpacity="0.5" />
        <path d="M-10 -6l6 6-6 6M0 7h10" {...LINE} strokeWidth="1.6" strokeOpacity="0.9" />
      </g>
      <g transform="translate(20 -20)">
        <circle
          r="10"
          fill="var(--eh-brand)"
          className="ob-pop"
          style={delay(560, { transformBox: "fill-box", transformOrigin: "center" })}
        />
        <path
          d="M-4.5 0.5l3 3 6-6.5"
          {...LINE}
          stroke="var(--eh-brand-fg)"
          strokeWidth="1.75"
          pathLength={1}
          className="ob-draw"
          style={delay(760)}
        />
      </g>
    </svg>
  );
}

export type BrainScene = "lite" | "subscription" | "api_key";

/** Step 2's hero: one scene per way of thinking, for the picked option; hovering or focusing another previews it (CSS). */
export function BrainHero({ scene }: { scene: BrainScene }) {
  const rays = Array.from({ length: 24 }, (_, i) => {
    const a = (i * 15 * Math.PI) / 180;
    const len = [16, 7, 11, 7][i % 4] ?? 7;
    const sx = Math.sin(a);
    const cy = -Math.cos(a);
    return (
      <line
        key={i}
        x1={160 + 29 * sx}
        y1={56 + 29 * cy}
        x2={160 + (29 + len) * sx}
        y2={56 + (29 + len) * cy}
        strokeOpacity={len > 10 ? 0.45 : 0.22}
        style={delay(i * 12)}
      />
    );
  });
  return (
    <svg
      data-testid="onboarding-brain-hero"
      data-scene={scene}
      aria-hidden="true"
      viewBox="0 0 320 112"
      className="ob-art h-[112px] w-full max-w-[320px]"
    >
      <g className="ob-scene" data-scene="lite" data-on={scene === "lite"}>
        <g className="ob-rays" {...LINE}>
          {rays}
        </g>
        <circle cx="160" cy="56" r="23" {...LINE} strokeOpacity="0.22" />
        <Eclipse x={160} y={56} s={0.4} />
      </g>
      <g className="ob-scene" data-scene="subscription" data-on={scene === "subscription"}>
        <circle cx="78" cy="56" r="22" fill="var(--eh-surface)" stroke="currentColor" strokeOpacity="0.4" />
        <rect x="68" y="49" width="20" height="14" rx="2.5" {...LINE} strokeOpacity="0.85" />
        <path d="M68 53.5h20M71.5 59h5" {...LINE} strokeOpacity="0.6" />
        <path d="M100 52H220M100 60H220" {...LINE} strokeOpacity="0.28" />
        <path d="M100 47v18M220 47v18" {...LINE} strokeOpacity="0.45" />
        <path d="M104 56H216" {...LINE} strokeWidth="2" strokeOpacity="0.9" pathLength={1} className="ob-pulse" />
        <circle cx="242" cy="56" r="22" fill="var(--eh-surface)" stroke="currentColor" strokeOpacity="0.4" />
        <Eclipse x={242} y={56} s={0.27} />
      </g>
      <g className="ob-scene" data-scene="api_key" data-on={scene === "api_key"}>
        <path d="M114 56H82M206 56H238" {...LINE} strokeOpacity="0.3" strokeDasharray="2 3" />
        <path d="M82 49v14M238 49v14" {...LINE} strokeOpacity="0.5" />
        <rect x="114" y="10" width="92" height="92" rx="20" {...LINE} strokeOpacity="0.3" strokeDasharray="3 3" />
        <rect x="124" y="20" width="72" height="72" rx="14" fill="var(--eh-surface)" stroke="currentColor" strokeOpacity="0.5" />
        <Eclipse x={160} y={51} s={0.3} />
        <path d="M148 75h24" {...LINE} strokeOpacity="0.4" />
      </g>
    </svg>
  );
}

/** A small hairline glyph for each way of thinking, drawn in the option row's icon well. */
export function BrainGlyph({ scene }: { scene: BrainScene }) {
  return (
    <svg aria-hidden="true" viewBox="0 0 20 20" className="ob-art h-4 w-4" {...LINE} strokeWidth="1.25">
      {scene === "lite" && (
        <>
          <circle cx="10" cy="10" r="2.6" fill="currentColor" stroke="none" />
          <path d={ticks(45, 5.4, 8.2, () => true)} transform="translate(10 10)" />
        </>
      )}
      {scene === "subscription" && (
        <>
          <circle cx="4.5" cy="10" r="2.5" />
          <circle cx="15.5" cy="10" r="2.5" />
          <path d="M7 8.6h6M7 11.4h6" />
        </>
      )}
      {scene === "api_key" && (
        <>
          <rect x="3" y="3" width="14" height="14" rx="3.5" />
          <circle cx="10" cy="10" r="2.6" fill="currentColor" stroke="none" />
        </>
      )}
    </svg>
  );
}

/** First Chat's phone dialog: this computer and a phone joined by a sealed arc. */
export function PhoneHandoffArt() {
  return (
    <svg aria-hidden="true" data-testid="first-chat-phone-art" viewBox="0 0 240 84" className="ob-art h-[84px] w-[240px]">
      <g className="ob-fade" style={delay(0)}>
        <rect x="20" y="18" width="70" height="46" rx="5" {...LINE} strokeOpacity="0.45" />
        <path d="M48 72h14M55 64v8" {...LINE} strokeOpacity="0.45" />
        <Eclipse x={55} y={41} s={0.2} />
      </g>
      <g className="ob-fade" style={delay(100)}>
        <rect x="168" y="12" width="36" height="62" rx="7" {...LINE} strokeOpacity="0.45" />
        <path d="M181 17.5h10" {...LINE} strokeOpacity="0.45" />
        <Eclipse x={186} y={43} s={0.18} />
      </g>
      <path d="M94 38Q131 -6 164 38" {...LINE} strokeOpacity="0.3" strokeDasharray="2 3" className="ob-fade" style={delay(200)} />
      <path d="M94 38Q131 -6 164 38" {...LINE} strokeWidth="2" strokeOpacity="0.85" pathLength={1} className="ob-pulse" />
      <g className="ob-pop" style={delay(260)}>
        <circle cx="130" cy="16" r="8.5" fill="var(--eh-surface)" stroke="currentColor" strokeOpacity="0.45" />
        <path d="M127.5 15.5v-1.8a2.5 2.5 0 0 1 5 0v1.8" {...LINE} strokeOpacity="0.85" />
        <rect x="126" y="15.5" width="8" height="5.5" rx="1.2" {...LINE} strokeOpacity="0.85" />
      </g>
    </svg>
  );
}

/** First Chat chip glyphs. */
export function ChipGlyph({ kind }: { kind: "phone" | "personalize" | "task" }) {
  return (
    <svg aria-hidden="true" viewBox="0 0 16 16" className="ob-art h-4 w-4 text-[var(--eh-text-muted)]" {...LINE} strokeWidth="1.15">
      {kind === "phone" && (
        <>
          <rect x="3.5" y="1.5" width="7" height="13" rx="1.8" />
          <path d="M6 12.2h2" />
          <path d="M12.6 5.6a3.2 3.2 0 0 1 0 4.8" strokeOpacity="0.7" />
        </>
      )}
      {kind === "personalize" && (
        <>
          <rect x="1.5" y="1.5" width="5.5" height="5.5" rx="1.3" fill="currentColor" />
          <rect x="9" y="1.5" width="5.5" height="5.5" rx="1.3" />
          <rect x="1.5" y="9" width="5.5" height="5.5" rx="1.3" />
          <rect x="9" y="9" width="5.5" height="5.5" rx="1.3" fill="currentColor" fillOpacity="0.35" />
        </>
      )}
      {kind === "task" && (
        <>
          <path d="M1.8 4.6l1.3 1.3 2.2-2.4" pathLength={1} className="ob-cue-tick" />
          <path d="M7.5 4.5h7M7.5 8.5h5M2.5 12.5h1M7.5 12.5h3" />
          <path d="M13.5 10.6v3.4M11.8 12.3h3.4" className="ob-twinkle" />
        </>
      )}
    </svg>
  );
}
