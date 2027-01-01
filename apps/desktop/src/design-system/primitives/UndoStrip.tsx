import { cn } from "../utils/cn.ts";
import { Icon } from "./Icon.tsx";

export const UNDO_WINDOW_MS = 5_000;

export interface UndoStripProps {
  label: string;
  remainingSec: number;
  onUndo: () => void;
  testId?: string;
  outcome?: "approved" | "rejected" | "answered";
  className?: string;
}

/**
 * Calm mint 5s undo strip shown immediately after a 1-tap Tier 1/2 confirmation.
 * Parent owns the cancelable timer so unmount cleanup and commit stay single-source.
 */
export function UndoStrip({ label, remainingSec, onUndo, testId = "needs-you-undo-strip", outcome, className }: UndoStripProps) {
  const sec = Math.max(1, Math.ceil(remainingSec));
  return (
    <div
      role="status"
      aria-live="polite"
      data-testid={testId}
      data-outcome={outcome}
      className={cn(
        "flex items-center gap-2 rounded-[var(--eh-radius-md)] border border-[var(--eh-success)]/30 bg-[var(--eh-success-soft)] px-3 py-2 text-list font-medium text-[var(--eh-success-text)]",
        "transition-[opacity,transform] duration-[var(--motion-base)] [transition-timing-function:var(--ease-out)]",
        className,
      )}
    >
      <Icon name="check-circle" className="h-4 w-4 shrink-0" aria-hidden="true" />
      <span className="min-w-0 flex-1 truncate">{label}</span>
      <button
        type="button"
        data-testid="needs-you-undo"
        onClick={onUndo}
        className="shrink-0 rounded-full border border-[var(--eh-success)]/35 bg-[var(--eh-card-bg)]/80 px-2.5 py-0.5 text-caption font-semibold text-[var(--eh-success-text)] tabular-nums transition-colors duration-[var(--motion-fast)] hover:bg-[var(--eh-card-bg)] focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--eh-focus-ring)]"
      >
        {`Undo (${sec}s)`}
      </button>
    </div>
  );
}
