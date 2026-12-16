import { useId, type CSSProperties, type ReactNode } from "react";
import { ECLIPSE_CRESCENT_PATH, ECLIPSE_DISC } from "@/design-system/primitives/LivingEmberMark.tsx";
import "./onboarding.css";

/**
 * Hairline art for Day-0 onboarding and the First Chat, drawn around the 5:3:7 eclipse. Everything is `currentColor`
 * (the theme's ink) at layered opacities, so it reads on Light and Dark alike.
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

/** Ids for `<defs>` that never collide when several pieces share a view. */
function useArtId(name: string) {
  return `ob-${name}-${useId().replace(/[^a-zA-Z0-9_-]/g, "")}`;
}

/** Step 1: the canvas orbit around the mark: a halo, a ring, a slow dotted orbit and four ticks turning the other way. */
export function WelcomeOrbit({ children }: { children: ReactNode }) {
  const halo = useArtId("halo");
  return (
    <figure
      data-testid="onboarding-welcome-orbit"
      className="relative hidden h-[420px] w-[420px] place-items-center text-[var(--eh-text)] lg:grid"
    >
      <svg aria-hidden="true" viewBox="-210 -210 420 420" className="ob-art ob-centered absolute inset-0 h-full w-full" {...LINE}>
        <defs>
          <radialGradient id={halo}>
            <stop offset="0" stopColor="currentColor" stopOpacity="0.09" />
            <stop offset="1" stopColor="currentColor" stopOpacity="0" />
          </radialGradient>
        </defs>
        <circle r="200" fill={`url(#${halo})`} stroke="none" />
        <circle r="84" strokeOpacity="0.22" />
        <g className="ob-spin">
          <circle r="128" strokeOpacity="0.24" strokeDasharray="2 9" strokeLinecap="butt" />
          <circle cy="-128" r="4" fill="currentColor" stroke="none" opacity="0.7" />
        </g>
        <circle r="172" strokeOpacity="0.1" />
        <g className="ob-spin-rev">
          <path d="M0 -180V-188M0 180V188M-180 0H-188M180 0H188" strokeOpacity="0.4" />
          <circle cy="172" r="2.6" fill="currentColor" stroke="none" opacity="0.4" />
        </g>
      </svg>
      <span className="relative">{children}</span>
    </figure>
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
        <circle cx="130" cy="16" r="8.5" fill="var(--eh-bg)" stroke="currentColor" strokeOpacity="0.45" />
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
