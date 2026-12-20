import { useRef, type KeyboardEvent, type ReactNode } from "react";
import { cn } from "../utils/cn.ts";

export interface SegmentedOption<T extends string> {
  value: T;
  label: ReactNode;
  icon?: ReactNode;
  disabled?: boolean;
}

export interface SegmentedControlProps<T extends string> {
  options: readonly SegmentedOption<T>[];
  value: T;
  onChange: (value: T) => void;
  size?: "sm" | "md";
  fullWidth?: boolean;
  "aria-label"?: string;
  className?: string;
}

/** Pill segmented radio group (h36 / h28): a recessed trough, the active segment lifted out of it with an edge and a soft shadow. */
export function SegmentedControl<T extends string>({
  options,
  value,
  onChange,
  size = "md",
  fullWidth = false,
  "aria-label": ariaLabel,
  className,
}: SegmentedControlProps<T>) {
  const buttonRefs = useRef<Array<HTMLButtonElement | null>>([]);

  const handleKeyDown = (index: number, e: KeyboardEvent<HTMLButtonElement>) => {
    const enabled = options.map((opt, idx) => ({ opt, idx })).filter(({ opt }) => !opt.disabled);
    if (enabled.length === 0) return;

    const currentPos = enabled.findIndex((item) => item.idx === index);
    if (currentPos < 0) return;

    let nextItem: (typeof enabled)[number] | undefined;
    if (e.key === "ArrowRight" || e.key === "ArrowDown") {
      nextItem = enabled[(currentPos + 1) % enabled.length];
    } else if (e.key === "ArrowLeft" || e.key === "ArrowUp") {
      nextItem = enabled[(currentPos - 1 + enabled.length) % enabled.length];
    } else if (e.key === "Home") {
      nextItem = enabled[0];
    } else if (e.key === "End") {
      nextItem = enabled[enabled.length - 1];
    }

    if (!nextItem) return;
    e.preventDefault();
    onChange(nextItem.opt.value);
    buttonRefs.current[nextItem.idx]?.focus();
  };

  return (
    <div
      role="radiogroup"
      aria-label={ariaLabel}
      className={cn(
        "inline-flex items-center rounded-full border border-[var(--eh-border)] bg-[var(--eh-inset-bg)] p-0.5 shadow-[var(--eh-shadow-inset)]",
        fullWidth && "w-full",
        className,
      )}
    >
      {options.map((option, idx) => {
        const selected = option.value === value;
        return (
          <button
            key={option.value}
            ref={(el) => {
              buttonRefs.current[idx] = el;
            }}
            type="button"
            role="radio"
            aria-checked={selected}
            tabIndex={selected ? 0 : -1}
            disabled={option.disabled}
            onClick={() => onChange(option.value)}
            onKeyDown={(e) => handleKeyDown(idx, e)}
            className={cn(
              "inline-flex items-center justify-center gap-1.5 rounded-full font-medium transition-[background-color,color,border-color] duration-120",
              "focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-[var(--eh-focus-ring)]",
              "disabled:pointer-events-none disabled:opacity-45",
              size === "sm" ? "h-6 px-2.5 text-caption" : "h-8 px-3.5 text-list",
              fullWidth && "flex-1",
              selected
                ? "border border-[var(--eh-control-edge)] bg-[var(--eh-control-active)] font-semibold text-[var(--eh-text)] shadow-[var(--eh-shadow-xs)]"
                : "border border-transparent text-[var(--eh-text-muted)] hover:text-[var(--eh-text)]",
            )}
          >
            {option.icon}
            <span className="truncate">{option.label}</span>
          </button>
        );
      })}
    </div>
  );
}
