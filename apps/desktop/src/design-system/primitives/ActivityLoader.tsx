import { useId } from "react";
import { useTheme } from "../theme/ThemeProvider.tsx";
import { cn } from "../utils/cn.ts";

export type ActivityLoaderSize = "sm" | "md";

export interface ActivityPalette {
  core: string;
  highlight: string;
  facet: string;
  halo: string;
}

const SIZE_PX: Record<ActivityLoaderSize, number> = {
  sm: 14,
  md: 18,
};

const PRIMARY_STAR_PATH = "M 12 1.8 Q 13.9 10.1 22.2 12 Q 13.9 13.9 12 22.2 Q 10.1 13.9 1.8 12 Q 10.1 10.1 12 1.8 Z";
const FACET_STAR_PATH = "M 12 3.4 Q 13.35 10.65 20.6 12 Q 13.35 13.35 12 20.6 Q 10.65 13.35 3.4 12 Q 10.65 10.65 12 3.4 Z";

/** The glyph's colours: the ink (or a given colour), never a hue of its own. */
export function resolveActivityPalette(color?: string): ActivityPalette {
  const base = color ?? "var(--eh-text)";
  return { core: base, highlight: `color-mix(in srgb, ${base} 48%, var(--eh-bg))`, facet: base, halo: "var(--eh-selected-bg)" };
}

export interface ActivityGlyphProps {
  size?: ActivityLoaderSize | number;
  color?: string;
  reducedMotion?: boolean;
  className?: string;
}

/** Kinetic multi-facet starburst glyph animated on compositor transforms and opacity. */
export function ActivityGlyph({ size = "md", color, reducedMotion: reducedProp, className }: ActivityGlyphProps) {
  const uid = useId().replace(/:/g, "");
  const theme = useTheme();
  const reducedMotion = reducedProp ?? theme.reducedMotion;
  const palette = resolveActivityPalette(color);
  const px = typeof size === "number" ? size : SIZE_PX[size];

  const haloId = `${uid}-halo`;
  const starId = `${uid}-star`;

  return (
    <span
      data-slot="glyph"
      data-animated={reducedMotion ? "false" : "true"}
      aria-hidden="true"
      style={{ width: px, height: px }}
      className={cn("relative inline-flex shrink-0 items-center justify-center select-none", className)}
    >
      <svg width={px} height={px} viewBox="0 0 24 24" className="block overflow-visible">
        <defs>
          <radialGradient id={haloId} cx="50%" cy="50%" r="50%">
            <stop offset="0%" stopColor={palette.halo} />
            <stop offset="100%" stopColor="transparent" />
          </radialGradient>
          <linearGradient id={starId} x1="15%" y1="10%" x2="85%" y2="90%">
            <stop offset="0%" stopColor={palette.highlight} />
            <stop offset="48%" stopColor={palette.core} />
            <stop offset="100%" stopColor={palette.core} />
          </linearGradient>
        </defs>

        <circle cx="12" cy="12" r="10.5" fill={`url(#${haloId})`} className={reducedMotion ? "opacity-55" : "eh-activity-halo"} />

        {reducedMotion ? (
          <g className="eh-activity-facet-static">
            <path d={FACET_STAR_PATH} fill={palette.facet} />
            <circle cx="5.4" cy="5.4" r="1.05" fill={palette.highlight} opacity="0.72" />
            <circle cx="18.6" cy="18.6" r="1.05" fill={palette.highlight} opacity="0.72" />
          </g>
        ) : (
          <g className="eh-activity-facet-orbit">
            <g className="eh-activity-facet-breathe">
              <path d={FACET_STAR_PATH} fill={palette.facet} />
              <circle cx="5.4" cy="5.4" r="1.05" fill={palette.highlight} opacity="0.72" />
              <circle cx="18.6" cy="18.6" r="1.05" fill={palette.highlight} opacity="0.72" />
            </g>
          </g>
        )}

        {reducedMotion ? (
          <g>
            <path d={PRIMARY_STAR_PATH} fill={`url(#${starId})`} />
          </g>
        ) : (
          <g className="eh-activity-star-orbit">
            <g className="eh-activity-star-breathe">
              <path d={PRIMARY_STAR_PATH} fill={`url(#${starId})`} />
            </g>
          </g>
        )}

        <circle cx="12" cy="12" r="2.05" fill={palette.highlight} className={reducedMotion ? undefined : "eh-activity-core"} />
      </svg>
    </span>
  );
}

export interface ActivityLoaderProps {
  label?: string;
  elapsed?: string | null;
  size?: ActivityLoaderSize;
  color?: string;
  reducedMotion?: boolean;
  ariaLabel?: string;
  className?: string;
  "data-testid"?: string;
}

/** Smooth kinetic starburst glyph with shimmering status text and tabular elapsed clock. */
export function ActivityLoader({
  label,
  elapsed,
  size = "md",
  color,
  reducedMotion: reducedProp,
  ariaLabel,
  className,
  "data-testid": testId,
}: ActivityLoaderProps) {
  const theme = useTheme();
  const reducedMotion = reducedProp ?? theme.reducedMotion;
  const computedAriaLabel = ariaLabel ?? ([label, elapsed].filter(Boolean).join(", ") || "Working");

  return (
    <span
      role="status"
      aria-live="polite"
      aria-label={computedAriaLabel}
      data-testid={testId ?? "activity-loader"}
      data-size={size}
      data-reduced-motion={reducedMotion ? "true" : "false"}
      className={cn("inline-flex min-w-0 items-center", size === "sm" ? "gap-1.5" : "gap-2", className)}
    >
      <ActivityGlyph size={size} color={color} reducedMotion={reducedMotion} />
      {label ? (
        <span
          data-slot="label"
          data-shimmer={reducedMotion ? "false" : "true"}
          className={cn(
            "min-w-0 truncate font-medium",
            size === "sm" ? "text-caption leading-[1.35] tracking-[-0.005em]" : "text-list leading-[1.4] tracking-[-0.01em]",
            reducedMotion ? "text-[var(--eh-text-muted)]" : "eh-activity-shimmer",
          )}
        >
          {label}
        </span>
      ) : null}
      {elapsed ? (
        <span
          data-slot="elapsed"
          className={cn("shrink-0 font-mono tabular-nums text-[var(--eh-text-faint)]", size === "sm" ? "text-micro" : "text-micro")}
        >
          {elapsed}
        </span>
      ) : null}
    </span>
  );
}
