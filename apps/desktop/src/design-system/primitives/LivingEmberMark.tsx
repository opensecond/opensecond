import { useTheme } from "../theme/ThemeProvider.tsx";
import type { EmberTintId } from "../theme/types.ts";
import { EMBER_MARK_PALETTES } from "../theme/brandColors.ts";
import { cn } from "../utils/cn.ts";

export type EmberMarkState = "idle" | "working" | "offDuty";

export interface LivingEmberMarkProps {
  size?: number;
  tint?: EmberTintId;
  state?: EmberMarkState;
  reducedMotion?: boolean;
  alt?: string;
  className?: string;
}

/**
 * The OpenSecond eclipse, in the locked 5:3:7 geometry (assets/brand/README.md): a disc of r = 35 at x = -14, and a
 * crescent cut from a same-size disc at x = +14 by a circle concentric with the first, r = 44.82187.
 */
export const ECLIPSE_VIEW_BOX = "-54 -54 108 108";
export const ECLIPSE_DISC = { cx: -14, cy: 0, r: 35 } as const;
export const ECLIPSE_CRESCENT_PATH = "M14 -35A35 35 0 0 1 14 35A44.82187 44.82187 0 0 0 14 -35Z";

/**
 * The OpenSecond mark, drawn in the theme's text colour so it reads on every ground. The tint colours only the glow
 * behind it while the assistant is working; the mark itself stays monochrome, and fades to grey when off duty.
 */
export function LivingEmberMark({ size = 24, tint, state = "idle", reducedMotion: reducedProp, alt, className }: LivingEmberMarkProps) {
  const theme = useTheme();
  const activeTint = tint ?? theme.choice.emberTint ?? "ember";
  const palette = EMBER_MARK_PALETTES[activeTint] ?? EMBER_MARK_PALETTES.ember!;
  const reducedMotion = reducedProp ?? theme.reducedMotion;

  const working = state === "working";
  const offDuty = state === "offDuty";

  return (
    <span
      role={alt ? "img" : undefined}
      aria-label={alt}
      aria-hidden={alt ? undefined : true}
      data-ember-state={state}
      data-ember-tint={activeTint}
      style={{ width: `${size}px`, height: `${size}px` }}
      className={cn(
        "relative inline-flex shrink-0 select-none items-center justify-center text-[var(--eh-text)]",
        offDuty && "opacity-55 grayscale",
        className,
      )}
    >
      {working && (
        <span
          aria-hidden="true"
          style={{
            background: `radial-gradient(closest-side, ${palette.glowCenter}, ${palette.glowOuter} 100%)`,
          }}
          className={cn("pointer-events-none absolute -inset-[28%] rounded-full", !reducedMotion && "eh-ember-glow-working")}
        />
      )}
      <svg
        data-testid="eclipse-mark"
        viewBox={ECLIPSE_VIEW_BOX}
        width={size}
        height={size}
        fill="currentColor"
        shapeRendering="geometricPrecision"
        className={cn(
          "relative block h-full w-full",
          // The idle swell is a sub-pixel move: below 24 px it would only soften the edges, so small marks hold still.
          !offDuty && !reducedMotion && (working ? "eh-ember-body-working" : size >= 24 && "eh-ember-body-idle"),
        )}
      >
        <circle cx={ECLIPSE_DISC.cx} cy={ECLIPSE_DISC.cy} r={ECLIPSE_DISC.r} />
        <path d={ECLIPSE_CRESCENT_PATH} opacity={offDuty ? 0.6 : undefined} />
      </svg>
    </span>
  );
}
