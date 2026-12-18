import { cn } from "../utils/cn.ts";

export type ProgressTone = "accent" | "success" | "warn" | "danger" | "info";

export interface ProgressBarProps {
  value?: number;
  indeterminate?: boolean;
  tone?: ProgressTone;
  label?: string;
  showValue?: boolean;
  size?: "sm" | "md";
  className?: string;
}

const FILL_CLASSES: Record<ProgressTone, string> = {
  accent: "bg-[var(--eh-text)]",
  success: "bg-[var(--eh-success)]",
  warn: "bg-[var(--eh-warn)]",
  danger: "bg-[var(--eh-danger)]",
  info: "bg-[var(--eh-info)]",
};

/** Accessible progress indicator supporting determinate percentages and indeterminate states. */
export function ProgressBar({
  value = 0,
  indeterminate = false,
  tone = "accent",
  label,
  showValue = false,
  size = "md",
  className,
}: ProgressBarProps) {
  const clamped = Math.max(0, Math.min(100, Math.round(value)));

  return (
    <div className={cn("flex w-full flex-col gap-1.5", className)}>
      {(label || showValue) && (
        <div className="flex items-center justify-between gap-2 text-caption">
          <span className="truncate font-medium text-[var(--eh-text-muted)]">{label}</span>
          {showValue && !indeterminate && <span className="tabular-nums font-medium text-[var(--eh-text)]">{clamped}%</span>}
        </div>
      )}
      <div
        role="progressbar"
        aria-label={label ?? "Progress"}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={indeterminate ? undefined : clamped}
        className={cn("relative w-full overflow-hidden rounded-full bg-[var(--eh-control-fill)]", size === "sm" ? "h-1.5" : "h-2")}
      >
        {indeterminate ? (
          <div className={cn("eh-progress-indeterminate h-full w-2/5 rounded-full", FILL_CLASSES[tone])} />
        ) : (
          <div
            style={{ width: `${clamped}%` }}
            className={cn("h-full rounded-full transition-[width] duration-200 ease-out", FILL_CLASSES[tone])}
          />
        )}
      </div>
    </div>
  );
}
