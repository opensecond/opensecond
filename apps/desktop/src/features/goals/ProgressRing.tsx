import { useTheme } from "@/design-system/index.ts";

export interface ProgressRingProps {
  value: number;
  max: number;
  size?: number;
  strokeWidth?: number;
  color?: string;
  label?: string;
}

/** Crisp SVG circular progress ring honoring reduced motion. */
export function ProgressRing({ value, max, size = 44, strokeWidth = 5, color = "var(--eh-text)", label }: ProgressRingProps) {
  const { reducedMotion } = useTheme();
  const safeMax = Math.max(0, max);
  const ratio = safeMax > 0 ? Math.max(0, Math.min(1, value / safeMax)) : 0;
  const radius = Math.max(2, (size - strokeWidth) / 2);
  const circumference = 2 * Math.PI * radius;
  const dashOffset = circumference * (1 - ratio);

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
      <circle cx={size / 2} cy={size / 2} r={radius} fill="none" stroke="var(--eh-control-fill)" strokeWidth={strokeWidth} />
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
