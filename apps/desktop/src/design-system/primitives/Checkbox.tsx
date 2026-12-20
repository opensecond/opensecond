import { Icon } from "./Icon.tsx";
import { useId } from "react";
import { cn } from "../utils/cn.ts";

export interface CheckboxProps {
  checked: boolean | "indeterminate";
  onCheckedChange: (checked: boolean) => void;
  label?: string;
  description?: string;
  disabled?: boolean;
  className?: string;
  "aria-label"?: string;
  "data-testid"?: string;
}

/** Accessible checkbox supporting checked, unchecked, and indeterminate states. */
export function Checkbox({
  checked,
  onCheckedChange,
  label,
  description,
  disabled = false,
  className,
  "aria-label": ariaLabel,
  "data-testid": testId,
}: CheckboxProps) {
  const id = useId();
  const labelId = label ? `${id}-label` : undefined;
  const descId = description ? `${id}-desc` : undefined;
  const isChecked = checked === true;
  const isIndeterminate = checked === "indeterminate";

  return (
    <div className={cn("inline-flex items-start gap-2.5", disabled && "opacity-50", className)}>
      <button
        id={id}
        type="button"
        role="checkbox"
        aria-checked={isIndeterminate ? "mixed" : isChecked}
        aria-label={ariaLabel}
        aria-labelledby={ariaLabel ? undefined : labelId}
        aria-describedby={descId}
        data-testid={testId}
        disabled={disabled}
        onClick={() => onCheckedChange(!isChecked)}
        className={cn(
          "mt-0.5 inline-flex h-4 w-4 shrink-0 cursor-pointer items-center justify-center rounded-[5px] border transition-colors duration-120",
          "focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--eh-text)]",
          "disabled:cursor-not-allowed",
          isChecked || isIndeterminate
            ? "border-[var(--eh-text)] bg-[var(--eh-text)] text-[var(--eh-cta-fg)]"
            : "border-[var(--eh-border-heavy)] bg-[var(--eh-bg)] hover:border-[var(--eh-text-muted)]",
        )}
      >
        {isChecked && <Icon name="check" className="h-3 w-3 stroke-[2.75]" aria-hidden="true" />}
        {isIndeterminate && <Icon name="minus" className="h-3 w-3 stroke-[2.75]" aria-hidden="true" />}
      </button>
      {(label || description) && (
        <div className="flex flex-col gap-0.5">
          {label && (
            <label
              id={labelId}
              htmlFor={id}
              className="cursor-pointer select-none text-list font-medium leading-tight text-[var(--eh-text)]"
            >
              {label}
            </label>
          )}
          {description && (
            <span id={descId} className="text-caption leading-snug text-[var(--eh-text-muted)]">
              {description}
            </span>
          )}
        </div>
      )}
    </div>
  );
}
