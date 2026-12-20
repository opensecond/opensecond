import { Icon } from "./Icon.tsx";
import type { ReactNode } from "react";
import { cn } from "../utils/cn.ts";

export interface ChipProps {
  label: ReactNode;
  selected?: boolean;
  leading?: ReactNode;
  onClick?: () => void;
  onRemove?: () => void;
  removeLabel?: string;
  disabled?: boolean;
  className?: string;
}

/** Interactive filter, tag, or attachment chip with optional remove button. */
export function Chip({
  label,
  selected = false,
  leading,
  onClick,
  onRemove,
  removeLabel = "Remove",
  disabled = false,
  className,
}: ChipProps) {
  const interactive = Boolean(onClick) && !disabled;

  return (
    <span
      className={cn(
        "inline-flex h-7 max-w-full items-center gap-1.5 rounded-full border px-2.5 text-caption font-medium transition-colors",
        selected
          ? "border-[var(--eh-border-heavy)] bg-[var(--eh-selected-bg)] font-semibold text-[var(--eh-text)]"
          : "border-[var(--eh-border)] bg-transparent text-[var(--eh-text-muted)]",
        interactive && !selected && "hover:bg-[var(--eh-nav-hover)] hover:text-[var(--eh-text)]",
        disabled && "opacity-45",
        className,
      )}
    >
      {onClick ? (
        <button
          type="button"
          disabled={disabled}
          aria-pressed={selected}
          onClick={onClick}
          className="inline-flex min-w-0 items-center gap-1.5 text-left focus-visible:outline-none"
        >
          {leading && <span className="shrink-0">{leading}</span>}
          <span className="truncate">{label}</span>
        </button>
      ) : (
        <span className="inline-flex min-w-0 items-center gap-1.5">
          {leading && <span className="shrink-0">{leading}</span>}
          <span className="truncate">{label}</span>
        </span>
      )}
      {onRemove && (
        <button
          type="button"
          disabled={disabled}
          aria-label={removeLabel}
          onClick={onRemove}
          className="inline-flex h-4 w-4 shrink-0 items-center justify-center rounded-full text-[var(--eh-text-faint)] transition-colors hover:bg-[var(--eh-nav-hover)] hover:text-[var(--eh-text)]"
        >
          <Icon name="x" className="h-3 w-3" aria-hidden="true" />
        </button>
      )}
    </span>
  );
}
