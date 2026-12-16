import { cn } from "../utils/cn.ts";

export type RingState = "running" | "waiting" | "done" | "idle";

export interface CircularProgressRingProps {
  done: number;
  total: number;
  state: RingState;
  /** Outer size in px (16–18 inline, 36–40 for a hero). */
  size?: number;
  className?: string;
  /** Spoken label; defaults to "3 of 5 steps". */
  label?: string;
}

/** The share of the ring to draw: done/total, never less than a sliver while live work is under way. */
export function ringFraction(done: number, total: number, state: RingState): number {
  if (state === "done") return 1;
  const raw = total > 0 ? Math.min(1, Math.max(0, done / total)) : 0;
  return state === "running" || state === "waiting" ? Math.max(raw, 0.12) : raw;
}

const COLOR: Record<RingState, string> = {
  running: "var(--eh-text)",
  waiting: "var(--eh-warn)",
  done: "var(--eh-success)",
  idle: "var(--eh-text-faint)",
};

/**
 * A crisp determinate progress ring in plain inline SVG (no stylesheet): its arc is the share of steps done, it breathes
 * gently while running, turns amber while it waits on you, and closes with a check once complete.
 */
export function CircularProgressRing({ done, total, state, size = 16, className, label }: CircularProgressRingProps) {
  const stroke = size >= 30 ? 3 : 2;
  const r = (size - stroke) / 2;
  const c = 2 * Math.PI * r;
  const fraction = ringFraction(done, total, state);
  const color = COLOR[state];
  const spoken = label ?? (total > 0 ? `${Math.min(done, total)} of ${total} steps` : state === "done" ? "Complete" : "In progress");
  return (
    <span
      role="img"
      aria-label={spoken}
      data-ring-state={state}
      data-ring-fraction={fraction.toFixed(2)}
      className={cn("relative inline-flex shrink-0 items-center justify-center", className)}
      style={{ width: size, height: size }}
    >
      {state === "running" && (
        <span
          aria-hidden="true"
          className="eh-ember-glow-working absolute inset-0 rounded-full"
          style={{ boxShadow: `0 0 ${Math.round(size / 3)}px ${color}`, opacity: 0.35 }}
        />
      )}
      <svg width={size} height={size} viewBox={`0 0 ${size} ${size}`} aria-hidden="true" className="relative block">
        <circle cx={size / 2} cy={size / 2} r={r} fill="none" stroke="var(--eh-border)" strokeWidth={stroke} />
        <circle
          cx={size / 2}
          cy={size / 2}
          r={r}
          fill="none"
          stroke={color}
          strokeWidth={stroke}
          strokeLinecap="round"
          strokeDasharray={c}
          strokeDashoffset={c * (1 - fraction)}
          transform={`rotate(-90 ${size / 2} ${size / 2})`}
          style={{ transition: "stroke-dashoffset 400ms ease, stroke 200ms ease" }}
        />
        {state === "done" && (
          <path
            d={`M ${size * 0.32} ${size * 0.52} L ${size * 0.45} ${size * 0.65} L ${size * 0.69} ${size * 0.38}`}
            fill="none"
            stroke={color}
            strokeWidth={stroke}
            strokeLinecap="round"
            strokeLinejoin="round"
          />
        )}
      </svg>
    </span>
  );
}
