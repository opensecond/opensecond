import { useCallback, useEffect, useRef, useState, type KeyboardEvent, type PointerEvent, type ReactNode } from "react";
import { cn } from "@/design-system/index.ts";

export const HOLD_DURATION_MS = 1200;

export interface HoldToConfirmButtonProps {
  label: string;
  durationMs?: number;
  disabled?: boolean;
  loading?: boolean;
  onConfirm: () => Promise<void> | void;
  onEarlyRelease?: (heldMs: number) => void;
  className?: string;
  /** `danger` (the default) for a risky action; `sun` for saying yes to a payment that waits on you, as a sun pill. */
  tone?: "danger" | "sun";
  /** Drawn before the label in the `sun` tone (a timer). */
  icon?: ReactNode;
  "data-testid"?: string;
}

/**
 * Deliberate 1.2s press-and-hold authorization button for Tier 3 high-stakes actions.
 * Blocks single clicks and supports both pointer hold and Space/Enter keyboard hold.
 */
export function HoldToConfirmButton({
  label,
  durationMs = HOLD_DURATION_MS,
  disabled = false,
  loading = false,
  onConfirm,
  onEarlyRelease,
  className,
  tone = "danger",
  icon,
  "data-testid": testId = "tier3-hold-btn",
}: HoldToConfirmButtonProps) {
  const [holding, setHolding] = useState(false);
  const [progressPct, setProgressPct] = useState(0);

  const timerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const tickRef = useRef<ReturnType<typeof setInterval> | null>(null);
  const startedAtRef = useRef<number | null>(null);
  const completedRef = useRef(false);

  const clearTimers = useCallback(() => {
    if (timerRef.current !== null) {
      clearTimeout(timerRef.current);
      timerRef.current = null;
    }
    if (tickRef.current !== null) {
      clearInterval(tickRef.current);
      tickRef.current = null;
    }
  }, []);

  useEffect(() => () => clearTimers(), [clearTimers]);

  const stopHold = useCallback(
    (completed: boolean) => {
      if (startedAtRef.current === null) return;
      const elapsed = Date.now() - startedAtRef.current;
      clearTimers();
      startedAtRef.current = null;
      setHolding(false);

      if (completed) {
        completedRef.current = true;
        setProgressPct(100);
        Promise.resolve(onConfirm()).catch(() => undefined);
      } else {
        setProgressPct(0);
        if (!completedRef.current && elapsed > 15 && elapsed < durationMs) {
          onEarlyRelease?.(elapsed);
        }
      }
    },
    [clearTimers, durationMs, onConfirm, onEarlyRelease],
  );

  const startHold = useCallback(() => {
    if (disabled || loading || startedAtRef.current !== null) return;
    completedRef.current = false;
    const start = Date.now();
    startedAtRef.current = start;
    setHolding(true);
    setProgressPct(0);

    tickRef.current = setInterval(() => {
      if (startedAtRef.current === null) return;
      const pct = Math.min(100, ((Date.now() - startedAtRef.current) / durationMs) * 100);
      setProgressPct(pct);
    }, 30);

    timerRef.current = setTimeout(() => {
      stopHold(true);
    }, durationMs);
  }, [disabled, durationMs, loading, stopHold]);

  const handlePointerDown = (e: PointerEvent<HTMLButtonElement>) => {
    if (e.button !== 0 && e.pointerType === "mouse") return;
    e.preventDefault();
    startHold();
  };

  const handleKeyDown = (e: KeyboardEvent<HTMLButtonElement>) => {
    if (e.key !== " " && e.key !== "Enter") return;
    e.preventDefault();
    if (e.repeat) return;
    startHold();
  };

  const handleKeyUp = (e: KeyboardEvent<HTMLButtonElement>) => {
    if (e.key !== " " && e.key !== "Enter") return;
    e.preventDefault();
    stopHold(false);
  };

  const dashOffset = 44 - (44 * progressPct) / 100;

  const handlers = {
    onClick: (e: { preventDefault: () => void }) => {
      // Deliberate Tier 3 guardrail: single click never triggers action
      e.preventDefault();
    },
    onPointerDown: handlePointerDown,
    onPointerUp: () => stopHold(false),
    onPointerCancel: () => stopHold(false),
    onPointerLeave: () => stopHold(false),
    onKeyDown: handleKeyDown,
    onKeyUp: handleKeyUp,
    onBlur: () => stopHold(false),
  };

  if (tone === "sun") {
    return (
      <button
        type="button"
        data-testid={testId}
        data-tone="sun"
        aria-label={`${label} (hold for ${(durationMs / 1000).toFixed(1)}s)`}
        aria-busy={loading || undefined}
        disabled={disabled || loading}
        {...handlers}
        className={cn(
          "relative inline-flex h-10 select-none items-center justify-center overflow-hidden rounded-[var(--eh-radius-pill)] border border-transparent px-[18px] text-body font-semibold tracking-[-0.01em]",
          "bg-[var(--eh-sun)] text-[var(--eh-sun-ink)] transition-[background-color,transform] duration-120 hover:bg-[var(--eh-sun-hover)] active:scale-[0.99]",
          "focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--eh-focus-ring)]",
          "disabled:pointer-events-none disabled:opacity-45",
          className,
        )}
        style={{ touchAction: "none" }}
      >
        <span
          aria-hidden="true"
          className="pointer-events-none absolute inset-y-0 left-0 bg-[var(--eh-sun-ink)]/12 transition-none"
          style={{ width: `${progressPct.toFixed(1)}%` }}
        />
        <span className="relative z-10 inline-flex items-center gap-2">
          {icon}
          <span className="truncate">{loading ? "Holding\u2026" : label}</span>
        </span>
      </button>
    );
  }

  return (
    <button
      type="button"
      data-testid={testId}
      aria-label={`${label} (hold for ${(durationMs / 1000).toFixed(1)}s)`}
      aria-busy={loading || undefined}
      disabled={disabled || loading}
      {...handlers}
      className={cn(
        "relative inline-flex h-9 select-none items-center justify-between gap-3 overflow-hidden rounded-[var(--eh-radius-md)] border px-3.5 text-caption font-semibold",
        "border-[var(--eh-danger)]/55 bg-[var(--eh-danger-soft)] text-[var(--eh-danger-text)] shadow-[var(--eh-shadow-xs)]",
        "transition-[border-color,transform] duration-120 hover:border-[var(--eh-danger)] active:scale-[0.99]",
        "focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--eh-danger)]",
        "disabled:pointer-events-none disabled:opacity-45",
        holding && "border-[var(--eh-danger)]",
        className,
      )}
      style={{ touchAction: "none" }}
    >
      <span
        aria-hidden="true"
        className="pointer-events-none absolute inset-y-0 left-0 bg-[var(--eh-danger)]/25 transition-none"
        style={{ width: `${progressPct.toFixed(1)}%` }}
      />

      <span className="relative z-10 inline-flex items-center gap-2">
        <svg className="h-4.5 w-4.5 shrink-0 -rotate-90" viewBox="0 0 18 18" aria-hidden="true">
          <circle cx="9" cy="9" r="7" fill="none" stroke="var(--eh-danger)" strokeOpacity="0.28" strokeWidth="2.5" />
          <circle
            cx="9"
            cy="9"
            r="7"
            fill="none"
            stroke="var(--eh-danger)"
            strokeWidth="2.75"
            strokeLinecap="round"
            strokeDasharray="44"
            strokeDashoffset={dashOffset.toFixed(2)}
          />
        </svg>
        <span className="truncate">{loading ? "Authorizing…" : label}</span>
      </span>

      <span className="relative z-10 shrink-0 rounded-[5px] border border-[var(--eh-danger)]/35 bg-[var(--eh-danger)]/15 px-1.5 py-0.5 font-mono text-micro font-semibold text-[var(--eh-danger-text)]">
        {(durationMs / 1000).toFixed(1)}s
      </span>
    </button>
  );
}
