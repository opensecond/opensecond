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
  sm: 4,
  md: 6,
};

/** The glyph's colours: neutral ink (or a given colour), never a looping starburst palette. */
export function resolveActivityPalette(color?: string): ActivityPalette {
  const base = color ?? "var(--eh-text-muted)";
  return { core: base, highlight: base, facet: base, halo: "transparent" };
}

export interface ActivityGlyphProps {
  size?: ActivityLoaderSize | number;
  color?: string;
  reducedMotion?: boolean;
  className?: string;
}

/** Quiet 3-dot wave indicator (1200ms wave, 140ms stagger; static 0.4/0.7/1.0 under reduced motion). */
export function ActivityGlyph({ size = "md", color, reducedMotion: reducedProp, className }: ActivityGlyphProps) {
  const theme = useTheme();
  const reducedMotion = reducedProp ?? theme.reducedMotion;
  const palette = resolveActivityPalette(color);
  const dotPx = typeof size === "number" ? Math.max(3, Math.round(size * 0.34)) : SIZE_PX[size];
  const staticOpacities = [0.4, 0.7, 1];

  return (
    <span
      data-slot="glyph"
      data-animated={reducedMotion ? "false" : "true"}
      aria-hidden="true"
      className={cn("inline-flex shrink-0 items-center gap-[3px] select-none", className)}
    >
      {[0, 1, 2].map((idx) => (
        <span
          key={idx}
          data-dot={idx}
          style={{
            width: dotPx,
            height: dotPx,
            backgroundColor: palette.core,
            opacity: reducedMotion ? staticOpacities[idx] : undefined,
          }}
          className={cn("block rounded-full", !reducedMotion && "eh-typing-dot")}
        />
      ))}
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

/** Calm 3-dot activity indicator with plain muted status text (no shimmer) and tabular elapsed clock. */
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
          className={cn(
            "min-w-0 truncate font-medium text-[var(--eh-text-muted)]",
            size === "sm" ? "text-caption leading-[1.35] tracking-[-0.005em]" : "text-list leading-[1.4] tracking-[-0.01em]",
          )}
        >
          {label}
        </span>
      ) : null}
      {elapsed ? (
        <span data-slot="elapsed" className="shrink-0 font-mono text-micro tabular-nums text-[var(--eh-text-faint)]">
          {elapsed}
        </span>
      ) : null}
    </span>
  );
}
