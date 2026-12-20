import type { GoalHealth } from "@/api/types.ts";
import { useTheme } from "@/design-system/index.ts";

export interface ProgressRingProps {
  value: number;
  max: number;
  size?: number;
  strokeWidth?: number;
  color?: string;
  health?: GoalHealth | null;
  label?: string;
}

/** Crisp SVG circular progress ring honoring reduced motion. */
export function ProgressRing({ value, max, size = 44, strokeWidth = 5, color = "var(--eh-text)", health, label }: ProgressRingProps) {
  const { reducedMotion } = useTheme();
  const safeMax = Math.max(0, max);
  const ratio = safeMax > 0 ? Math.max(0, Math.min(1, value / safeMax)) : 0;
  const radius = Math.max(2, (size - strokeWidth) / 2);
  const circumference = 2 * Math.PI * radius;
  const dashOffset = circumference * (1 - ratio);
  const drifting = health === "drifting";

  return (
    <svg
      width={size}
      height={size}
      viewBox={`0 0 ${size} ${size}`}
      role="progressbar"
      aria-label={label ?? "Goal progress"}
      aria-valuemin={0}
      aria-valuemax={safeMax}
      aria-valuenow={Math.min(value, safeMax)}
      className="shrink-0"
    >
      <circle
        cx={size / 2}
        cy={size / 2}
        r={radius}
        fill="none"
        stroke="var(--eh-control-fill)"
        strokeWidth={strokeWidth}
        strokeDasharray={drifting ? "3 3" : undefined}
      />
      <circle
        cx={size / 2}
        cy={size / 2}
        r={radius}
        fill="none"
        stroke={color}
        strokeWidth={strokeWidth}
        strokeDasharray={circumference}
        strokeDashoffset={dashOffset}
        strokeLinecap="round"
        transform={`rotate(-90 ${size / 2} ${size / 2})`}
        style={reducedMotion ? undefined : { transition: "stroke-dashoffset 600ms cubic-bezier(0.22, 1, 0.36, 1)" }}
      />
    </svg>
  );
}

export interface MomentumSparklineProps {
  trend: readonly number[];
  weekStarts?: readonly string[];
  label?: string;
}

/** Compact 8-week monochrome bar sparkline for Goals Compass momentum. */
export function MomentumSparkline({ trend, weekStarts, label = "8-week momentum" }: MomentumSparklineProps) {
  const values = trend.length > 0 ? trend.slice(-8) : [0, 0, 0, 0, 0, 0, 0, 0];
  const max = Math.max(1, ...values);
  const barWidth = 5;
  const gap = 3;
  const height = 20;
  const width = values.length * barWidth + Math.max(0, values.length - 1) * gap;

  return (
    <svg width={width} height={height} viewBox={`0 0 ${width} ${height}`} role="img" aria-label={label} className="shrink-0">
      {values.map((val, idx) => {
        const barH = val > 0 ? Math.max(4, Math.round((val / max) * height)) : 2;
        const x = idx * (barWidth + gap);
        const y = height - barH;
        const weekStart = weekStarts?.[idx];
        const title = weekStart ? `${weekStart.slice(0, 10)}: ${val}` : String(val);
        return (
          <rect
            key={`${idx}-${barH}`}
            x={x}
            y={y}
            width={barWidth}
            height={barH}
            rx={1.5}
            fill={val > 0 ? "var(--eh-text)" : "var(--eh-control-fill)"}
          >
            <title>{title}</title>
          </rect>
        );
      })}
    </svg>
  );
}
